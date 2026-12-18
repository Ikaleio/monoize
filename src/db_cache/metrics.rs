use super::SpoolRequestLog;
use std::time::Duration;

const SLOW_COMMIT_THRESHOLD: Duration = Duration::from_secs(2);

pub(crate) fn observe_commit(kind: &'static str, scheduled: Duration, elapsed: Duration) {
    observe_commit_batch(kind, scheduled, std::iter::once(elapsed));
}

/// `scheduled` is the batching delay a write waits for on purpose. The
/// histogram keeps the full event-to-commit time; only time beyond that delay
/// counts toward the slow-commit warning.
pub(crate) fn observe_commit_batch(
    kind: &'static str,
    scheduled: Duration,
    durations: impl IntoIterator<Item = Duration>,
) {
    let threshold = scheduled + SLOW_COMMIT_THRESHOLD;
    let mut slow_count = 0u64;
    let mut max_slow_ms = 0u128;
    for elapsed in durations {
        metrics::histogram!("monoize_db_event_to_commit_seconds", "kind" => kind)
            .record(elapsed.as_secs_f64());
        if elapsed >= threshold {
            slow_count += 1;
            max_slow_ms = max_slow_ms.max(elapsed.as_millis());
        }
    }
    if slow_count > 0 {
        metrics::counter!("monoize_db_commits_over_two_seconds_total", "kind" => kind)
            .increment(slow_count);
        tracing::warn!(
            kind,
            count = slow_count,
            elapsed_ms = max_slow_ms,
            "business write took over two seconds to commit"
        );
    }
}

pub(crate) fn observe_log_commit_batch(logs: &[SpoolRequestLog], committed_us: i64) {
    observe_commit_batch(
        "request_log",
        Duration::ZERO,
        logs.iter().filter_map(|log| {
            let event = log.terminal_at_unix_us?;
            let micros = committed_us.saturating_sub(event).max(0) as u64;
            Some(Duration::from_micros(micros))
        }),
    );
}
