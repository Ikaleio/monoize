//! Two threads: one appends the pieces to a plain file per request, the other one compresses the
//! finished files. The first must keep up with the requests, so it never compresses anything.

use super::queue::{Blob, Body, Call, Event, Gap, Job, Lane, Room};
use super::shared::SharedTexts;
use super::{Finished, Opening, RequestCaptureStore};
use monoize_core::capture::Reason;
use monoize_core::payload::{self, Spool};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// How much of a running request a crash may cost.
const FLUSH_EVERY: Duration = Duration::from_secs(1);
const LEVEL: i32 = 3;
/// A request, its translation and its retries repeat the same conversation many megabytes apart.
/// Only one file is compressed at a time, so the memory for this window exists once.
const MAX_WINDOW_LOG: u32 = 27;
const MIN_WINDOW_LOG: u32 = 20;

/// Both threads hold a clone of `running` for as long as they live.
pub(super) fn spawn(
    store: RequestCaptureStore,
    jobs: Receiver<Job>,
    running: watch::Receiver<()>,
) -> io::Result<()> {
    let (finished, to_pack) = channel();
    let runtime = tokio::runtime::Handle::current();
    let writer = Writer {
        dir: store.dump_dir().to_owned(),
        open: HashMap::new(),
        finished,
    };
    let is_writing = running.clone();
    std::thread::Builder::new()
        .name("capture-write".into())
        .spawn(move || {
            writer.run(&jobs);
            drop(is_writing);
        })?;
    std::thread::Builder::new()
        .name("capture-pack".into())
        .spawn(move || {
            pack_all(&store, &runtime, &to_pack);
            drop(running);
        })?;
    Ok(())
}

struct Writer {
    dir: PathBuf,
    open: HashMap<u64, Recording>,
    finished: Sender<Finished>,
}

impl Writer {
    fn run(mut self, jobs: &Receiver<Job>) {
        let mut flushed_at = Instant::now();
        loop {
            match jobs.recv_timeout(FLUSH_EVERY) {
                Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    return self.each(|recording| recording.out.flush());
                }
                Ok(job) => self.take(job),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if flushed_at.elapsed() >= FLUSH_EVERY {
                self.each(|recording| recording.out.flush());
                flushed_at = Instant::now();
            }
        }
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Open(opening) => {
                let capture = opening.capture;
                match Recording::create(&self.dir, *opening) {
                    Ok(recording) => {
                        self.open.insert(capture, recording);
                    }
                    Err(error) => tracing::warn!("cannot start a request capture: {error}"),
                }
            }
            Job::Piece {
                capture,
                at_ms,
                event,
                room,
            } => self.with(capture, |it| it.piece(at_ms, event, &room)),
            Job::Gap {
                capture,
                at_ms,
                gap,
            } => self.with(capture, |it| it.gap(at_ms, gap, "busy")),
            Job::Close {
                capture,
                at_ms,
                reasons,
            } => {
                let Some(recording) = self.open.remove(&capture) else {
                    return;
                };
                let path = recording.path.clone();
                match recording.close(at_ms, reasons) {
                    Ok(finished) => {
                        let _ = self.finished.send(finished);
                    }
                    Err(error) => give_up(&path, &error),
                }
            }
            Job::Stop => unreachable!("ends the loop that calls this"),
        }
    }

    /// A capture that cannot be written ends here, and only this one.
    fn with(&mut self, capture: u64, write: impl FnOnce(&mut Recording) -> io::Result<()>) {
        let Some(recording) = self.open.get_mut(&capture) else {
            return;
        };
        if let Err(error) = write(recording) {
            give_up(&recording.path, &error);
            self.open.remove(&capture);
        }
    }

    fn each(&mut self, mut write: impl FnMut(&mut Recording) -> io::Result<()>) {
        self.open.retain(|_, recording| match write(recording) {
            Ok(()) => true,
            Err(error) => {
                give_up(&recording.path, &error);
                false
            }
        });
    }
}

fn give_up(path: &Path, error: &io::Error) {
    tracing::warn!("cannot write a request capture: {error}");
    let _ = fs::remove_file(path);
}

struct Output {
    file: BufWriter<File>,
    bytes: u64,
}

impl Write for Output {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buf)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Output {
    fn line(&mut self, line: &Value) -> io::Result<()> {
        serde_json::to_writer(&mut *self, line)?;
        self.write_all(b"\n")
    }

    /// A line whose last member comes from `write`, because it can be too large to build first.
    fn line_with(
        &mut self,
        head: &Value,
        member: &str,
        write: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut head = serde_json::to_vec(head)?;
        head.pop();
        self.write_all(&head)?;
        write!(self, ",\"{member}\":")?;
        write(self)?;
        self.write_all(b"}\n")
    }
}

struct Recording {
    opening: Opening,
    path: PathBuf,
    out: Output,
    /// The large texts that the file already has.
    blobs: HashSet<String>,
    /// The start of a character whose rest comes with the next bytes.
    tails: HashMap<Call, Vec<u8>>,
    /// What came after the file was full, with the time of the first piece.
    refused: Vec<(u64, Gap)>,
}

impl Recording {
    fn create(dir: &Path, opening: Opening) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{}.jsonl", opening.id));
        let mut out = Output {
            file: BufWriter::new(File::create_new(&path)?),
            bytes: 0,
        };
        out.line(&opening.first_line())?;
        Ok(Self {
            opening,
            path,
            out,
            blobs: HashSet::new(),
            tails: HashMap::new(),
            refused: Vec::new(),
        })
    }

    fn fits(&self, bytes: u64) -> bool {
        self.out.bytes.saturating_add(bytes) <= self.opening.max_bytes as u64
    }

    fn piece(&mut self, at_ms: u64, event: Event, room: &Room) -> io::Result<()> {
        // Large texts have a limit of their own, so that one of them cannot end the recording.
        let bytes = room.bytes() as u64 - event.blob_bytes();
        if !self.fits(bytes) {
            let (lane, call) = event.place();
            return self.refuse(at_ms, lane, call, bytes);
        }
        match event {
            Event::ClientRequest { headers, body } => {
                let head = json!({"k": "client_request", "t": at_ms, "headers": headers});
                self.body(&head, body)
            }
            Event::Attempt(info) => self.out.line(&super::attempt_line(&info, at_ms)),
            Event::Call {
                attempt,
                call,
                via,
                body,
            } => {
                let head = json!({"k": "call", "t": at_ms, "n": attempt, "c": call, "via": via});
                self.body(&head, body)
            }
            Event::CallHead {
                call,
                path,
                headers,
            } => self.out.line(&json!({
                "k": "call_head", "t": at_ms, "c": call, "path": path, "headers": headers,
            })),
            Event::Status {
                call: Some(call),
                status,
                headers,
            } => self.out.line(&json!({
                "k": "status", "t": at_ms, "c": call, "status": status, "headers": headers,
            })),
            Event::Status {
                call: None,
                status,
                headers,
            } => self.out.line(&json!({
                "k": "client_status", "t": at_ms, "status": status, "headers": headers,
            })),
            Event::Data { call, bytes } => {
                let text = self.whole_characters(call, &bytes);
                self.data(at_ms, call, &text)
            }
            Event::File { spool } => {
                let head = json!({"k": "client_data", "t": at_ms});
                self.out
                    .line_with(&head, "text", |out| write_file(out, &spool))
            }
            Event::Message { call, body } => {
                let head = json!({"k": "message", "t": at_ms, "c": call});
                match body {
                    // Another server wrote it, so it can contain line breaks.
                    Body::Text(text) => self.out.line_with(&head, "text", |out| {
                        out.write_all(b"\"")?;
                        payload::write_escaped(out, &text)?;
                        out.write_all(b"\"")
                    }),
                    body => self.body(&head, body),
                }
            }
            Event::AttemptEnd { attempt, error } => self.out.line(&json!({
                "k": "attempt_end", "t": at_ms, "n": attempt, "error": error,
            })),
        }
    }

    fn body(&mut self, head: &Value, body: Body) -> io::Result<()> {
        match body {
            Body::Text(text) => self.out.line_with(head, "body", |out| out.write_all(&text)),
            Body::Json { value, blobs } => {
                for blob in blobs {
                    self.blob(&blob)?;
                }
                self.out.line_with(head, "body", |out| {
                    serde_json::to_writer(out, &value).map_err(Into::into)
                })
            }
        }
    }

    fn blob(&mut self, blob: &Blob) -> io::Result<()> {
        if !self.blobs.insert(blob.id.clone()) {
            return Ok(());
        }
        let head = json!({"k": "blob", "id": blob.id, "bytes": blob.bytes});
        match &blob.source {
            Some(source) if self.fits(blob.bytes) => {
                let member = if source.is_list() { "json" } else { "text" };
                self.out
                    .line_with(&head, member, |out| payload::write_spooled(out, source))
            }
            _ => self
                .out
                .line_with(&head, "omitted", |out| out.write_all(b"true")),
        }
    }

    fn data(&mut self, at_ms: u64, call: Call, text: &str) -> io::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.out.line(&match call {
            Some(call) => json!({"k": "data", "t": at_ms, "c": call, "text": text}),
            None => json!({"k": "client_data", "t": at_ms, "text": text}),
        })
    }

    fn whole_characters(&mut self, call: Call, bytes: &[u8]) -> String {
        let tail = self.tails.entry(call).or_default();
        tail.extend_from_slice(bytes);
        let end = match std::str::from_utf8(tail) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            _ => tail.len(),
        };
        let rest = tail.split_off(end);
        let whole = std::mem::replace(tail, rest);
        String::from_utf8(whole)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }

    fn refuse(&mut self, at_ms: u64, lane: Lane, call: Call, bytes: u64) -> io::Result<()> {
        let known = self
            .refused
            .iter_mut()
            .find(|(_, gap)| gap.lane == lane && gap.call == call);
        match known {
            Some((_, gap)) => {
                gap.segments += 1;
                gap.bytes += bytes;
            }
            None => self.refused.push((
                at_ms,
                Gap {
                    lane,
                    call,
                    segments: 1,
                    bytes,
                },
            )),
        }
        Ok(())
    }

    fn gap(&mut self, at_ms: u64, gap: Gap, reason: &str) -> io::Result<()> {
        self.out.line(&json!({
            "k": "gap", "t": at_ms, "lane": gap.lane, "c": gap.call,
            "segments": gap.segments, "bytes": gap.bytes, "reason": reason,
        }))
    }

    fn close(mut self, at_ms: u64, reasons: Vec<Reason>) -> io::Result<Finished> {
        for (call, tail) in std::mem::take(&mut self.tails) {
            self.data(at_ms, call, &String::from_utf8_lossy(&tail))?;
        }
        for (first_ms, gap) in std::mem::take(&mut self.refused) {
            self.gap(first_ms, gap, "limit")?;
        }
        let is_abnormal = !reasons.is_empty();
        self.out.line(&json!({
            "k": "end", "t": at_ms, "abnormal": is_abnormal, "reasons": reasons,
        }))?;
        self.out.flush()?;
        Ok(Finished {
            opening: self.opening,
            is_abnormal,
        })
    }
}

fn write_file(out: &mut Output, spool: &Spool) -> io::Result<()> {
    let mut chunk = vec![0; payload::SPOOL_IO_CHUNK];
    let mut offset = 0;
    out.write_all(b"\"")?;
    while offset < spool.len() {
        let read = spool.read_at(offset, &mut chunk)?;
        if read == 0 {
            break;
        }
        payload::write_escaped(out, &chunk[..read])?;
        offset += read as u64;
    }
    out.write_all(b"\"")
}

fn pack_all(
    store: &RequestCaptureStore,
    runtime: &tokio::runtime::Handle,
    finished: &Receiver<Finished>,
) {
    // Files that the last process left behind come first.
    for next in store.left_behind().into_iter().chain(finished) {
        // The next process finds the others, so that nobody waits for them now.
        if store.is_stopping() {
            return;
        }
        runtime.block_on(store.keep(next));
    }
}

/// Compresses the plain file, without the texts in `shared`. Returns the bytes that belong to this
/// capture alone.
pub(super) fn pack(plain: &Path, packed: &Path, shared: &SharedTexts) -> io::Result<u64> {
    let source = File::open(plain)?;
    // Whoever reads the file needs as much memory as the window.
    let window = source.metadata()?.len().next_power_of_two().ilog2();
    let partial = packed.with_extension("partial");
    let mut encoder = zstd::Encoder::new(File::create(&partial)?, LEVEL)?;
    encoder.window_log(window.clamp(MIN_WINDOW_LOG, MAX_WINDOW_LOG))?;
    encoder.long_distance_matching(true)?;
    let mut mover = shared.mover(packed)?;
    let mut lines = BufReader::new(source);
    let mut line = Vec::new();
    while lines.read_until(b'\n', &mut line)? > 0 {
        mover.write(&line, &mut encoder)?;
        line.clear();
    }
    let size = encoder.finish()?.metadata()?.len();
    fs::rename(&partial, packed)?;
    Ok(size + mover.unshared_bytes)
}
