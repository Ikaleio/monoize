//! One request on the socket and its answer.

use super::super::ByteCharge;
use super::*;
use crate::error::{AppError, AppResult};
use crate::payload::{self, JsonInput};
use crate::urp::{remote::draft::Chunk, remote::frame::CONFIRM_EVERY, remote::reply::Reply};
use axum::http::{Response, StatusCode};
use std::pin::pin;
use tokio::time::timeout_at;

/// How long a stream tries to go on after its connection broke. The far server waits longer.
const RESUME_FOR: Duration = Duration::from_secs(50);

/// A socket that breaks this often while it takes one request is of no use.
const MAX_REPEATS: u32 = 10;

pub(crate) struct Stream {
    session: Arc<Session>,
    connection: Arc<Connection>,
    number: u32,
    records: mpsc::UnboundedReceiver<Record>,
    queued: Arc<AtomicUsize>,
    /// The request, until the far server has it.
    draft: Option<(Draft, ByteCharge)>,
    /// How often the request had to be sent again.
    repeats: u32,
    /// How many numbered records arrived, and the bytes that the far server still holds for them.
    received: u32,
    unconfirmed: usize,
    batch: Batch,
    has_ended: bool,
    /// The far server was asked to finish, see [`Stream::leave`].
    is_finishing: bool,
}

/// What a caller has to hear of.
enum News {
    Reply(Response<String>),
    Batch(Value),
}

struct Closed;

impl Stream {
    pub(super) async fn open(
        session: Arc<Session>,
        connection: Arc<Connection>,
        draft: Draft,
        charge: ByteCharge,
    ) -> Option<Self> {
        let mut stream = Self {
            number: session.next_stream.fetch_add(1, Ordering::AcqRel),
            session,
            connection: connection.clone(),
            records: mpsc::unbounded_channel().1,
            queued: Arc::default(),
            draft: Some((draft, charge)),
            repeats: 0,
            received: 0,
            unconfirmed: 0,
            batch: Batch::default(),
            has_ended: false,
            is_finishing: false,
        };
        // A request that is cut off never runs.
        (stream.attach(connection) && stream.send(false).await.is_ok()).then_some(stream)
    }

    fn attach(&mut self, connection: Arc<Connection>) -> bool {
        let (records, inbox) = mpsc::unbounded_channel();
        self.records = inbox;
        self.queued = Arc::default();
        self.connection = connection;
        let inbox = Inbox {
            records,
            queued: self.queued.clone(),
        };
        self.connection.shared.attach(self.number, inbox)
    }

    async fn send(&self, in_full: bool) -> Result<(), Closed> {
        let Some((draft, _)) = &self.draft else {
            return Ok(());
        };
        let known = &self.connection.shared.known;
        let mut letter = known.lock().unwrap().write(draft, in_full);
        let mut held = Bytes::new();
        for chunk in std::mem::take(&mut letter.chunks) {
            match chunk {
                Chunk::Bytes(bytes) => self.send_pieces(&mut held, bytes.into()).await?,
                Chunk::File { text, step } => {
                    let mut content = pin!(payload::json_stream(Value::String(text)));
                    let mut size = 0;
                    while let Some(bytes) = content.next().await {
                        let bytes = bytes.map_err(|_| Closed)?;
                        size += bytes.len();
                        self.send_pieces(&mut held, bytes).await?;
                    }
                    letter.set_size(step, size);
                }
            }
        }
        let outbox = &self.connection.outbox;
        let last = outbox.reserve().await.map_err(|_| Closed)?;
        // The far server puts the request on its shelf at its last byte. The order of requests has
        // to be the same here.
        let mut known = known.lock().unwrap();
        last.send(self.piece(held, false));
        known.sent(letter);
        Ok(())
    }

    /// Sends all but the last piece, because that one ends the request.
    async fn send_pieces(&self, held: &mut Bytes, mut bytes: Bytes) -> Result<(), Closed> {
        while !bytes.is_empty() {
            let piece = bytes.split_to(bytes.len().min(PIECE));
            let before = std::mem::replace(held, piece);
            if !before.is_empty() {
                let sent = self.connection.outbox.send(self.piece(before, true)).await;
                sent.map_err(|_| Closed)?;
            }
        }
        Ok(())
    }

    fn piece(&self, data: Bytes, continues: bool) -> Record {
        Record {
            continues,
            data,
            ..Record::new(Kind::Request, self.number)
        }
    }

    /// What HTTP tells with its status line and headers. An error has a body, and nothing follows it.
    /// Call this before [`Stream::next`]. `idle_ms` starts again with every sign that the far server
    /// still works on the request.
    pub(crate) async fn reply(&mut self, idle_ms: u64) -> AppResult<Response<String>> {
        match self.news(idle_ms).await? {
            Some(News::Reply(reply)) => Ok(reply),
            Some(News::Batch(_)) | None => Err(self.fail(malformed("an answer without a reply"))),
        }
    }

    /// The next batch for [`StreamDecoder`](crate::urp::remote::StreamDecoder), or `None` after
    /// the last one.
    pub(crate) async fn next(&mut self, idle_ms: u64) -> AppResult<Option<Value>> {
        match self.news(idle_ms).await? {
            Some(News::Batch(batch)) => Ok(Some(batch)),
            Some(News::Reply(_)) => Err(self.fail(malformed("a second reply"))),
            None => Ok(None),
        }
    }

    /// Says that nobody waits for the answer any more. The far server then ends the stream as soon
    /// as its own settings allow. `false` when it is too old to know that.
    pub(crate) fn leave(&mut self) -> bool {
        self.is_finishing = self.connection.knows_finish;
        if self.is_finishing {
            self.tell(Kind::Finish);
        }
        self.is_finishing
    }

    /// Sends a record without data, also when the outbox is full and the stream about to end.
    fn tell(&self, kind: Kind) {
        let outbox = &self.connection.outbox;
        let record = Record::new(kind, self.number);
        if let Err(mpsc::error::TrySendError::Full(record)) = outbox.try_send(record) {
            let outbox = outbox.clone();
            tokio::spawn(async move { outbox.send(record).await });
        }
    }

    async fn news(&mut self, idle_ms: u64) -> AppResult<Option<News>> {
        let idle = Duration::from_millis(idle_ms.max(1));
        let mut deadline = Instant::now() + idle;
        while !self.has_ended {
            match timeout_at(deadline, self.records.recv()).await {
                Err(_) => {
                    let message = "the other Monoize sent nothing for too long";
                    let status = StatusCode::GATEWAY_TIMEOUT;
                    return Err(failure(status, "upstream_timeout", message));
                }
                Ok(None) => self.resume(deadline).await?,
                Ok(Some(record)) => {
                    self.confirm(&record);
                    if let Some(news) = self.take(record).await? {
                        return Ok(Some(news));
                    }
                }
            }
            deadline = Instant::now() + idle;
        }
        Ok(None)
    }

    async fn take(&mut self, record: Record) -> AppResult<Option<News>> {
        if !matches!(record.kind, Kind::Missed | Kind::Absent) {
            self.draft = None;
        }
        match record.kind {
            Kind::Missed | Kind::Absent => self.repeat().await?,
            Kind::Lost => return Err(self.fail(delivery_unknown())),
            Kind::Broken => {
                let message = String::from_utf8_lossy(&record.data);
                let code = payload::sse::UPSTREAM_STREAM_INTERRUPTED;
                return Err(self.fail(failure(StatusCode::BAD_GATEWAY, code, &message)));
            }
            Kind::Accepted | Kind::Refused | Kind::Batch | Kind::End => {
                let is_reply = matches!(record.kind, Kind::Accepted | Kind::Refused);
                let is_end = record.is_last_of_stream();
                let value = self.batch.push(record);
                let value = value.map_err(|error| malformed(&error.to_string()))?;
                self.has_ended = is_end;
                return match value {
                    Some(value) if is_reply => {
                        let reply = serde_json::from_value(value).ok();
                        let reply = reply.and_then(Reply::into_response);
                        let reply = reply.ok_or_else(|| malformed("malformed reply"))?;
                        Ok(Some(News::Reply(reply)))
                    }
                    value => Ok(value.map(News::Batch)),
                };
            }
            _ => {}
        }
        Ok(None)
    }

    fn fail(&mut self, error: AppError) -> AppError {
        self.has_ended = true;
        error
    }

    /// Sends the request again after the far server said that it did not run.
    async fn repeat(&mut self) -> AppResult<()> {
        self.repeats += 1;
        if self.draft.is_none() || self.repeats > MAX_REPEATS {
            return Err(self.fail(failure(
                StatusCode::BAD_GATEWAY,
                "upstream_websocket_not_delivered",
                "the request did not reach the other Monoize, and did not run there",
            )));
        }
        metrics::counter!("monoize_urp_repeated_requests_total").increment(1);
        // A connection that breaks on the way closes the inbox too, and the stream resumes there.
        let _ = self.send(true).await;
        Ok(())
    }

    /// Tells the far server what it can forget. Only its memory depends on it, so a full outbox is
    /// no reason to wait.
    fn confirm(&mut self, record: &Record) {
        let size = record.data.len();
        self.queued.fetch_sub(size, Ordering::Relaxed);
        if !record.is_numbered() {
            return;
        }
        self.received += 1;
        self.unconfirmed += size;
        if self.unconfirmed >= CONFIRM_EVERY || record.is_last_of_stream() {
            let confirm = Record::count(Kind::Confirm, self.number, self.received);
            if self.connection.outbox.try_send(confirm).is_ok() {
                self.unconfirmed = 0;
            }
        }
    }

    /// Asks for the rest of the stream on a new connection. The request itself is not sent again,
    /// because it may be running.
    async fn resume(&mut self, idle: Instant) -> AppResult<()> {
        let deadline = idle.min(Instant::now() + RESUME_FOR);
        let mut pause = Duration::from_millis(100);
        loop {
            let connecting = timeout_at(deadline, self.session.connect()).await;
            if let Ok(Ok(connection)) = connecting
                && self.attach(connection)
            {
                let ask = Record::count(Kind::Resume, self.number, self.received);
                if self.connection.outbox.send(ask).await.is_ok() {
                    metrics::counter!("monoize_urp_resumes_total").increment(1);
                    self.unconfirmed = 0;
                    if self.is_finishing {
                        // The connection may have broken before the far server heard it.
                        self.leave();
                    }
                    return Ok(());
                }
            }
            if Instant::now() + pause >= deadline {
                return Err(self.fail(delivery_unknown()));
            }
            sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(5));
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.connection.shared.detach(self.number);
        if !self.has_ended {
            self.tell(Kind::Cancel);
        }
    }
}

fn failure(status: StatusCode, code: &str, message: &str) -> AppError {
    AppError::new(status, code, message).with_type("server_error")
}

fn delivery_unknown() -> AppError {
    failure(
        StatusCode::BAD_GATEWAY,
        "upstream_websocket_delivery_unknown",
        "the URP socket broke and the other Monoize does not know the request any more",
    )
}

fn malformed(message: &str) -> AppError {
    failure(
        StatusCode::BAD_GATEWAY,
        "invalid_upstream_response",
        message,
    )
}

/// The pieces of a batch so far. Large strings go to files while they arrive.
#[derive(Default)]
struct Batch(Option<Box<JsonInput>>);

impl Batch {
    fn push(&mut self, record: Record) -> Result<Option<Value>, payload::ReadError> {
        let Record {
            continues, data, ..
        } = record;
        let is_whole = self.0.is_none() && !continues;
        if is_whole && data.is_empty() {
            return Ok(None);
        }
        // What looks like the name of a file is content, and `JsonInput` treats it as such.
        if is_whole && !payload::contains_spool_marker_bytes(&payload::plain_markers(&data)) {
            return Ok(Some(serde_json::from_slice(&data)?));
        }
        let new = || Box::new(JsonInput::new(payload::current().unwrap_or_default()));
        let mut input = self.0.take().unwrap_or_else(new);
        input.push(&data)?;
        if continues {
            self.0 = Some(input);
            return Ok(None);
        }
        input.finish().map(Some)
    }
}
