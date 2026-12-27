//! Records, and the messages that carry them over a socket.
//!
//! - Every binary message holds whole records. Large data is cut into records of at most
//!   [`PIECE`] bytes, so that one stream never keeps the others waiting for long.
//! - A record is one byte with its kind and flags, the number of its stream, its length unless it
//!   is the last one of the message, and its data.
//! - All messages of one direction are one zstd stream, flushed after each message. A short record
//!   then costs little more than what is new in it.

use bytes::Bytes;
use std::io::{self, Write};
use zstd::stream::raw::{CParameter, DParameter};
use zstd::stream::write::{Decoder, Encoder};

/// The WebSocket subprotocol. A server of another version does not confirm it.
pub(crate) const PROTOCOL: &str = "urp.v3";
/// Both ends name `zstd` here when they can compress.
pub(crate) const ENCODING_HEADER: &str = "x-urp-encoding";
pub(crate) const ZSTD: &str = "zstd";
/// The id of the session and the number of its next stream, see [`Kind::Resume`].
pub(crate) const SESSION_HEADER: &str = "x-urp-session";
/// How many bytes the far server keeps for later requests, see [`super::shelf`].
pub(crate) const KEEP_HEADER: &str = "x-urp-keep";
/// The far server names it when it knows [`Kind::Finish`].
pub(crate) const FINISH_HEADER: &str = "x-urp-finish";

pub(crate) const PIECE: usize = 32 * 1024;
/// What a receiver accepts as one message, before and after it is unpacked. A sender stays far
/// below it, so anything larger is an attack and ends the connection.
pub(crate) const MAX_MESSAGE: usize = 4 * PIECE;
/// How many bytes of one stream may be on the way. The rest waits at the far server, which stops
/// reading from its provider at the same size.
pub(crate) const WINDOW: usize = 2 * 1024 * 1024;
/// How many bytes the client server takes before it confirms them.
pub(crate) const CONFIRM_EVERY: usize = 64 * 1024;

const LEVEL: i32 = 3;
/// 1 MiB of history in each direction. A receiver refuses a larger one, because it has to hold it.
const WINDOW_LOG: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    /// A piece of a request, see [`super::draft`].
    Request,
    /// The client left. Nobody reads the rest of the stream.
    Cancel,
    /// How many numbered records of the stream arrived. The far server forgets those.
    Confirm,
    /// Asks on a new connection for the rest of a stream, after so many numbered records.
    Resume,

    /// The request runs.
    Taken,
    /// The request refers to something that the far server does not know. It did not run.
    Missed,
    /// The request never arrived in full. It did not run and never will.
    Absent,
    /// The far server cannot tell whether the request ran.
    Lost,
    /// The far server still waits for its provider.
    Alive,

    /// The provider accepted the request, see [`super::reply`]. This and the kinds below are
    /// numbered.
    Accepted,
    /// An HTTP error in the place of an answer.
    Refused,
    Batch,
    /// The last batch, or no data when the stream closed without one.
    End,
    /// The connection to the provider broke. Its message is the data.
    Broken,

    /// The far server keeps nothing any more. Not about a stream, like the next one.
    Forgot,
    /// The far server is about to stop. It ends what runs, and takes nothing new.
    Leaving,

    /// From the client: nobody reads the answer any more, but its cost still matters. The far server
    /// ends the stream as soon as its own settings allow.
    Finish,
}

const KINDS: [Kind; 17] = [
    Kind::Request,
    Kind::Cancel,
    Kind::Confirm,
    Kind::Resume,
    Kind::Taken,
    Kind::Missed,
    Kind::Absent,
    Kind::Lost,
    Kind::Alive,
    Kind::Accepted,
    Kind::Refused,
    Kind::Batch,
    Kind::End,
    Kind::Broken,
    Kind::Forgot,
    Kind::Leaving,
    Kind::Finish,
];

const KIND: u8 = 0x1f;
/// Another record of the same data follows.
const CONTINUES: u8 = 0x20;
/// A length stands in front of the data, because another record follows in the message.
const SIZED: u8 = 0x40;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Record {
    pub(crate) kind: Kind,
    pub(crate) stream: u32,
    pub(crate) continues: bool,
    pub(crate) data: Bytes,
}

impl Record {
    pub(crate) fn new(kind: Kind, stream: u32) -> Self {
        Self {
            kind,
            stream,
            continues: false,
            data: Bytes::new(),
        }
    }

    /// [`Kind::Confirm`] or [`Kind::Resume`].
    pub(crate) fn count(kind: Kind, stream: u32, count: u32) -> Self {
        let mut data = Vec::with_capacity(5);
        put_number(&mut data, count);
        Self {
            data: data.into(),
            ..Self::new(kind, stream)
        }
    }

    pub(crate) fn read_count(&self) -> Option<u32> {
        take_number(&mut &*self.data)
    }

    /// Whether the record is part of the answer, which a new connection continues.
    pub(crate) fn is_numbered(&self) -> bool {
        matches!(
            self.kind,
            Kind::Accepted | Kind::Refused | Kind::Batch | Kind::End | Kind::Broken
        )
    }

    pub(crate) fn is_last_of_stream(&self) -> bool {
        matches!(
            self.kind,
            Kind::Refused | Kind::End | Kind::Broken | Kind::Lost
        ) && !self.continues
    }
}

/// Seven bits a byte, the lowest first. The high bit says that another byte follows.
pub(super) fn put_number(out: &mut Vec<u8>, mut number: u32) {
    while number >= 0x80 {
        out.push(number as u8 | 0x80);
        number >>= 7;
    }
    out.push(number as u8);
}

pub(super) fn take_number(data: &mut &[u8]) -> Option<u32> {
    let mut number = 0;
    for shift in (0..35).step_by(7) {
        let (byte, rest) = data.split_first()?;
        *data = rest;
        number |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return u32::try_from(number).ok();
        }
    }
    None
}

/// Collects records into the next message.
pub(crate) struct Packer {
    plain: Vec<u8>,
    zstd: Option<Encoder<'static, Vec<u8>>>,
}

impl Packer {
    /// How much data a sender puts into one message before it starts the next one.
    pub(crate) const ROOM: usize = PIECE;

    pub(crate) fn new(is_compressed: bool) -> io::Result<Self> {
        let zstd = is_compressed.then(|| {
            let mut zstd = Encoder::new(Vec::new(), LEVEL)?;
            zstd.set_parameter(CParameter::WindowLog(WINDOW_LOG))?;
            io::Result::Ok(zstd)
        });
        Ok(Self {
            plain: Vec::new(),
            zstd: zstd.transpose()?,
        })
    }

    /// `followed` says that another record goes into the same message.
    pub(crate) fn push(&mut self, record: &Record, followed: bool) {
        let mut head = record.kind as u8;
        if record.continues {
            head |= CONTINUES;
        }
        if followed {
            head |= SIZED;
        }
        self.plain.push(head);
        put_number(&mut self.plain, record.stream);
        if followed {
            put_number(&mut self.plain, record.data.len() as u32);
        }
        self.plain.extend_from_slice(&record.data);
    }

    pub(crate) fn finish(&mut self) -> io::Result<Vec<u8>> {
        let Some(zstd) = &mut self.zstd else {
            return Ok(std::mem::take(&mut self.plain));
        };
        zstd.write_all(&self.plain)?;
        zstd.flush()?;
        self.plain.clear();
        Ok(std::mem::take(zstd.get_mut()))
    }
}

/// Takes messages apart.
pub(crate) struct Unpacker {
    zstd: Option<Decoder<'static, Limited>>,
}

impl Unpacker {
    pub(crate) fn new(is_compressed: bool) -> io::Result<Self> {
        let zstd = is_compressed.then(|| {
            let mut zstd = Decoder::new(Limited::default())?;
            zstd.set_parameter(DParameter::WindowLogMax(WINDOW_LOG))?;
            io::Result::Ok(zstd)
        });
        Ok(Self {
            zstd: zstd.transpose()?,
        })
    }

    pub(crate) fn records(&mut self, message: Bytes) -> io::Result<Vec<Record>> {
        let mut plain = match &mut self.zstd {
            None => message,
            Some(zstd) => {
                zstd.write_all(&message)?;
                zstd.flush()?;
                std::mem::take(&mut zstd.get_mut().0).into()
            }
        };
        let mut records = Vec::new();
        while !plain.is_empty() {
            let record = take_record(&mut plain);
            records.push(record.ok_or_else(|| io::Error::other("malformed URP record"))?);
        }
        Ok(records)
    }
}

fn take_record(plain: &mut Bytes) -> Option<Record> {
    let mut rest = &plain[..];
    let (&head, after) = rest.split_first()?;
    rest = after;
    let kind = *KINDS.get(usize::from(head & KIND))?;
    let stream = take_number(&mut rest)?;
    let size = match head & SIZED {
        0 => rest.len(),
        _ => take_number(&mut rest)? as usize,
    };
    let start = plain.len() - rest.len();
    if size > rest.len() {
        return None;
    }
    let mut data = plain.split_off(start);
    *plain = data.split_off(size);
    Some(Record {
        kind,
        stream,
        continues: head & CONTINUES != 0,
        data,
    })
}

/// Output of a decompressor that must not grow without end.
#[derive(Default)]
struct Limited(Vec<u8>);

impl Write for Limited {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.0.len() + data.len() > MAX_MESSAGE {
            return Err(io::Error::other("URP message is too large"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
