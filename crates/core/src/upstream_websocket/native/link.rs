//! Carries records over a WebSocket, in the same way at both ends.

use crate::urp::remote::frame::{Packer, Record, Unpacker};
use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use std::io;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval, timeout};

/// The way into a socket. It holds few records, so a stream waits here and not in memory. Streams
/// that wait get their turn in the order in which they came, and each has one record at a time.
pub(crate) type Outbox = mpsc::Sender<Record>;

pub(crate) const OUTBOX: usize = 8;

/// The client server asks this often for a sign of life, also while it sends or gets data.
const PING_EVERY: Duration = Duration::from_secs(10);
/// A socket without any message for so long is dead, whatever TCP says.
const SILENCE: Duration = Duration::from_secs(30);
const WRITE_DEADLINE: Duration = Duration::from_secs(30);

/// Writes until every outbox is gone or the socket breaks. A sink takes `None` for a ping.
pub(crate) async fn write(
    mut sink: impl Sink<Option<Bytes>> + Unpin,
    mut records: mpsc::Receiver<Record>,
    mut packer: Packer,
    with_pings: bool,
) {
    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.reset();
    loop {
        let message = tokio::select! {
            record = records.recv() => match record {
                Some(record) => match pack(record, &mut records, &mut packer) {
                    Ok(message) => Some(message.into()),
                    Err(error) => return tracing::error!(%error, "cannot pack a URP message"),
                },
                None => break,
            },
            _ = ping.tick(), if with_pings => None,
        };
        if !matches!(
            timeout(WRITE_DEADLINE, sink.send(message)).await,
            Ok(Ok(()))
        ) {
            return;
        }
    }
    let _ = timeout(Duration::from_secs(1), sink.close()).await;
}

/// Puts everything that already waits into one message, up to its usual size.
fn pack(
    mut record: Record,
    records: &mut mpsc::Receiver<Record>,
    packer: &mut Packer,
) -> io::Result<Vec<u8>> {
    let mut room = Packer::ROOM.saturating_sub(record.data.len());
    while room > 0
        && let Ok(next) = records.try_recv()
    {
        room = room.saturating_sub(next.data.len());
        packer.push(&record, true);
        record = next;
    }
    packer.push(&record, false);
    packer.finish()
}

/// Yields the binary messages of the other end, an empty one for a sign of life, and `None` for
/// the end.
pub(crate) struct Reader<S> {
    pub(crate) messages: S,
    pub(crate) unpacker: Unpacker,
}

impl<S: Stream<Item = Option<Bytes>> + Unpin> Reader<S> {
    /// The records of the next message, or `None` when the connection is over. Can be cancelled.
    pub(crate) async fn next(&mut self) -> Option<Vec<Record>> {
        loop {
            let message = timeout(SILENCE, self.messages.next()).await.ok()???;
            if message.is_empty() {
                continue;
            }
            match self.unpacker.records(message) {
                Ok(records) => return Some(records),
                Err(error) => {
                    tracing::warn!(%error, "the other Monoize broke the URP protocol");
                    return None;
                }
            }
        }
    }
}
