//! One request of a socket, from its start until the other end has the whole answer.

use super::exchange::Lifetime;
use super::session::{HOLD_FOR, Session};
use super::*;
use crate::payload::Spool;
use crate::payload::sse::WireEvent;
use crate::request_capture::Recorder;
use crate::upstream_websocket::native::link::Outbox;
use crate::urp::{
    remote::frame::{PIECE, WINDOW},
    remote::reply::Reply,
};
use std::collections::VecDeque;
use std::ops::Range;
use tokio::time::Instant;

/// A quiet stream says this often that it still works, as a comment does in SSE.
const ALIVE_EVERY: Duration = Duration::from_secs(15);

pub(super) enum Command {
    /// The other end has so many records and needs them no more.
    Confirm(u32),
    /// A new connection wants the records after the first `count`.
    Resume {
        count: u32,
        outbox: Outbox,
    },
    /// The client of the other end left, but the other end still wants the cost.
    Finish,
    Cancel,
}

pub(super) struct Run {
    stream: u32,
    session: Arc<Session>,
    /// Absent while the connection is broken.
    outbox: Option<Outbox>,
    commands: mpsc::UnboundedReceiver<Command>,
    records: Records,
    is_settled: bool,
    _charge: memory::Charge,
}

impl Run {
    pub(super) fn new(
        stream: u32,
        session: Arc<Session>,
        outbox: Outbox,
        commands: mpsc::UnboundedReceiver<Command>,
        charge: memory::Charge,
    ) -> Self {
        Self {
            stream,
            session,
            outbox: Some(outbox),
            commands,
            records: Records::new(),
            is_settled: false,
            _charge: charge,
        }
    }

    pub(super) async fn drive(mut self, request: impl Future<Output = (Reply, Answer)> + Send) {
        let mut request = Box::pin(request);
        let mut answer = None;
        let mut is_told = false;
        let mut is_finishing = false;
        let mut hold_until = Instant::now() + HOLD_FOR;
        let mut alive = tokio::time::interval(ALIVE_EVERY);
        alive.reset();
        while !(self.records.are_done() && answer.as_ref().is_some_and(Answer::is_over)) {
            let outbox = self.outbox.clone();
            let connected = outbox.as_ref();
            // Once the answer is complete, only the last confirmation is missing.
            let is_waiting = connected.is_none() || self.records.are_sent_to_the_end();
            tokio::select! {
                biased;
                command = self.commands.recv() => match command {
                    Some(Command::Confirm(count)) => self.records.confirm(count),
                    Some(Command::Resume { count, outbox }) => {
                        self.outbox = Some(outbox);
                        if !self.records.rewind(count) {
                            return;
                        }
                        is_told = false;
                    }
                    Some(Command::Finish) => {
                        is_finishing = true;
                        if let Some(answer) = &mut answer {
                            answer.finish();
                        }
                    }
                    Some(Command::Cancel) | None => {
                        self.is_settled = true;
                        return;
                    }
                },
                permit = reserve(connected), if !is_told || self.records.may_send() => {
                    let Some(permit) = permit else {
                        self.outbox = None;
                        hold_until = Instant::now() + HOLD_FOR;
                        continue;
                    };
                    permit.send(match std::mem::replace(&mut is_told, true) {
                        false => Record::new(Kind::Taken, self.stream),
                        true => self.records.next(self.stream).await,
                    });
                    alive.reset();
                    if self.records.are_sent_to_the_end() {
                        hold_until = Instant::now() + HOLD_FOR;
                    }
                }
                opened = &mut request, if answer.is_none() => {
                    let (reply, mut batches) = opened;
                    if is_finishing {
                        batches.finish();
                    }
                    let kind = match reply.is_success() {
                        true => Kind::Accepted,
                        false => Kind::Refused,
                    };
                    self.records.push(kind, Data::Bytes(reply.to_json()));
                    answer = Some(batches);
                }
                (kind, data) = next_batch(&mut answer), if self.records.have_room() => {
                    self.records.push(kind, data);
                }
                () = closed(connected) => {
                    self.outbox = None;
                    hold_until = Instant::now() + HOLD_FOR;
                }
                () = tokio::time::sleep_until(hold_until), if is_waiting => return,
                _ = alive.tick(), if is_told => {
                    if let Some(outbox) = connected {
                        let _ = outbox.try_send(Record::new(Kind::Alive, self.stream));
                    }
                }
            }
        }
        self.is_settled = true;
    }
}

/// Also when the task panics.
impl Drop for Run {
    fn drop(&mut self) {
        if !self.is_settled
            && let Some(outbox) = &self.outbox
        {
            let _ = outbox.try_send(Record::new(Kind::Lost, self.stream));
        }
        self.session.forget(self.stream, self.is_settled);
    }
}

/// `None` when the connection is over.
async fn reserve(outbox: Option<&Outbox>) -> Option<mpsc::Permit<'_, Record>> {
    match outbox {
        Some(outbox) => outbox.reserve().await.ok(),
        None => future::pending().await,
    }
}

async fn closed(outbox: Option<&Outbox>) {
    match outbox {
        Some(outbox) => outbox.closed().await,
        None => future::pending().await,
    }
}

async fn next_batch(answer: &mut Option<Answer>) -> (Kind, Data) {
    match answer {
        Some(answer) if !answer.is_over() => answer.next().await,
        _ => future::pending().await,
    }
}

/// The batches of the gateway, one for a client that did not ask for a stream.
pub(super) struct Answer {
    /// Closed before the exchange is over, it would count as a client that left.
    events: Option<mpsc::Receiver<WireEvent>>,
    lifetime: Option<Lifetime>,
    capture: Option<Recorder>,
}

enum Data {
    Bytes(Bytes),
    File(Arc<Spool>, Range<u64>),
}

impl Answer {
    /// Of a request that failed.
    pub(super) fn nothing() -> Self {
        Self {
            events: None,
            lifetime: None,
            capture: None,
        }
    }

    pub(super) fn recorded_by(self, capture: Option<Recorder>) -> Self {
        Self { capture, ..self }
    }

    pub(super) fn of_stream(events: mpsc::Receiver<WireEvent>, lifetime: Lifetime) -> Self {
        Self {
            events: Some(events),
            lifetime: Some(lifetime),
            capture: None,
        }
    }

    pub(super) async fn of_body(body: Value) -> AppResult<Self> {
        let batch = remote::as_batch(body);
        let encoded = if payload::contains_large(&batch) {
            let payload = payload::current();
            let encode =
                move || WireEvent::json_with_payload(Some(remote::END), &batch, payload.as_deref());
            let encoded = payload::spawn_blocking(encode).await;
            encoded.map_err(std::io::Error::other).flatten()
        } else {
            WireEvent::json_with_payload(Some(remote::END), &batch, None)
        };
        let event = encoded.map_err(|error| {
            let status = StatusCode::BAD_GATEWAY;
            AppError::new(status, "stream_encode_failed", error.to_string())
        })?;
        let (sender, events) = mpsc::channel(1);
        let _ = sender.try_send(event);
        Ok(Self {
            events: Some(events),
            lifetime: None,
            capture: None,
        })
    }

    /// Makes the exchange believe that its client left, and still takes what it sends.
    fn finish(&mut self) {
        self.lifetime = None;
    }

    fn is_over(&self) -> bool {
        self.events.is_none()
    }

    /// The next batch. After the last one, which can come without data, the exchange may still have
    /// something to do. Can be cancelled.
    async fn next(&mut self) -> (Kind, Data) {
        let event = match &mut self.events {
            Some(events) => events.recv().await,
            None => None,
        };
        match (&self.capture, &event) {
            (Some(capture), Some(WireEvent::Bytes(event))) => capture.client_data(event),
            (Some(capture), Some(WireEvent::File(file))) => capture.client_file(file),
            (_, None) => self.capture = None,
            _ => {}
        }
        match event {
            Some(WireEvent::Bytes(event)) => {
                let (is_end, data) = body_of(&event, event.len() as u64);
                (
                    batch(is_end),
                    Data::Bytes(event.slice(data.start as usize..data.end as usize)),
                )
            }
            Some(WireEvent::File(file)) => {
                let mut start = [0; 32];
                // A file that cannot be read fails again when it is sent.
                let read = file.read_at(0, &mut start).unwrap_or(0);
                let (is_end, data) = body_of(&start[..read], file.len());
                (batch(is_end), Data::File(file, data))
            }
            Some(WireEvent::Abort) => {
                let message = Bytes::from_static(b"the connection to the provider broke");
                (Kind::Broken, Data::Bytes(message))
            }
            None => {
                self.events = None;
                (Kind::End, Data::Bytes(Bytes::new()))
            }
        }
    }
}

fn batch(is_end: bool) -> Kind {
    if is_end { Kind::End } else { Kind::Batch }
}

/// Finds the JSON text in an SSE event of [`remote::StreamEncoder`], which is a single line, and
/// tells whether the event is the last one.
fn body_of(event: &[u8], len: u64) -> (bool, Range<u64>) {
    const DATA: &[u8] = b"data: ";
    let name = event.iter().position(|byte| *byte == b'\n');
    let (is_end, start) = match (event.starts_with(DATA), name) {
        (false, Some(name)) => (true, name + 1 + DATA.len()),
        _ => (false, DATA.len()),
    };
    let end = len.saturating_sub(b"\n\n".len() as u64);
    (is_end, start as u64..end.max(start as u64))
}

/// The numbered records of a stream that the other end has not confirmed.
struct Records {
    held: VecDeque<Held>,
    /// The number of the first one in `held`.
    first: u32,
    /// How many of `held` are on their way, and their bytes.
    sent: usize,
    sent_bytes: usize,
    bytes: usize,
    has_end: bool,
    charge: memory::Charge,
    charged: usize,
}

struct Held {
    kind: Kind,
    continues: bool,
    data: Data,
    size: usize,
}

impl Records {
    fn new() -> Self {
        Self {
            held: VecDeque::new(),
            first: 0,
            sent: 0,
            sent_bytes: 0,
            bytes: 0,
            has_end: false,
            charge: memory::Charge::new(memory::Kind::Work),
            charged: 0,
        }
    }

    /// Takes nothing after the end.
    fn push(&mut self, kind: Kind, data: Data) {
        if self.has_end {
            return;
        }
        let range = match &data {
            Data::Bytes(bytes) => 0..bytes.len() as u64,
            Data::File(_, range) => range.clone(),
        };
        let mut start = range.start;
        loop {
            let end = range.end.min(start + PIECE as u64);
            let size = (end - start) as usize;
            self.bytes += size;
            self.held.push_back(Held {
                kind,
                continues: end < range.end,
                data: match &data {
                    Data::Bytes(bytes) => Data::Bytes(bytes.slice(start as usize..end as usize)),
                    Data::File(file, _) => Data::File(file.clone(), start..end),
                },
                size,
            });
            start = end;
            if start >= range.end {
                break;
            }
        }
        self.has_end |= matches!(kind, Kind::Refused | Kind::End | Kind::Broken);
    }

    /// Whether to read on from the provider. Without a reader at the other end this stops, and so
    /// does the provider, as with any slow client.
    fn have_room(&mut self) -> bool {
        const STEP: usize = 2 * PIECE;
        if self.bytes >= WINDOW {
            return false;
        }
        if self.bytes >= self.charged {
            if !self.charge.try_grow(STEP) {
                // The records that are already here are enough to go on with.
                return self.held.is_empty();
            }
            self.charged += STEP;
        }
        true
    }

    fn may_send(&self) -> bool {
        self.sent < self.held.len() && self.sent_bytes < WINDOW
    }

    /// The next record to send, see [`Records::may_send`].
    async fn next(&mut self, stream: u32) -> Record {
        let held = &self.held[self.sent];
        let data = match &held.data {
            Data::Bytes(bytes) => Some(bytes.clone()),
            Data::File(file, range) => read(file.clone(), range.clone()).await,
        };
        let data = data.unwrap_or_else(|| self.break_off("cannot read a payload file"));
        let held = &self.held[self.sent];
        self.sent += 1;
        self.sent_bytes += held.size;
        Record {
            kind: held.kind,
            stream,
            continues: held.continues,
            data,
        }
    }

    /// Replaces everything that was not sent by an error.
    fn break_off(&mut self, message: &'static str) -> Bytes {
        self.has_end = false;
        self.held.truncate(self.sent);
        self.bytes = self.held.iter().map(|held| held.size).sum();
        let message = Bytes::from_static(message.as_bytes());
        self.push(Kind::Broken, Data::Bytes(message.clone()));
        message
    }

    fn confirm(&mut self, count: u32) {
        let done = count.saturating_sub(self.first) as usize;
        for held in self.held.drain(..done.min(self.sent)) {
            self.first += 1;
            self.sent -= 1;
            self.sent_bytes -= held.size;
            self.bytes -= held.size;
        }
    }

    /// Goes back to the records after the first `count`. `false` when they are gone.
    fn rewind(&mut self, count: u32) -> bool {
        self.confirm(count);
        self.sent = 0;
        self.sent_bytes = 0;
        self.first == count
    }

    fn are_sent_to_the_end(&self) -> bool {
        self.has_end && self.sent == self.held.len()
    }

    /// Whether the other end has the whole answer.
    fn are_done(&self) -> bool {
        self.has_end && self.held.is_empty()
    }
}

async fn read(file: Arc<Spool>, range: Range<u64>) -> Option<Bytes> {
    let read = move || {
        let mut data = vec![0; (range.end - range.start) as usize];
        let mut filled = 0;
        while filled < data.len() {
            match file.read_at(range.start + filled as u64, &mut data[filled..]) {
                Ok(0) | Err(_) => return None,
                Ok(count) => filled += count,
            }
        }
        Some(data.into())
    };
    tokio::task::spawn_blocking(read).await.ok()?
}
