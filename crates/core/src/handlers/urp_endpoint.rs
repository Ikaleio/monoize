//! `/v1/urp`, where another Monoize sends the requests of its clients.
//!
//! Over HTTP, a request is one body and its answer is JSON or SSE. Over a WebSocket, many requests
//! share the connection, and an answer goes on when the connection breaks, see [`session`].

use super::exchange::OpenStream;
use super::*;
use crate::error::ForwardedHeaders;
use crate::payload::{self, Payload};
use crate::resources::memory;
use crate::upstream_websocket::native::link::{self, OUTBOX, Outbox, Reader};
use crate::upstream_websocket::principal;
use crate::urp::{
    remote,
    remote::frame::{
        ENCODING_HEADER, FINISH_HEADER, KEEP_HEADER, Kind, MAX_MESSAGE, PROTOCOL, Packer, Record,
        SESSION_HEADER, Unpacker, ZSTD,
    },
    remote::reply::Reply,
    remote::shelf::Shelf,
    remote::upload::{Kept, Refused, Upload},
};
use axum::Extension;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt, future};
use run::Run;
use session::{Found, Session, Started};
use tokio::sync::watch;

mod run;
mod session;

/// Requests that arrive at once on one connection. Each one that runs counts against the memory of
/// the node instead.
const MAX_UPLOADS: usize = 1024;
/// A client may have sent a request just before it heard that this server is about to stop.
const FAREWELL: Duration = Duration::from_secs(2);

pub(crate) async fn http(State(state): State<Gateway>, request: Request) -> Response {
    let answered = respond(state, request).await;
    answered.unwrap_or_else(|error| error_response(DownstreamProtocol::Urp, error, None))
}

async fn respond(state: Gateway, request: Request) -> AppResult<Response> {
    let headers = request.headers().clone();
    let state = state.with_client_wire(ProviderType::Urp, request.uri(), &headers);
    let auth = auth_tenant(&headers, &state.clone().for_request().await).await?;
    let payload::JsonBody(body) = payload::JsonBody::from_request(request, &state).await?;
    let request_id = extract_request_id(&headers);
    let (caller, incoming) = accept(state, auth, headers, request_id, body).await?;
    Ok(typed_http::forward(caller, incoming).await)
}

async fn accept(
    state: Gateway,
    auth: crate::auth::AuthResult,
    headers: HeaderMap,
    request_id: Option<String>,
    mut body: Value,
) -> AppResult<(Caller, Incoming)> {
    let state = state.with_urp_origin(&mut body)?.for_request().await;
    let mut caller = Caller::new(state, auth, DownstreamProtocol::Urp, headers, request_id);
    let is_stream = body["request"]["stream"] == true;
    caller.receive(&body, is_stream).await;
    let mut incoming = Incoming::new(remote::decode_request(body)?);
    caller.accept(&mut incoming).await?;
    Ok((caller, incoming))
}

/// Everything about the connection that a request needs.
#[derive(Clone)]
struct Client {
    state: Gateway,
    headers: HeaderMap,
    identity: crate::keyed_hash::Digest,
}

pub(crate) async fn upgrade(
    State(state): State<Gateway>,
    force_close: Option<Extension<watch::Receiver<()>>>,
    uri: axum::http::Uri,
    mut headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> AppResult<Response> {
    // They describe the socket. A channel that forwards the headers of its client must not see them.
    let is_compressed = headers.remove(ENCODING_HEADER).is_some_and(|it| it == ZSTD);
    let session = headers.remove(SESSION_HEADER);
    let session = session.as_ref().and_then(|it| it.to_str().ok());
    let upgrade = upgrade.protocols([PROTOCOL]);
    let (Some(session), true) = (session, upgrade.selected_protocol().is_some()) else {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "unsupported_protocol",
            format!("the socket needs the subprotocol {PROTOCOL} and a session"),
        ));
    };
    let state = state.with_client_wire(ProviderType::Urp, &uri, &headers);
    let auth = auth_tenant(&headers, &state.clone().for_request().await).await?;
    let client = Client {
        identity: principal(&auth),
        state,
        headers,
    };
    let charge = memory::admit_socket().ok_or_else(busy)?;
    let (session, epoch) = Session::enter(client.identity, session)?;
    let keep = crate::runtime_settings::current().responses_ws_history_max_bytes;
    let (Ok(packer), Ok(unpacker)) = (Packer::new(is_compressed), Unpacker::new(is_compressed))
    else {
        return Err(busy());
    };
    let force_close = force_close.map(|Extension(signal)| signal);
    let mut response = upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            let _charge = charge;
            let connection = Connection {
                client,
                shelf: Shelf::new(keep),
                uploads: HashMap::new(),
                session,
                epoch,
                outbox: mpsc::channel(1).0,
            };
            connection
                .serve(socket, packer, unpacker, force_close)
                .await;
        });
    let answer = response.headers_mut();
    if is_compressed {
        answer.insert(ENCODING_HEADER, axum::http::HeaderValue::from_static(ZSTD));
    }
    answer.insert(KEEP_HEADER, keep.into());
    answer.insert(FINISH_HEADER, axum::http::HeaderValue::from_static("1"));
    Ok(response)
}

fn busy() -> AppError {
    AppError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "overloaded",
        "insufficient memory for a URP request",
    )
    .with_type("server_error")
}

struct Connection {
    client: Client,
    shelf: Shelf<Kept>,
    /// Absent for a request that was refused before all of it arrived.
    uploads: HashMap<u32, Option<Upload>>,
    session: Arc<Session>,
    epoch: u64,
    outbox: Outbox,
}

/// The connection is over.
struct Broken;

impl Connection {
    async fn serve(
        mut self,
        socket: WebSocket,
        packer: Packer,
        unpacker: Unpacker,
        mut force_close: Option<watch::Receiver<()>>,
    ) {
        let (sink, messages) = socket.split();
        let sink = sink.with(|data: Option<Bytes>| {
            let message = data.map_or(Message::Ping(Bytes::new()), Message::Binary);
            future::ready(Ok::<_, axum::Error>(message))
        });
        let messages = messages.map(|message| match message {
            Ok(Message::Binary(data)) => Some(data),
            Ok(Message::Ping(_) | Message::Pong(_)) => Some(Bytes::new()),
            _ => None,
        });
        let (outbox, records) = mpsc::channel(OUTBOX);
        self.outbox = outbox;
        let session = self.session.clone();
        let epoch = self.epoch;
        let forced = async {
            match &mut force_close {
                Some(signal) => drop(signal.changed().await),
                None => future::pending().await,
            }
        };
        tokio::select! {
            () = link::write(sink, records, packer, false) => {}
            () = self.read(Reader { messages, unpacker }) => {}
            () = session.replaced(epoch) => {}
            () = forced => {}
        }
        session.leave(epoch);
    }

    async fn read<S: futures_util::Stream<Item = Option<Bytes>> + Unpin>(
        &mut self,
        mut reader: Reader<S>,
    ) {
        let stop = self.client.state.background_shutdown.clone();
        let mut stopping = std::pin::pin!(crate::gateway::tasks::wait_for_shutdown(stop));
        loop {
            tokio::select! {
                () = &mut stopping => break,
                records = reader.next() => if self.take_all(records).await.is_err() { return },
            }
        }
        // The other end opens its next connection to the server that follows this one.
        if self
            .outbox
            .send(Record::new(Kind::Leaving, 0))
            .await
            .is_err()
        {
            return;
        }
        let mut farewell = std::pin::pin!(tokio::time::sleep(FAREWELL));
        let mut said = false;
        while !said || !self.uploads.is_empty() || !self.session.is_idle() {
            tokio::select! {
                () = &mut farewell, if !said => said = true,
                () = self.session.became_idle() => {}
                records = reader.next() => if self.take_all(records).await.is_err() { return },
            }
        }
    }

    async fn take_all(&mut self, records: Option<Vec<Record>>) -> Result<(), Broken> {
        for record in records.ok_or(Broken)? {
            self.take(record).await?;
        }
        Ok(())
    }

    async fn take(&mut self, record: Record) -> Result<(), Broken> {
        let stream = record.stream;
        match record.kind {
            Kind::Request => self.request(record).await,
            Kind::Cancel => {
                self.uploads.remove(&stream);
                self.session.cancel(stream);
                Ok(())
            }
            Kind::Finish => {
                self.session.finish(stream);
                Ok(())
            }
            Kind::Confirm => {
                self.session
                    .confirm(stream, record.read_count().ok_or(Broken)?);
                Ok(())
            }
            Kind::Resume => {
                let count = record.read_count().ok_or(Broken)?;
                let found = self.session.resume(stream, count, &self.outbox);
                match found {
                    Found::Running => Ok(()),
                    Found::Absent => self.reply(Kind::Absent, stream).await,
                    Found::Lost => self.reply(Kind::Lost, stream).await,
                }
            }
            _ => Err(Broken),
        }
    }

    async fn reply(&self, kind: Kind, stream: u32) -> Result<(), Broken> {
        let sent = self.outbox.send(Record::new(kind, stream)).await;
        sent.map_err(|_| Broken)
    }

    async fn request(&mut self, record: Record) -> Result<(), Broken> {
        let stream = record.stream;
        if self.uploads.len() >= MAX_UPLOADS && !self.uploads.contains_key(&stream) {
            return Err(Broken);
        }
        let upload = self
            .uploads
            .entry(stream)
            .or_insert_with(|| Some(Upload::new()));
        if let Some(arriving) = upload
            && let Err(error) = arriving.push(&record.data)
        {
            *upload = None;
            self.shelf.clear();
            self.refuse(stream, error).await?;
        }
        if record.continues {
            return Ok(());
        }
        let Some(Some(upload)) = self.uploads.remove(&stream) else {
            return Ok(());
        };
        let scope = Arc::new(Payload::default());
        let joined = upload.finish(&mut self.shelf, &scope);
        if self.shelf.take_cleared() {
            self.reply(Kind::Forgot, 0).await?;
        }
        match joined {
            Ok(body) => self.start(stream, body, scope).await,
            Err(Refused::Missed) => self.reply(Kind::Missed, stream).await,
            Err(error) => self.refuse(stream, error).await,
        }
    }

    async fn start(
        &mut self,
        stream: u32,
        body: Vec<u8>,
        scope: Arc<Payload>,
    ) -> Result<(), Broken> {
        let Some(charge) = memory::admit_turn("urp_ws", body.len()) else {
            return self.refuse(stream, Refused::Busy).await;
        };
        let (commands, inbox) = mpsc::unbounded_channel();
        match self.session.start(self.epoch, stream, commands) {
            Started::Yes => {}
            Started::Stale | Started::Twice => return Err(Broken),
            Started::Lost => return self.reply(Kind::Lost, stream).await,
        }
        let run = Run::new(
            stream,
            self.session.clone(),
            self.outbox.clone(),
            inbox,
            charge,
        );
        let request = answer(self.client.clone(), body);
        tokio::spawn(payload::scoped(scope, run.drive(request)));
        Ok(())
    }

    /// Answers a request that did not run. The other end asks for it again if this gets lost.
    async fn refuse(&self, stream: u32, error: Refused) -> Result<(), Broken> {
        let (status, code) = match &error {
            Refused::Busy => (StatusCode::SERVICE_UNAVAILABLE, "overloaded"),
            Refused::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "request_too_large"),
            Refused::Spool(_) => (StatusCode::INSUFFICIENT_STORAGE, "payload_spool_failed"),
            Refused::Missed | Refused::Malformed(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
        };
        let mut error = AppError::new(status, code, error.to_string());
        if status.is_server_error() {
            error = error.with_type("server_error");
        }
        let reply = refusal(error).await;
        let record = Record {
            data: reply.to_json(),
            ..Record::new(Kind::Refused, stream)
        };
        self.outbox.send(record).await.map_err(|_| Broken)
    }
}

/// What HTTP would answer, with the batches of a success.
async fn answer(client: Client, body: Vec<u8>) -> (Reply, run::Answer) {
    let runtime = client.state.monoize_runtime.clone();
    let (mut opened, capture) =
        crate::capture::watching(client.state.capture.is_some(), open(client, body)).await;
    let headers = match &mut opened {
        Ok((headers, _)) => headers,
        Err(error) => &mut error.forwarded_headers,
    };
    // The routes do the same for HTTP.
    if runtime.read().await.mask_sensitive_info {
        headers.retain(|(name, _)| !crate::upstream::is_account_header(name.as_str()));
    }
    match opened {
        Ok((headers, answer)) => {
            let reply = Reply::new(StatusCode::OK, &headers, String::new());
            if let Some(capture) = &capture {
                capture.client_status(StatusCode::OK, &headers.into_iter().collect());
            }
            (reply, answer.recorded_by(capture))
        }
        Err(error) => {
            if let Some(capture) = capture {
                capture.refused(&error);
            }
            (refusal(error).await, run::Answer::nothing())
        }
    }
}

/// Starts the request as the HTTP endpoint does. The credential may have changed since the
/// connection opened.
async fn open(client: Client, body: Vec<u8>) -> AppResult<(ForwardedHeaders, run::Answer)> {
    let Client {
        state,
        mut headers,
        identity,
    } = client;
    let body = serde_json::from_slice(&body).map_err(|error| {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_json", error.to_string())
    })?;
    let auth = auth_tenant(&headers, &state.clone().for_request().await).await?;
    if principal(&auth) != identity {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "identity_changed",
            "reconnect with the current credential",
        ));
    }
    // The one in the handshake belongs to the connection.
    let request_id = uuid::Uuid::new_v4().to_string();
    if let Ok(id) = request_id.parse() {
        headers.insert("x-request-id", id);
    }
    let (caller, incoming) = accept(state, auth, headers, Some(request_id), body).await?;
    if incoming.request.stream == Some(true) {
        let OpenStream {
            headers,
            events,
            lifetime,
        } = super::exchange::open_stream(caller, incoming).await?;
        return Ok((headers, run::Answer::of_stream(events, lifetime)));
    }
    let (body, headers) = super::exchange::whole_response(caller, incoming).await?;
    Ok((headers, run::Answer::of_body(body).await?))
}

async fn refusal(mut error: AppError) -> Reply {
    let status = error.status;
    let headers = std::mem::take(&mut error.forwarded_headers);
    let response = error_response(DownstreamProtocol::Urp, error, None);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    let body = String::from_utf8_lossy(&body.unwrap_or_default()).into_owned();
    Reply::new(status, &headers, body)
}
