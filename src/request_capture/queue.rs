//! The way from the requests to the thread that writes captures. Its budget counts bytes, and a
//! piece that does not fit is refused at once: a slow disk must never slow a request down.

use crate::payload::{Spool, SpoolText};
use bytes::Bytes;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, mpsc};

/// What a piece costs besides its bytes, so that small ones cannot pile up for free.
const OVERHEAD: usize = 256;

#[derive(Clone)]
pub(super) struct Queue {
    jobs: mpsc::Sender<Job>,
    used: Arc<AtomicUsize>,
}

/// Room in the queue, free again once the writer drops it.
pub(super) struct Room {
    used: Arc<AtomicUsize>,
    bytes: usize,
}

impl Room {
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        self.used.fetch_sub(self.bytes, Relaxed);
    }
}

impl Queue {
    pub(super) fn new() -> (Self, mpsc::Receiver<Job>) {
        let (jobs, received) = mpsc::channel();
        let used = Arc::default();
        (Self { jobs, used }, received)
    }

    pub(super) fn limit() -> usize {
        crate::runtime_settings::current().request_capture_queue_max_bytes
    }

    pub(super) fn reserve(&self, bytes: usize) -> Option<Room> {
        let bytes = bytes.saturating_add(OVERHEAD);
        let limit = Self::limit();
        self.used
            .try_update(Relaxed, Relaxed, |used| {
                used.checked_add(bytes).filter(|total| *total <= limit)
            })
            .ok()?;
        Some(Room {
            used: self.used.clone(),
            bytes,
        })
    }

    /// Only fails when the writer is gone, and then nobody records any more.
    pub(super) fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }
}

pub(super) enum Job {
    Open(Box<super::Opening>),
    Piece {
        capture: u64,
        at_ms: u64,
        event: Event,
        room: Room,
    },
    /// Costs no room, because there is one per run of refused pieces at most.
    Gap {
        capture: u64,
        at_ms: u64,
        gap: Gap,
    },
    Close {
        capture: u64,
        at_ms: u64,
        reasons: Vec<Reason>,
    },
    /// Ends the writer. Requests that still run lose the rest of their capture.
    Stop,
}

/// `None` stands for the client, a number for one send to an upstream.
pub(super) type Call = Option<u32>;

pub(super) type Headers = Vec<(String, Option<String>)>;

pub(super) enum Event {
    ClientRequest {
        headers: Headers,
        body: Body,
    },
    Attempt(Box<super::AttemptInfo>),
    Call {
        attempt: u32,
        call: u32,
        via: &'static str,
        body: Body,
    },
    CallHead {
        call: u32,
        path: String,
        headers: Headers,
    },
    Status {
        call: Call,
        status: u16,
        headers: Headers,
    },
    /// Bytes as they came or went. They can end in the middle of a character.
    Data {
        call: Call,
        bytes: Bytes,
    },
    /// A frame to the client that was too large for the memory.
    File {
        spool: Arc<Spool>,
    },
    Message {
        call: u32,
        body: Body,
    },
    AttemptEnd {
        attempt: u32,
        error: Option<Value>,
    },
}

impl Event {
    /// Where a gap belongs when this piece is missing.
    pub(super) fn place(&self) -> (Lane, Call) {
        match self {
            Self::ClientRequest { .. } => (Lane::ClientRequest, None),
            Self::Attempt(_) => (Lane::UpstreamRequest, None),
            Self::Call { call, .. } | Self::CallHead { call, .. } => {
                (Lane::UpstreamRequest, Some(*call))
            }
            Self::Status { call, .. } | Self::Data { call, .. } => match call {
                Some(_) => (Lane::UpstreamResponse, *call),
                None => (Lane::ClientResponse, None),
            },
            Self::File { .. } => (Lane::ClientResponse, None),
            Self::Message { call, .. } => (Lane::UpstreamResponse, Some(*call)),
            Self::AttemptEnd { .. } => (Lane::UpstreamResponse, None),
        }
    }

    /// The part of its size that belongs to large texts.
    pub(super) fn blob_bytes(&self) -> u64 {
        let (Self::ClientRequest { body, .. }
        | Self::Call { body, .. }
        | Self::Message { body, .. }) = self
        else {
            return 0;
        };
        match body {
            Body::Text(_) => 0,
            Body::Json { blobs, .. } => blobs
                .iter()
                .filter(|blob| blob.source.is_some())
                .map(|blob| blob.bytes)
                .sum(),
        }
    }
}

pub(super) enum Body {
    /// A complete JSON text, shared with the transport that sends it.
    Text(Bytes),
    /// Large texts are markers in here, and `blobs` has what they stand for.
    Json { value: Value, blobs: Vec<Blob> },
}

pub(super) struct Blob {
    pub(super) id: String,
    pub(super) bytes: u64,
    /// `None` when it is too large to be recorded.
    pub(super) source: Option<SpoolText>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Lane {
    ClientRequest,
    UpstreamRequest,
    UpstreamResponse,
    ClientResponse,
}

#[derive(Clone, Copy)]
pub(super) struct Gap {
    pub(super) lane: Lane,
    pub(super) call: Call,
    pub(super) segments: u64,
    pub(super) bytes: u64,
}

/// Why a capture is worth keeping longer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    Error,
    Retried,
    NoUsage,
    ClientLeft,
}
