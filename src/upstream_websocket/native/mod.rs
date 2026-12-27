//! The client side of `/v1/urp`: one socket for each channel, credential and egress, which
//! all requests share.
//!
//! No request waits for the first socket. Until it is there, requests go over HTTP and the socket
//! opens in the background. A socket that broke is worth a short wait, because an answer over HTTP
//! would be lost with the next break.

use super::connect;
use super::wire::BoxedIo;
use super::{HandshakeError, UpstreamWsTarget, policy_digest, queue_credit};
use crate::config::ProviderType;
use crate::egress::Egress;
use crate::keyed_hash::Digest;
use crate::monoize_routing::{MonoizeProvider, MonoizeRuntimeConfig};
use crate::urp::{
    remote::draft::{Draft, Known},
    remote::frame::{
        ENCODING_HEADER, FINISH_HEADER, KEEP_HEADER, Kind, MAX_MESSAGE, PIECE, PROTOCOL, Packer,
        Record, SESSION_HEADER, Unpacker, WINDOW, ZSTD,
    },
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt, future};
use link::{OUTBOX, Outbox, Reader};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use tokio::time::{Instant, sleep, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

pub(crate) mod link;
mod stream;

pub(crate) use stream::Stream;

const PATH: &str = "/v1/urp";
const DIAL_TIMEOUT_MS: u64 = 10_000;
/// How long requests go over HTTP before another try after a socket that did not open.
const REST: Duration = Duration::from_secs(30);
/// How long a new request waits for a socket that broke.
const REOPEN_FOR: Duration = Duration::from_secs(2);
const MAX_PAUSE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(crate) struct Pool {
    lines: Mutex<HashMap<Digest, Arc<Line>>>,
}

impl Pool {
    /// Keeps a socket open for every channel whose headers do not depend on the request.
    pub(crate) fn reconcile(
        &self,
        providers: &[MonoizeProvider],
        runtime: &MonoizeRuntimeConfig,
        proxy: Option<&str>,
        limits_changed: bool,
    ) {
        let mut lines = self.lines.lock().unwrap();
        if limits_changed {
            lines.clear();
        }
        let mut wanted = HashSet::new();
        for provider in providers.iter().filter(|provider| provider.enabled) {
            for route in Route::of_channels(provider, runtime, proxy) {
                let key = route.key();
                wanted.insert(key);
                lines.entry(key).or_insert_with(|| {
                    let line = Arc::new(Line::new(route));
                    tokio::spawn(Line::keep_open(Arc::downgrade(&line)));
                    line
                });
            }
        }
        lines.retain(|key, _| wanted.contains(key));
    }

    /// Sends the request over the socket. `None` means that nothing of it can run at the other
    /// end, so it may go over HTTP.
    pub(crate) async fn open(&self, target: UpstreamWsTarget, body: &Value) -> Option<Stream> {
        let line = self.line(target)?;
        let (session, connection) = line.connection().await?;
        let draft = Draft::new(body);
        let charge = queue_credit(draft.bytes())?;
        Stream::open(session, connection, draft, charge).await
    }

    fn line(&self, target: UpstreamWsTarget) -> Option<Arc<Line>> {
        let route = Route {
            channel: target.channel_id,
            url: target.base_url,
            headers: target.headers,
            egress: target.egress,
            timeout_ms: target.timeout_ms,
        };
        let key = route.key();
        let mut lines = self.lines.lock().unwrap();
        if let Some(line) = lines.get(&key) {
            return Some(line.clone());
        }
        // Headers that differ in every request would fill the pool with sockets for one request.
        if lines.len() >= crate::runtime_settings::current().responses_pool_max_idle {
            return None;
        }
        lines.insert(key, Arc::new(Line::new(route)));
        None
    }
}

/// Opens a socket and closes it, to test a channel.
pub(crate) async fn probe(
    url: &str,
    headers: &[(String, String)],
    egress: Egress,
    timeout_ms: u64,
) -> Result<(), HandshakeError> {
    let route = Route {
        channel: String::new(),
        url: url.to_owned(),
        headers: headers.to_vec(),
        egress,
        timeout_ms,
    };
    Arc::new(Session::new(Arc::new(route))).connect().await?;
    Ok(())
}

struct Route {
    channel: String,
    url: String,
    headers: Vec<(String, String)>,
    egress: Egress,
    timeout_ms: u64,
}

impl Route {
    fn of_channels(
        provider: &MonoizeProvider,
        runtime: &MonoizeRuntimeConfig,
        proxy: Option<&str>,
    ) -> impl Iterator<Item = Self> {
        provider.channels.iter().filter_map(move |channel| {
            let is_used = channel.enabled
                && channel.weight > 0
                && channel.provider_type == ProviderType::Urp
                && !channel.forward_client_key
                && !channel.api_key.trim().is_empty()
                && channel.websocket_supported != Some(false)
                && channel.has_any_models();
            if !is_used {
                return None;
            }
            let (headers, is_dynamic) = crate::handlers::routing::resolve_static_ws_extra_headers(
                channel.extra_headers.as_ref(),
                &channel.api_key,
            );
            (!is_dynamic).then(|| Self {
                channel: channel.id.clone(),
                url: channel.base_url.clone(),
                headers,
                egress: channel.egress().or_proxy(proxy),
                timeout_ms: runtime.request_timeout(provider),
            })
        })
    }

    fn key(&self) -> Digest {
        policy_digest(&(
            &self.channel,
            &self.url,
            &self.headers,
            &self.egress,
            self.timeout_ms,
        ))
    }
}

struct Line {
    route: Arc<Route>,
    session: Mutex<Arc<Session>>,
    failed_at: Mutex<Option<Instant>>,
    was_open: AtomicBool,
}

impl Line {
    fn new(route: Route) -> Self {
        let route = Arc::new(route);
        Self {
            session: Mutex::new(Arc::new(Session::new(route.clone()))),
            route,
            failed_at: Mutex::default(),
            was_open: AtomicBool::default(),
        }
    }

    /// The session for new requests. One whose server is about to stop only ends what it has.
    fn session(&self) -> Arc<Session> {
        let mut session = self.session.lock().unwrap();
        if session.is_leaving.load(Ordering::Acquire) {
            *session = Arc::new(Session::new(self.route.clone()));
        }
        session.clone()
    }

    /// The connection for a new request, or `None` when HTTP has to take it.
    async fn connection(self: &Arc<Self>) -> Option<(Arc<Session>, Arc<Connection>)> {
        let session = self.session();
        if let Some(connection) = session.ready() {
            return Some((session, connection));
        }
        let failed_at = *self.failed_at.lock().unwrap();
        if failed_at.is_some_and(|at| at.elapsed() < REST) {
            return None;
        }
        // A task of its own, because the socket is of use also when this request gives up.
        let line = self.clone();
        let connecting = tokio::spawn(async move { line.connect().await });
        if !self.was_open.load(Ordering::Acquire) {
            return None;
        }
        timeout(REOPEN_FOR, connecting).await.ok()?.ok()?
    }

    async fn connect(&self) -> Option<(Arc<Session>, Arc<Connection>)> {
        let session = self.session();
        let connected = session.connect().await;
        *self.failed_at.lock().unwrap() = connected.is_err().then(Instant::now);
        self.was_open.fetch_or(connected.is_ok(), Ordering::AcqRel);
        connected
            .inspect_err(|error| {
                tracing::debug!(
                    channel_id = %self.route.channel,
                    http_status = ?error.http_status,
                    "URP socket did not open: {}",
                    error.message
                );
            })
            .ok()
            .map(|connection| (session, connection))
    }

    async fn keep_open(line: Weak<Self>) {
        let mut pause = Duration::from_secs(1);
        while let Some(alive) = line.upgrade() {
            let mut ended = alive
                .connect()
                .await
                .map(|(_, connection)| connection.ended.clone());
            drop(alive);
            let opened = Instant::now();
            if let Some(ended) = &mut ended {
                let _ = ended.changed().await;
            }
            // A server that is about to stop can still accept a socket and end it at once.
            if opened.elapsed() > MAX_PAUSE {
                pause = Duration::from_secs(1);
                continue;
            }
            sleep(pause).await;
            pause = (pause * 2).min(MAX_PAUSE);
        }
    }
}

/// Counts streams, also across connections. After a broken connection, a stream goes on under its
/// number on the next one.
struct Session {
    id: String,
    route: Arc<Route>,
    next_stream: AtomicU32,
    connection: AsyncMutex<Option<Arc<Connection>>>,
    is_leaving: Arc<AtomicBool>,
}

impl Session {
    fn new(route: Arc<Route>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            route,
            next_stream: AtomicU32::new(1),
            connection: AsyncMutex::default(),
            is_leaving: Arc::default(),
        }
    }

    fn ready(&self) -> Option<Arc<Connection>> {
        let connection = self.connection.try_lock().ok()?;
        connection.as_ref().filter(|it| it.is_open()).cloned()
    }

    /// All streams of a broken connection come here at once, and one of them connects.
    async fn connect(&self) -> Result<Arc<Connection>, HandshakeError> {
        let mut slot = self.connection.lock().await;
        if let Some(connection) = slot.as_ref().filter(|it| it.is_open()) {
            return Ok(connection.clone());
        }
        let connection = Arc::new(self.dial().await?);
        *slot = Some(connection.clone());
        Ok(connection)
    }

    async fn dial(&self) -> Result<Connection, HandshakeError> {
        let route = &self.route;
        let next = self.next_stream.load(Ordering::Acquire);
        let mut headers = route.headers.clone();
        headers.extend(
            [
                ("sec-websocket-protocol", PROTOCOL.to_owned()),
                (ENCODING_HEADER, ZSTD.to_owned()),
                (SESSION_HEADER, format!("{}-{next}", self.id)),
            ]
            .map(|(name, value)| (name.to_owned(), value)),
        );
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let egress = &route.egress;
        let upgraded = connect::upgrade(&route.url, PATH, &headers, egress, config, |io| io);
        let limit = Duration::from_millis(route.timeout_ms.clamp(1, DIAL_TIMEOUT_MS));
        let (socket, response) = timeout(limit, Box::pin(upgraded))
            .await
            .map_err(|_| HandshakeError::new("URP WebSocket handshake timed out"))??;
        let answer = |name| response.headers().get(name)?.to_str().ok();
        let is_compressed = answer(ENCODING_HEADER) == Some(ZSTD);
        let keep = answer(KEEP_HEADER).and_then(|bytes| bytes.parse().ok());
        let connection = self
            .start(socket, is_compressed, keep.unwrap_or(0))
            .map_err(|error| HandshakeError::new(error.to_string()))?;
        Ok(Connection {
            knows_finish: answer(FINISH_HEADER).is_some(),
            ..connection
        })
    }

    fn start(
        &self,
        socket: WebSocketStream<BoxedIo>,
        is_compressed: bool,
        keep: usize,
    ) -> std::io::Result<Connection> {
        let own_limit = crate::runtime_settings::current().responses_ws_history_max_bytes;
        let shared = Arc::new(Shared {
            inboxes: Mutex::new(Some(HashMap::new())),
            known: Mutex::new(Known::new(keep.min(own_limit))),
            is_leaving: self.is_leaving.clone(),
        });
        let (outbox, records) = mpsc::channel(OUTBOX);
        let (end, ended) = watch::channel(());
        let packer = Packer::new(is_compressed)?;
        let unpacker = Unpacker::new(is_compressed)?;
        let running = shared.clone();
        tokio::spawn(async move {
            running.run(socket, records, packer, unpacker, &end).await;
        });
        Ok(Connection {
            outbox,
            shared,
            ended,
            knows_finish: false,
        })
    }
}

struct Connection {
    outbox: Outbox,
    shared: Arc<Shared>,
    /// Changes when the connection is of no use for new requests any more.
    ended: watch::Receiver<()>,
    knows_finish: bool,
}

impl Connection {
    fn is_open(&self) -> bool {
        !self.outbox.is_closed()
    }
}

/// What a connection and its streams share. The outbox is not part of it, because the connection
/// closes when nobody has one.
struct Shared {
    /// Absent after the end.
    inboxes: Mutex<Option<HashMap<u32, Inbox>>>,
    known: Mutex<Known>,
    is_leaving: Arc<AtomicBool>,
}

struct Inbox {
    records: mpsc::UnboundedSender<Record>,
    /// Bytes that the stream has not taken. The window of the far server bounds them.
    queued: Arc<AtomicUsize>,
}

impl Shared {
    async fn run(
        &self,
        socket: WebSocketStream<BoxedIo>,
        records: mpsc::Receiver<Record>,
        packer: Packer,
        unpacker: Unpacker,
        end: &watch::Sender<()>,
    ) {
        let (sink, messages) = socket.split();
        let sink = sink.with(|data: Option<Bytes>| {
            let message = data.map_or(Message::Ping(Bytes::new()), Message::Binary);
            future::ready(Ok::<_, WsError>(message))
        });
        let messages = messages.map(|message| match message {
            Ok(Message::Binary(data)) => Some(data),
            Ok(Message::Ping(_) | Message::Pong(_)) => Some(Bytes::new()),
            _ => None,
        });
        let mut reader = Reader { messages, unpacker };
        let read = async {
            while let Some(records) = reader.next().await {
                for record in records {
                    if record.kind == Kind::Leaving {
                        self.is_leaving.store(true, Ordering::Release);
                        end.send_replace(());
                    } else if !self.deliver(record) {
                        return;
                    }
                }
            }
        };
        tokio::select! {
            () = link::write(sink, records, packer, true) => {}
            () = read => {}
        }
        self.inboxes.lock().unwrap().take();
    }

    /// Returns whether the far server kept to its window.
    fn deliver(&self, record: Record) -> bool {
        if record.kind == Kind::Forgot {
            self.known.lock().unwrap().clear();
            return true;
        }
        let mut inboxes = self.inboxes.lock().unwrap();
        // The client of a stream without an inbox left a moment ago.
        let Some(inbox) = inboxes.as_ref().and_then(|all| all.get(&record.stream)) else {
            return true;
        };
        let size = record.data.len();
        let queued = inbox.queued.fetch_add(size, Ordering::Relaxed) + size;
        let (stream, is_last) = (record.stream, record.is_last_of_stream());
        let _ = inbox.records.send(record);
        if is_last && let Some(inboxes) = inboxes.as_mut() {
            inboxes.remove(&stream);
        }
        queued <= WINDOW + PIECE
    }

    /// Opens the inbox of a stream, or returns `false` when the connection has ended.
    fn attach(&self, stream: u32, inbox: Inbox) -> bool {
        let mut inboxes = self.inboxes.lock().unwrap();
        let is_open = inboxes.is_some();
        if let Some(inboxes) = inboxes.as_mut() {
            inboxes.insert(stream, inbox);
        }
        is_open
    }

    fn detach(&self, stream: u32) {
        if let Some(inboxes) = self.inboxes.lock().unwrap().as_mut() {
            inboxes.remove(&stream);
        }
    }
}
