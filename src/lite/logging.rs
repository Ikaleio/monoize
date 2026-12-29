use super::cli::LogFormat;
use super::term::{
    AMBER, BOLD_WHITE, CORAL, CYAN, EMERALD, GREEN, MAGENTA, SLATE, VIOLET, stdout_color, styled,
};
use super::{LiteRequestError, LiteRequestSummary};
use monoize_core::upstream_websocket::{DispatchInput, DispatchTransport};
use std::fmt;
use std::io::{self, BufWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, MakeWriter};
use tracing_subscriber::registry::LookupSpan;

const REQUEST_TARGET: &str = "monoize::lite::request";
static PRETTY_ANSI: AtomicBool = AtomicBool::new(false);

struct NonBlockingWriter {
    sender: SyncSender<Vec<u8>>,
}

pub struct FlushGuard {
    sender: SyncSender<Vec<u8>>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

impl Drop for FlushGuard {
    fn drop(&mut self) {
        // The global subscriber outlives main, so dropping the last sender is not an option.
        let _ = self.sender.send(Vec::new());
        if let Some(worker) = self.worker.take()
            && let Ok(Err(error)) = worker.join()
        {
            eprintln!("Lite log writer failed: {error}");
        }
    }
}

fn drain(receiver: Receiver<Vec<u8>>) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout());
    while let Ok(first) = receiver.recv() {
        for line in std::iter::once(first).chain(receiver.try_iter()) {
            if line.is_empty() {
                return out.flush();
            }
            out.write_all(&line)?;
        }
        out.flush()?;
    }
    out.flush()
}

impl<'a> MakeWriter<'a> for NonBlockingWriter {
    type Writer = &'a NonBlockingWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

impl Write for &NonBlockingWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let mut line = bytes.to_vec();
        // One tracing event is one physical line, even for multi-line upstream errors.
        let end = line.len() - usize::from(line.last() == Some(&b'\n'));
        for byte in &mut line[..end] {
            if matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
        if let Err(TrySendError::Full(line) | TrySendError::Disconnected(line)) =
            self.sender.try_send(line)
        {
            io::stdout().write_all(&line)?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stdout().flush()
    }
}

struct Pretty;

impl<S, N> FormatEvent<S, N> for Pretty
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let level = *meta.level();
        let ansi = writer.has_ansi_escapes();
        let ts = jiff::Timestamp::now().strftime("%H:%M:%S");
        write!(writer, "{} ", styled(ts, SLATE, ansi))?;
        let (badge_style, badge) = match level {
            Level::ERROR => (CORAL, "✗ ERR "),
            Level::WARN => (AMBER, "▲ WARN"),
            Level::INFO => (EMERALD, "● INFO"),
            _ => (CYAN, "· DBG "),
        };
        write!(writer, "{} ", styled(badge, badge_style, ansi))?;
        if meta.target() == REQUEST_TARGET {
            // JSON also receives typed fields; don't repeat them after the compact summary.
            let mut result = Ok(());
            event.record(
                &mut |field: &tracing::field::Field, value: &dyn fmt::Debug| {
                    if field.name() == "message" {
                        result = write!(writer, "{value:?}");
                    }
                },
            );
            result?;
        } else {
            ctx.format_fields(writer.by_ref(), event)?;
        }
        writeln!(writer)
    }
}

pub fn init_logging(format: LogFormat) -> Result<FlushGuard, String> {
    let (sender, receiver) = sync_channel(4096);
    let worker = thread::Builder::new()
        .name("lite-log".into())
        .spawn(move || drain(receiver))
        .map_err(|error| error.to_string())?;
    let guard = FlushGuard {
        sender: sender.clone(),
        worker: Some(worker),
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(NonBlockingWriter { sender });
    match format {
        LogFormat::Pretty => {
            let ansi = stdout_color();
            PRETTY_ANSI.store(ansi, Ordering::Relaxed);
            subscriber.with_ansi(ansi).event_format(Pretty).try_init()
        }
        LogFormat::Json => {
            PRETTY_ANSI.store(false, Ordering::Relaxed);
            subscriber.json().try_init()
        }
    }
    .map_err(|error| error.to_string())?;
    Ok(guard)
}

fn format_duration(milliseconds: u64) -> String {
    if milliseconds < 1000 {
        format!("{milliseconds}ms")
    } else {
        format!("{:.2}s", milliseconds as f64 / 1000.0)
    }
}

fn latency_style(milliseconds: u64, fast_ms: u64, slow_ms: u64) -> yansi::Style {
    if milliseconds < fast_ms {
        GREEN
    } else if milliseconds < slow_ms {
        AMBER
    } else {
        CORAL
    }
}

struct StyledSummary<'a>(&'a LiteRequestSummary<'a>, bool);

impl fmt::Display for StyledSummary<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (s, ansi) = (self.0, self.1);
        let flow = if s.is_stream {
            styled("▸", CYAN, ansi)
        } else {
            styled("•", SLATE, ansi)
        };
        write!(
            f,
            "{flow} {} {}",
            styled("200", EMERALD, ansi),
            styled(s.upstream_model, BOLD_WHITE, ansi)
        )?;
        if s.logical_model != s.upstream_model {
            write!(
                f,
                " {} {}",
                styled("<-", SLATE, ansi),
                styled(s.logical_model, CYAN, ansi)
            )?;
        }
        write!(
            f,
            " {} {} ",
            styled("via", SLATE, ansi),
            styled(s.provider_id, VIOLET, ansi)
        )?;
        match s.dispatch {
            Some(dispatch) if dispatch.transport == DispatchTransport::Websocket => {
                match dispatch.input {
                    DispatchInput::Delta => {
                        let tag = format!("[ws:delta +{}]", dispatch.reused_items);
                        write!(f, "{}", styled(tag, EMERALD, ansi))?;
                    }
                    DispatchInput::Full => write!(f, "{}", styled("[ws:full]", CYAN, ansi))?,
                    DispatchInput::Replayed => {
                        write!(f, "{}", styled("[ws:replayed]", AMBER, ansi))?
                    }
                }
            }
            _ => write!(f, "{}", styled("[http]", SLATE, ansi))?,
        }
        if s.client_gone {
            write!(f, " {}", styled("[client_gone]", AMBER, ansi))?;
        }
        if let Some(usage) = s.usage {
            let used = |count: Option<u64>| count.filter(|count| *count > 0);
            let input = usage.input.unwrap_or(0);
            write!(f, " {}{input}", styled("in=", SLATE, ansi))?;
            if let Some(cached) = used(usage.cache_read) {
                write!(f, "{}", styled(format!("(cache={cached})"), GREEN, ansi))?;
            }
            let output = usage.output.unwrap_or(0);
            write!(f, " {}{output}", styled("out=", SLATE, ansi))?;
            if let Some(reasoning) = used(usage.reasoning) {
                write!(
                    f,
                    "{}",
                    styled(format!("(think={reasoning})"), MAGENTA, ansi)
                )?;
            }
        }
        if let Some(ttft) = s.ttft_ms {
            write!(
                f,
                " {}{}",
                styled("ttft=", SLATE, ansi),
                styled(format!("{ttft}ms"), latency_style(ttft, 600, 2000), ansi)
            )?;
        } else if let Some(ttfb) = s.ttfb_ms {
            write!(
                f,
                " {}{}",
                styled("ttfb=", SLATE, ansi),
                styled(format!("{ttfb}ms"), latency_style(ttfb, 800, 2500), ansi)
            )?;
        }
        let dur = format_duration(s.duration_ms);
        write!(
            f,
            " {}",
            styled(dur, latency_style(s.duration_ms, 2000, 8000), ansi)
        )
    }
}

impl fmt::Display for LiteRequestSummary<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        StyledSummary(self, false).fmt(f)
    }
}

struct StyledError<'a>(&'a LiteRequestError<'a>, bool);

impl fmt::Display for StyledError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (e, ansi) = (self.0, self.1);
        let status_style = if e.status >= 500 { CORAL } else { AMBER };
        write!(
            f,
            "{} {}",
            styled(e.status, status_style, ansi),
            styled(e.logical_model, BOLD_WHITE, ansi)
        )?;
        if let Some(provider) = e.provider_id {
            write!(
                f,
                " {} {}",
                styled("via", SLATE, ansi),
                styled(provider, VIOLET, ansi)
            )?;
        }
        write!(
            f,
            " {} {} {}",
            styled(format!("[{}]", e.code), status_style, ansi),
            e.message,
            styled(format_duration(e.duration_ms), SLATE, ansi)
        )
    }
}

impl fmt::Display for LiteRequestError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        StyledError(self, false).fmt(f)
    }
}

pub(super) fn log_summary(summary: LiteRequestSummary<'_>) {
    if !tracing::enabled!(target: REQUEST_TARGET, Level::INFO) {
        return;
    }
    let styled = StyledSummary(&summary, PRETTY_ANSI.load(Ordering::Relaxed));
    tracing::info!(
        target: REQUEST_TARGET,
        status = 200,
        request_id = summary.request_id,
        model = summary.logical_model,
        upstream_model = summary.upstream_model,
        provider = summary.provider_id,
        channel = summary.channel_id,
        stream = summary.is_stream,
        client_gone = summary.client_gone,
        input_tokens = summary.usage.and_then(|usage| usage.input),
        output_tokens = summary.usage.and_then(|usage| usage.output),
        cache_tokens = summary.usage.and_then(|usage| usage.cache_read),
        reasoning_tokens = summary.usage.and_then(|usage| usage.reasoning),
        transport = if summary.dispatch.is_some_and(|d| d.transport == DispatchTransport::Websocket) { "ws" } else { "http" },
        input = summary.dispatch.map(|d| match d.input {
            DispatchInput::Full => "full",
            DispatchInput::Delta => "delta",
            DispatchInput::Replayed => "replayed",
        }),
        reused_items = summary.dispatch.map(|d| d.reused_items),
        ttft_ms = summary.ttft_ms,
        ttfb_ms = summary.ttfb_ms,
        duration_ms = summary.duration_ms,
        "{styled}"
    );
}

pub(super) fn log_error(error: LiteRequestError<'_>, mask: bool) {
    if !tracing::enabled!(target: REQUEST_TARGET, Level::WARN) {
        return;
    }
    let masked = mask.then(|| monoize_core::error_sanitize::mask_sensitive_text(error.message));
    let error = LiteRequestError {
        message: masked.as_deref().unwrap_or(error.message),
        ..error
    };
    let styled = StyledError(&error, PRETTY_ANSI.load(Ordering::Relaxed));
    tracing::warn!(
        target: REQUEST_TARGET,
        status = error.status,
        request_id = error.request_id,
        model = error.logical_model,
        provider = error.provider_id,
        channel = error.channel_id,
        stream = error.is_stream,
        code = error.code,
        duration_ms = error.duration_ms,
        "{styled}"
    );
}
