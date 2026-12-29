use crate::auth::{LiteRequestError, LiteRequestSummary};
use monoize_control::{HISTORY_LIMIT, Outcome, RequestEntry, Tokens};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

pub(super) struct History {
    recent: Mutex<VecDeque<Arc<RequestEntry>>>,
    events: broadcast::Sender<Arc<RequestEntry>>,
}

impl History {
    pub(super) fn new() -> Self {
        Self {
            recent: Mutex::new(VecDeque::with_capacity(HISTORY_LIMIT)),
            events: broadcast::channel(HISTORY_LIMIT).0,
        }
    }

    pub(super) fn subscribe(&self) -> (Vec<RequestEntry>, broadcast::Receiver<Arc<RequestEntry>>) {
        // The snapshot and the live cursor must have exactly the same cutoff. Do all
        // string copies and serialization outside the writers' critical section.
        let recent = self.recent.lock().unwrap();
        let entries: Vec<_> = recent.iter().cloned().collect();
        let events = self.events.subscribe();
        drop(recent);
        (
            entries.into_iter().map(Arc::unwrap_or_clone).collect(),
            events,
        )
    }

    fn push(&self, entry: RequestEntry) {
        let entry = Arc::new(entry);
        let mut recent = self.recent.lock().unwrap();
        if recent.len() == HISTORY_LIMIT {
            recent.pop_front();
        }
        recent.push_back(entry.clone());
        let _ = self.events.send(entry);
    }

    pub(super) fn summary(&self, summary: &LiteRequestSummary<'_>) {
        self.push(RequestEntry {
            id: request_id(summary.request_id),
            finished_at: jiff::Timestamp::now().as_millisecond(),
            model: summary.logical_model.into(),
            upstream_model: Some(summary.upstream_model.into()),
            upstream: Some(summary.provider_id.into()),
            duration_ms: summary.duration_ms,
            first_token_ms: summary.ttft_ms,
            tokens: summary.usage.map(|usage| Tokens {
                input: usage.input.unwrap_or_default(),
                cached: usage.cache_read.unwrap_or_default(),
                output: usage.output.unwrap_or_default(),
            }),
            outcome: if summary.client_gone {
                Outcome::Stopped
            } else {
                Outcome::Completed
            },
        });
    }

    pub(super) fn error(
        &self,
        error: &LiteRequestError<'_>,
        snapshot: &super::CompiledLiteSnapshot,
    ) {
        // Upstream error bodies can echo credentials even when log masking is disabled.
        let outcome = if error.code == "client_gone" {
            Outcome::Stopped
        } else {
            // Arbitrary extra headers can carry credentials. Mask longer matches first
            // so that a key which is also a prefix does not expose another key's tail.
            let outgoing = snapshot
                .providers
                .iter()
                .flat_map(|p| &p.channels)
                .flat_map(|c| {
                    std::iter::once(&c.api_key)
                        .chain(c.extra_headers.iter().flat_map(|h| h.values()))
                });
            let mut keys: Vec<_> = snapshot
                .inbound
                .secrets
                .iter()
                .chain(outgoing)
                .filter(|k| !k.is_empty() && error.message.contains(k.as_str()))
                .collect();
            keys.sort_unstable_by_key(|k| std::cmp::Reverse(k.len()));
            let mut message = std::borrow::Cow::Borrowed(error.message);
            for key in keys {
                message = message.replace(key, "***").into();
            }
            Outcome::Failed {
                status: error.status,
                message: crate::error_sanitize::truncate_error_detail(&message),
            }
        };
        self.push(RequestEntry {
            id: request_id(error.request_id),
            finished_at: jiff::Timestamp::now().as_millisecond(),
            model: error.logical_model.into(),
            upstream_model: None,
            upstream: error.provider_id.map(str::to_owned),
            duration_ms: error.duration_ms,
            first_token_ms: None,
            tokens: None,
            outcome,
        });
    }
}

fn request_id(id: Option<&str>) -> String {
    id.map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
}
