use super::*;
use history::Digest;
use pool::{Anchor, Socket};
use std::sync::{Mutex, Weak};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

const MAX_ACTIVE: usize = 16;
const MAX_NAMES: usize = 32;
const QUEUE_BYTES: usize = 1 << 20;

struct Packet {
    text: String,
    _bytes: OwnedSemaphorePermit,
}

struct Lane {
    inbox: mpsc::Sender<Packet>,
    bytes: Arc<Semaphore>,
    identity: Option<Digest>,
    anchor: Option<Arc<Anchor>>,
    parent: Option<Arc<Anchor>>,
}

struct Command {
    text: String,
    sent: oneshot::Sender<Result<(), String>>,
}

#[derive(Default)]
struct Table {
    /// Names are never recycled: a late event cannot reach a subsequent user.
    issued: usize,
    lanes: HashMap<usize, Lane>,
    closed: bool,
}

pub(super) struct Hub {
    pub route: Digest,
    pub born: Instant,
    table: Arc<Mutex<Table>>,
    send: mpsc::Sender<Command>,
}

pub(super) struct Registration {
    hub: Arc<Hub>,
    id: usize,
}

impl Registration {
    pub fn id(&self) -> usize {
        self.id
    }

    pub fn tag_bytes(&self) -> usize {
        ",\"stream_id\":\"\"".len() + self.id.ilog10() as usize + 1
    }

    pub fn begin(&self, continuing: bool) {
        if let Some(lane) = self.hub.table.lock().unwrap().lanes.get_mut(&self.id) {
            // An unmarked background turn can look exactly like a continuation.
            // Keep one generation addressable for a later sibling, not the input.
            lane.parent = lane.anchor.take().filter(|_| continuing);
        }
    }

    pub fn publish(&self, anchor: Option<Arc<Anchor>>) {
        if let Some(lane) = self.hub.table.lock().unwrap().lanes.get_mut(&self.id) {
            if anchor.is_none() {
                lane.parent = None;
            }
            lane.anchor = anchor;
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.hub.table.lock().unwrap().lanes.remove(&self.id);
    }
}

impl Hub {
    pub fn start(
        socket: Socket,
        permit: OwnedSemaphorePermit,
        scope: pool::Scope,
        born: Instant,
        pool: Weak<WsPool>,
    ) -> (Arc<Self>, Socket, Registration) {
        let (send, commands) = mpsc::channel(MAX_ACTIVE);
        let table = Arc::new(Mutex::new(Table::default()));
        let hub = Arc::new(Self {
            route: scope.route,
            born,
            table: table.clone(),
            send,
        });
        let (stream, registration) = hub.open(scope.identity).expect("first lane on a new hub");
        tokio::spawn(drive(socket, permit, table, commands, pool, scope.route));
        (hub, stream, registration)
    }

    pub fn parent(
        &self,
        history: &History,
        previous: Option<&str>,
        identity: Option<Digest>,
        auto: bool,
    ) -> Option<(Arc<Anchor>, usize)> {
        let table = self.table.lock().unwrap();
        table
            .lanes
            .values()
            .filter(|lane| lane.anchor.is_some())
            .flat_map(|lane| {
                lane.anchor
                    .iter()
                    .filter(move |_| previous.is_some() || identity != lane.identity)
                    .chain(lane.parent.iter())
            })
            .filter(|anchor| previous.map_or(auto, |public| anchor.public == public))
            .filter_map(|anchor| Some((anchor, history.tail(anchor.tip)?)))
            .max_by_key(|(_, len)| *len)
            .map(|(anchor, len)| (anchor.clone(), len))
    }

    pub fn open(self: &Arc<Self>, identity: Option<Digest>) -> Option<(Socket, Registration)> {
        let mut table = self.table.lock().unwrap();
        if table.closed || table.lanes.len() >= MAX_ACTIVE || table.issued >= MAX_NAMES {
            return None;
        }
        table.issued += 1;
        let id = table.issued;
        let (inbox, frames) = mpsc::channel(64);
        table.lanes.insert(
            id,
            Lane {
                inbox,
                identity,
                bytes: Arc::new(Semaphore::new(QUEUE_BYTES)),
                anchor: None,
                parent: None,
            },
        );
        let stream = Stream {
            id,
            frames,
            send: self.send.clone(),
        };
        Some((
            Box::new(stream),
            Registration {
                hub: self.clone(),
                id,
            },
        ))
    }
}

struct Stream {
    id: usize,
    frames: mpsc::Receiver<Packet>,
    send: mpsc::Sender<Command>,
}

#[async_trait]
impl ResponsesWsSession for Stream {
    async fn send_text(&mut self, mut text: String) -> Result<(), String> {
        use std::fmt::Write;
        // All producers serialize a JSON object. Append the field without
        // parsing or cloning an arbitrarily large response.create body.
        if text.pop() != Some('}') {
            return Err("invalid WS object".into());
        }
        write!(text, ",\"stream_id\":\"{}\"}}", self.id).unwrap();
        let (sent, ack) = oneshot::channel();
        self.send
            .try_send(Command { text, sent })
            .map_err(|_| "upstream WS writer unavailable".to_owned())?;
        ack.await
            .map_err(|_| "upstream WS writer disconnected".to_owned())?
    }

    async fn next_text(&mut self) -> Result<Option<String>, String> {
        Ok(self.frames.recv().await.map(|frame| frame.text))
    }

    async fn close(&mut self) {
        self.frames.close();
    }
}

async fn drive(
    mut socket: Socket,
    _permit: OwnedSemaphorePermit,
    table: Arc<Mutex<Table>>,
    mut commands: mpsc::Receiver<Command>,
    pool: Weak<WsPool>,
    route: Digest,
) {
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(cmd) = command else { break };
                let result = timeout(Duration::from_secs(15), socket.send_text(cmd.text)).await
                    .unwrap_or_else(|_| Err("upstream WS write timed out".into()));
                let failed = result.is_err();
                let _ = cmd.sent.send(result);
                if failed { break; }
            }
            next = socket.next_text() => {
                let Ok(Some(text)) = next else { break };
                let Ok(mut value) = serde_json::from_str::<Value>(&text) else { break };
                let stream = value.as_object_mut().and_then(|obj| obj.remove("stream_id"));
                let id = match stream {
                    Some(Value::String(id)) => match id.parse::<usize>() {
                        Ok(n) if n > 0 && !id.starts_with('0') => n,
                        _ => break,
                    },
                    None => {
                        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
                        if kind != "error" && !kind.starts_with("response.") { continue; }
                        // An untagged frame can only be attributed if this socket
                        // has never served a second lane. Do not guess or replay.
                        if let Some(pool) = pool.upgrade() { pool.reject_mux(route); }
                        let mut state = table.lock().unwrap();
                        state.closed = true;
                        if state.issued != 1 { break; }
                        1
                    }
                    _ => break,
                };
                let n = text.len();
                drop(text);
                let clean = value.to_string();
                let mut state = table.lock().unwrap();
                let Some(lane) = state.lanes.get(&id) else { continue };
                let Ok(credit) = lane.bytes.clone().try_acquire_many_owned(n.min(QUEUE_BYTES) as u32) else {
                    state.lanes.remove(&id);
                    metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
                    continue;
                };
                let packet = Packet { text: clean, _bytes: credit };
                if lane.inbox.try_send(packet).is_err() {
                    state.lanes.remove(&id);
                    metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
                }
            }
        }
    }
    {
        let mut state = table.lock().unwrap();
        state.closed = true;
        state.lanes.clear();
    }
    let _ = timeout(Duration::from_secs(1), socket.close()).await;
}
