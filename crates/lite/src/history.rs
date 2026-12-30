use super::{CompiledLiteSnapshot, service::Control};
use jiff::Timestamp;
use monoize_core::{
    auth::AuthResult,
    gateway::host::{LoggedError, Outcome, RequestLogContext},
    handlers::MonoizeAttempt,
    monoize_routing::console::{LIVE_USAGE_WINDOW_SECONDS, ProviderLiveUsage},
    request_log::*,
    timestamps,
    urp::Usage,
};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;
mod routes;
pub(super) use routes::routes;

const LIMIT: usize = 500;
#[derive(Default)]
struct Rows {
    recent: VecDeque<Arc<RequestLogRow>>,
    pending: HashMap<String, Arc<RequestLogRow>>,
}

pub(super) struct History {
    rows: Mutex<Rows>,
    events: broadcast::Sender<Arc<RequestLogRow>>,
}

impl History {
    pub(super) fn new() -> Self {
        Self {
            rows: Mutex::default(),
            events: broadcast::channel(LIMIT).0,
        }
    }

    pub(super) fn usage(&self) -> HashMap<String, ProviderLiveUsage> {
        let now = Timestamp::now().as_millisecond();
        let mut result = HashMap::<String, ProviderLiveUsage>::new();
        let rows: Vec<_> = self.rows.lock().unwrap().recent.iter().cloned().collect();
        for row in rows {
            let Some(id) = row.provider.id.as_ref() else {
                continue;
            };
            let ms = timestamps::parse(&row.created_at).unwrap().as_millisecond();
            if !(now - LIVE_USAGE_WINDOW_SECONDS * 1000..=now).contains(&ms) {
                continue;
            }
            let rate = result.entry(id.clone()).or_default();
            rate.rpm += 1;
            rate.tpm = rate
                .tpm
                .saturating_add(row.tokens.input.unwrap_or_default())
                .saturating_add(row.tokens.output.unwrap_or_default());
        }
        result
    }

    pub(super) fn open(
        &self,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        attempt: Option<&MonoizeAttempt>,
    ) -> Option<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let row = Arc::new(base(id.clone(), auth, context, attempt));
        let mut rows = self.rows.lock().unwrap();
        if rows.pending.len() >= LIMIT {
            return None;
        }
        rows.pending.insert(id.clone(), row.clone());
        let _ = self.events.send(row);
        Some(id)
    }

    pub(super) fn cancel(&self, id: &str) {
        let mut rows = self.rows.lock().unwrap();
        if let Some(pending) = rows.pending.remove(id) {
            let mut row = RequestLogRow {
                id: pending.id.clone(),
                request_id: pending.request_id.clone(),
                api_key: pending.api_key.as_ref().map(|key| RequestLogApiKey {
                    id: key.id.clone(),
                    name: key.name.clone(),
                }),
                model: pending.model.clone(),
                usage: pending.usage.clone(),
                is_stream: pending.is_stream,
                created_at: pending.created_at.clone(),
                ..Default::default()
            };
            row.status = REQUEST_LOG_STATUS_CLIENT_GONE.into();
            let _ = self.events.send(Arc::new(row));
        }
    }

    pub(super) fn finish(
        &self,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        outcome: &Outcome<'_>,
        snapshot: &CompiledLiteSnapshot,
        pending: Option<String>,
    ) {
        let (attempt, usage, ttfb, ttft, tried, error) = match outcome {
            Outcome::Success(a, s) => (
                Some(*a),
                s.usage,
                s.ttfb_ms,
                s.ttft_ms,
                &s.tried_providers,
                None,
            ),
            Outcome::Error(a, e, tried) => {
                (*a, None, None, None, tried, Some(LoggedError::from(*e)))
            }
            Outcome::StreamError(a, s) => (
                Some(*a),
                s.usage,
                s.ttfb_ms,
                s.ttft_ms,
                &s.tried_providers,
                Some(LoggedError::from(s.error)),
            ),
        };
        let mut row = base(
            pending.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            auth,
            context,
            attempt,
        );
        row.timing = RequestLogTiming::new(
            Some(context.started_at.elapsed().as_millis() as i64),
            ttfb.map(|n| n as i64),
            ttft.map(|n| n as i64),
        );
        if let Outcome::Success(_, success) = outcome {
            row.status = if success.client_gone {
                REQUEST_LOG_STATUS_CLIENT_GONE
            } else {
                REQUEST_LOG_STATUS_SUCCESS
            }
            .into();
            row.upstream_dispatch = success.upstream_dispatch;
            row.arrived_at_once = success.meter.is_some_and(|meter| meter.arrived_at_once());
            row.upstream_response_model = success.upstream_response_model.clone();
        }
        if let Some(error) = error {
            row.status = if error.code == "client_gone" {
                REQUEST_LOG_STATUS_CLIENT_GONE
            } else {
                REQUEST_LOG_STATUS_ERROR
            }
            .into();
            row.error = RequestLogError {
                code: Some(error.code.into()),
                message: Some(error.message.into()),
                http_status: Some(i64::from(error.status)),
            };
        }
        if !tried.is_empty() {
            row.tried_providers = serde_json::to_value(&tried[..tried.len().min(32)]).ok();
        }
        if let Some(usage) = usage.filter(|u| u.has_counts()) {
            apply_usage(&mut row, usage);
        }
        redact(&mut row, snapshot, auth.passthrough_api_key.as_deref());
        let mut rows = self.rows.lock().unwrap();
        if let Some(pending) = rows.pending.remove(&row.id) {
            row.created_at.clone_from(&pending.created_at);
        }
        let row = Arc::new(row);
        if rows.recent.len() == LIMIT {
            rows.recent.pop_front();
        }
        rows.recent.push_back(row.clone());
        let _ = self.events.send(row);
    }
}

fn bounded(value: &str) -> String {
    value[..value.floor_char_boundary(4096)].to_owned()
}

fn base(
    id: String,
    auth: &AuthResult,
    context: RequestLogContext<'_>,
    attempt: Option<&MonoizeAttempt>,
) -> RequestLogRow {
    let mut row = RequestLogRow {
        request_id: Some(context.request_id.unwrap_or(&id).to_owned()),
        id,
        created_at: timestamps::rfc3339(Timestamp::now() - context.started_at.elapsed()),
        model: bounded(context.model),
        usage: redirect_metadata(auth.requested_model.as_deref()),
        status: REQUEST_LOG_STATUS_PENDING.into(),
        is_stream: context.is_stream,
        request_ip: context.request_ip.map(str::to_owned),
        request_kind: auth.internal_source.map(str::to_owned),
        api_key: auth
            .api_key_id
            .as_ref()
            .filter(|_| auth.passthrough_api_key.is_none())
            .map(|id| RequestLogApiKey {
                id: Some(id.clone()),
                name: auth.api_key_name.clone(),
            }),
        reasoning_effort: context.reasoning_effort.map(str::to_owned),
        session_ids: auth.client_session_ids.clone(),
        ..Default::default()
    };
    if let Some(a) = attempt {
        row.provider.multiplier = Some(monoize_core::exact_decimal::Multiplier::ONE);
        row.provider.id = Some(a.provider_id.clone());
        row.provider.name = Some(a.provider_name.clone());
        row.channel.id = Some(a.channel_id.clone());
        row.channel.name = Some(a.channel_name.clone());
        row.upstream_model = Some(bounded(&a.upstream_model));
        row.effective_provider_type = Some(a.provider_type.as_str().into());
        row.affinity = RequestLogAffinity {
            hit: a.affinity_hit,
            key_hash: a.affinity_key_hash.clone(),
            target: a.affinity_target.clone(),
        };
        row.session_affinity_value = a.session_affinity_value.clone();
    }
    row
}

fn apply_usage(row: &mut RequestLogRow, usage: &Usage) {
    let counts = usage.total();
    let number = |n: Option<u64>| n.and_then(|v| i64::try_from(v).ok());
    let used = |n: Option<u64>| number(n).filter(|v| *v > 0);
    row.tokens = RequestLogTokens {
        input: number(counts.input),
        output: number(counts.output),
        cache_read: used(counts.cache_read),
        cache_creation: used(counts.cache_write),
        tool_prompt: used(counts.tool_prompt),
        reasoning: used(counts.reasoning),
        accepted_prediction: used(counts.accepted_prediction),
        rejected_prediction: used(counts.rejected_prediction),
    };
    update_usage_breakdown(&mut row.usage, usage, &counts);
}

fn redact(row: &mut RequestLogRow, snapshot: &CompiledLiteSnapshot, passthrough: Option<&str>) {
    let sanitize = |s: &mut String| {
        snapshot.secrets.redact(s, passthrough);
        if s.len() > 2048 {
            *s = monoize_core::error_sanitize::truncate_error_detail(s);
        }
    };
    for s in [
        &mut row.error.message,
        &mut row.error.code,
        &mut row.upstream_response_model,
    ]
    .into_iter()
    .flatten()
    {
        sanitize(s);
    }
    if let Some(Value::Array(items)) = row.tried_providers.as_mut() {
        for item in items.iter_mut().filter_map(Value::as_object_mut) {
            for v in item.values_mut() {
                if let Value::String(text) = v {
                    sanitize(text);
                }
            }
        }
    }
    if let Some(extra) = row
        .usage
        .as_mut()
        .and_then(|v| v.get_mut("raw_usage_extra"))
        && extra.as_object().is_some_and(|m| !m.is_empty())
    {
        snapshot.secrets.scrub(extra, passthrough);
        if extra.to_string().len() > 8192 {
            *extra = serde_json::json!({});
        }
    }
}
