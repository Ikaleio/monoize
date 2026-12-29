use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::get_current_user;
use crate::users::{RequestLogCursor, RequestLogView};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive};
use axum::response::{IntoResponse, Sse};
use dashmap::DashMap;
use futures_util::{StreamExt, stream};
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

#[derive(Debug, Deserialize)]
pub struct RequestLogsQuery {
    #[serde(default = "default_logs_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
    #[serde(default)]
    pub view: RequestLogView,
    pub cursor: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(flatten)]
    pub exact: crate::users::RequestLogSearch,
    #[serde(default)]
    pub time_from: Option<String>,
    #[serde(default)]
    pub time_to: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

fn default_logs_limit() -> i64 {
    50
}

fn validate_request_log_model_filter(query: &RequestLogsQuery) -> AppResult<()> {
    crate::users::UserStore::validate_request_log_model_filter(query.model.as_deref()).map_err(
        |message| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "request_log_model_filter_too_many_terms",
                message,
            )
            .with_param("model")
        },
    )
}

fn request_logs_scope_self(scope: Option<&str>) -> AppResult<bool> {
    match scope {
        None => Ok(false),
        Some(value) if value.chars().all(char::is_whitespace) => Ok(false),
        Some("self") => Ok(true),
        Some(_) => Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "scope must be self when provided",
        )
        .with_param("scope")),
    }
}

fn validate_request_log_time_filters(query: &RequestLogsQuery) -> AppResult<()> {
    let parse = |name: &'static str, value: Option<&str>| {
        value
            .map(|value| {
                crate::timestamps::parse(value).map_err(|_| {
                    AppError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_time_filter",
                        format!("{name} must be an RFC 3339 timestamp"),
                    )
                    .with_param(name)
                })
            })
            .transpose()
    };
    let time_from = parse("time_from", query.time_from.as_deref())?;
    let time_to = parse("time_to", query.time_to.as_deref())?;
    if time_from.zip(time_to).is_some_and(|(from, to)| from >= to) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_time_filter",
            "time_from must be earlier than time_to",
        )
        .with_param("time_from"));
    }
    Ok(())
}

struct ResolvedRequestLogsQuery<'a> {
    user_id: Option<&'a str>,
    filters: crate::users::RequestLogFilters<'a>,
    limit: i64,
    offset: i64,
    cursor: Option<RequestLogCursor>,
    needs_report_slot: bool,
}

fn resolve_request_logs_query<'a>(
    query: &'a RequestLogsQuery,
    user_id: &'a str,
    is_admin: bool,
    scope_self: bool,
) -> AppResult<ResolvedRequestLogsQuery<'a>> {
    validate_request_log_time_filters(query)?;
    if query
        .search
        .as_deref()
        .is_some_and(|text| text.len() > 2048 || text.split_whitespace().count() > 8)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_log_search",
            "Use up to eight search terms.",
        )
        .with_param("search"));
    }
    query.exact.validate().map_err(|field| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_log_search",
            "Invalid log search condition.",
        )
        .with_param(field)
    })?;
    let limit = query.limit.clamp(1, 200);
    let offset = query.offset.max(0);
    let restrict_to_self = scope_self || !is_admin;
    // Channels are admin-only information; non-admin callers ignore this filter.
    let channel_id = is_admin.then_some(query.channel_id.as_deref()).flatten();
    if (query.cursor.is_some() && query.view != RequestLogView::Page)
        || (query.view != RequestLogView::Full && offset != 0)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_log_pagination",
            "Use a cursor with the page view and an offset with the full view.",
        ));
    }
    let cursor = query
        .cursor
        .as_deref()
        .map(serde_json::from_str::<RequestLogCursor>)
        .transpose()
        .map_err(|_| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_log_cursor",
                "Invalid request log cursor.",
            )
            .with_param("cursor")
        })?;
    let filters = crate::users::RequestLogFilters {
        model: query.model.as_deref(),
        status: query.status.as_deref(),
        api_key_id: query.api_key_id.as_deref(),
        channel_id,
        username: (!restrict_to_self)
            .then_some(query.username.as_deref())
            .flatten(),
        search: query.search.as_deref(),
        exact: Some(&query.exact),
        time_from: query.time_from.as_deref(),
        time_to: query.time_to.as_deref(),
    };
    let non_empty = |value: Option<&str>| value.is_some_and(|v| !v.trim().is_empty());
    let needs_report_slot = query.view != RequestLogView::Page
        || non_empty(filters.search)
        || non_empty(filters.model)
        || filters.exact.is_some_and(|exact| exact.usage.is_some())
        || non_empty(filters.channel_id)
        || non_empty(filters.api_key_id)
        || non_empty(filters.status)
        || non_empty(filters.username);
    Ok(ResolvedRequestLogsQuery {
        user_id: restrict_to_self.then_some(user_id),
        filters,
        limit,
        offset,
        cursor,
        needs_report_slot,
    })
}

pub async fn list_my_request_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<RequestLogsQuery>,
) -> AppResult<impl IntoResponse> {
    validate_request_log_model_filter(&query)?;
    let scope_self = request_logs_scope_self(query.scope.as_deref())?;
    let user = get_current_user(&headers, &state).await?;
    let is_admin = user.role.can_manage_users();
    let resolved = resolve_request_logs_query(&query, &user.id, is_admin, scope_self)?;
    let internal =
        |e: String| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e);
    let db = state.full_db();
    let load = async {
        let _report = if resolved.needs_report_slot {
            Some(super::report_slot().await?)
        } else {
            None
        };
        db.user_store
            .list_request_logs(
                resolved.user_id,
                resolved.filters,
                resolved.limit,
                resolved.offset,
                query.view,
                resolved.cursor,
            )
            .await
            .map_err(internal)
    };
    let mut logs = if query.view == RequestLogView::Summary {
        db.user_store
            .summary_flight(resolved.user_id, resolved.filters)
            .map_err(internal)?
            .ok_or_else(super::report_busy)?
            .run(resolved.limit, load)
            .await?
    } else {
        load.await?
    };

    // RL-API14 / SAN-14: only admins may read the stored full error detail.
    // SAN-CFG5 item 5: skipped entirely when masking is disabled.
    // RL-API15: non-admin callers never receive upstream response models or dispatches.
    if !is_admin {
        let mask_errors = state
            .gateway
            .monoize_runtime
            .read()
            .await
            .mask_sensitive_info;
        for log in &mut logs.data {
            log.hide_admin_details();
            if mask_errors {
                log.mask_error_detail_for_non_admin();
            }
        }
    }

    Ok(Json(logs))
}

/// `GET /api/dashboard/me/live-usage` (`user-live-usage.spec.md` LU-1..LU-7).
///
/// Always scoped to the authenticated user's own request-log rows; an admin
/// caller receives the same own-rows-only aggregate (LU-3). No query
/// parameters are accepted.
pub async fn get_my_live_usage(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let usage = state
        .full_db()
        .user_store
        .get_user_live_usage(&user.id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let tpm = usage
        .input_tokens
        .checked_add(usage.output_tokens)
        .ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "live usage token aggregate overflow",
            )
        })?;
    // LU-6: ratio (not percentage), null when the window has no input tokens.
    let cache_hit_rate = (usage.input_tokens > 0)
        .then_some(usage.cache_read_tokens as f64 / usage.input_tokens as f64);
    Ok(Json(json!({
        "window_seconds": crate::users::LIVE_USAGE_WINDOW_SECONDS,
        "rpm": usage.rpm,
        "tpm": tpm,
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "cache_read_tokens": usage.cache_read_tokens,
        "cache_hit_rate": cache_hit_rate,
    })))
}

#[derive(Debug, Deserialize)]
pub struct AnalyticsQuery {
    #[serde(default = "default_analytics_buckets")]
    pub buckets: i64,
    #[serde(default = "default_analytics_range_hours")]
    pub range_hours: i64,
    #[serde(default)]
    pub tz_offset_minutes: i64,
}

const MAX_TZ_OFFSET_MINUTES: i64 = 840;

fn default_analytics_buckets() -> i64 {
    8
}

fn default_analytics_range_hours() -> i64 {
    24
}

fn checked_add_i64(acc: &mut i64, delta: i64, msg: &'static str) -> AppResult<()> {
    *acc = acc
        .checked_add(delta)
        .ok_or_else(|| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", msg))?;
    Ok(())
}

fn checked_add_i128(acc: &mut i128, delta: i128, msg: &'static str) -> AppResult<()> {
    *acc = acc
        .checked_add(delta)
        .ok_or_else(|| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", msg))?;
    Ok(())
}

type AnalyticsBucketTotals = (Vec<Value>, BTreeMap<String, (i64, i64)>);

fn aggregate_analytics_buckets(
    raw: &crate::users::DashboardAnalyticsRaw,
    now: Timestamp,
    range_hours: i64,
    buckets: i64,
) -> AppResult<AnalyticsBucketTotals> {
    let range_ms = (range_hours as f64) * 3600.0 * 1000.0;
    let time_from_ms = now.as_millisecond() as f64 - range_ms;
    let bucket_width_ms = range_ms / (buckets as f64);

    let bucket_labels: Vec<String> = (0..buckets)
        .map(|i| {
            let secs = ((time_from_ms + (i as f64) * bucket_width_ms) / 1000.0) as i64;
            jiff::Timestamp::from_second(secs)
                .unwrap_or(now)
                .strftime("%m-%d %H:00")
                .to_string()
        })
        .collect();

    let count = buckets as usize;
    let mut cost_by_model_buckets: Vec<BTreeMap<String, i128>> = vec![BTreeMap::new(); count];
    let mut calls_by_model_buckets: Vec<BTreeMap<String, i64>> = vec![BTreeMap::new(); count];
    let mut tokens_by_model_buckets: Vec<BTreeMap<String, i64>> = vec![BTreeMap::new(); count];
    let mut calls_by_provider_buckets: Vec<BTreeMap<String, i64>> = vec![BTreeMap::new(); count];
    // (input_tokens, cache_read_tokens) over the whole window.
    let mut cache_by_model: BTreeMap<String, (i64, i64)> = BTreeMap::new();

    for row in &raw.model_buckets {
        let idx = row.bucket_idx.clamp(0, buckets - 1) as usize;
        if row.input_tokens != 0 || row.cache_read_tokens != 0 {
            let (input, cache_read) = cache_by_model.entry(row.model.clone()).or_insert((0, 0));
            checked_add_i64(input, row.input_tokens, "analytics token count overflow")?;
            checked_add_i64(
                cache_read,
                row.cache_read_tokens,
                "analytics token count overflow",
            )?;
        }
        let cost = cost_by_model_buckets[idx]
            .entry(row.model.clone())
            .or_insert(0);
        checked_add_i128(cost, row.cost_nano, "analytics cost aggregate overflow")?;
        let calls = calls_by_model_buckets[idx]
            .entry(row.model.clone())
            .or_insert(0);
        checked_add_i64(calls, row.call_count, "analytics call count overflow")?;
        if row.token_count != 0 {
            let tokens = tokens_by_model_buckets[idx]
                .entry(row.model.clone())
                .or_insert(0);
            checked_add_i64(tokens, row.token_count, "analytics token count overflow")?;
        }
    }

    for row in &raw.provider_buckets {
        let idx = row.bucket_idx.clamp(0, buckets - 1) as usize;
        let calls = calls_by_provider_buckets[idx]
            .entry(row.provider_label.clone())
            .or_insert(0);
        checked_add_i64(calls, row.call_count, "analytics call count overflow")?;
    }

    let response_buckets: Vec<Value> = (0..count)
        .map(|i| {
            json!({
                "label": bucket_labels[i],
                "cost_by_model": cost_by_model_buckets[i]
                    .iter()
                    .map(|(model, cost)| (model.clone(), Value::String(cost.to_string())))
                    .collect::<serde_json::Map<String, Value>>(),
                "calls_by_model": calls_by_model_buckets[i],
                "tokens_by_model": tokens_by_model_buckets[i],
                "calls_by_provider": calls_by_provider_buckets[i],
            })
        })
        .collect();

    Ok((response_buckets, cache_by_model))
}

pub async fn get_dashboard_analytics(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<AnalyticsQuery>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let buckets = query.buckets.clamp(1, 48);
    let range_hours = query.range_hours.clamp(1, 720);
    if !(-MAX_TZ_OFFSET_MINUTES..=MAX_TZ_OFFSET_MINUTES).contains(&query.tz_offset_minutes) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_tz_offset",
            "tz_offset_minutes must be between -840 and 840",
        )
        .with_param("tz_offset_minutes"));
    }

    let _report = super::report_slot().await?;
    let now = Timestamp::now();
    let time_to = crate::timestamps::rfc3339(now);
    let time_from = crate::timestamps::rfc3339(now - jiff::SignedDuration::from_hours(range_hours));
    let today_start =
        crate::timestamps::rfc3339(crate::timestamps::day_start(now, query.tz_offset_minutes));

    let db = state.full_db();
    let raw = db
        .user_store
        .get_dashboard_analytics(Some(&user.id), &time_from, &time_to, &today_start, buckets)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let has_any_request = raw.total_calls > 0
        || raw.today_calls > 0
        || db
            .user_store
            .user_has_request_logs(&user.id)
            .await
            .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let (response_buckets, cache_by_model) =
        aggregate_analytics_buckets(&raw, now, range_hours, buckets)?;

    Ok(Json(json!({
        "buckets": response_buckets,
        "time_from": time_from,
        "time_to": time_to,
        "total_cost_nano_usd": raw.total_cost_nano_usd.to_string(),
        "total_calls": raw.total_calls,
        "today_cost_nano_usd": raw.today_cost_nano_usd.to_string(),
        "today_calls": raw.today_calls,
        "has_any_request": has_any_request,
        "cache_by_model": cache_by_model
            .iter()
            .map(|(model, (input_tokens, cache_read_tokens))| {
                (
                    model.clone(),
                    json!({
                        "input_tokens": input_tokens,
                        "cache_read_tokens": cache_read_tokens,
                    }),
                )
            })
            .collect::<serde_json::Map<String, Value>>(),
    })))
}

/// Guard that decrements the per-user SSE connection counter on drop,
/// ensuring no counter leaks even if the stream is abruptly cancelled.
struct SseConnectionGuard {
    user_id: String,
    connections: Arc<DashMap<String, Arc<AtomicUsize>>>,
    counter: Arc<AtomicUsize>,
}

impl Drop for SseConnectionGuard {
    fn drop(&mut self) {
        if self.counter.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.connections.remove_if(&self.user_id, |_, current| {
                Arc::ptr_eq(current, &self.counter) && current.load(Ordering::Acquire) == 0
            });
        }
    }
}

impl SseConnectionGuard {
    /// Enforces the per-user SSE connection limit.
    fn admit(state: &AppState, user_id: &str) -> AppResult<Self> {
        let entry = state
            .sse_connections
            .entry(user_id.to_string())
            .or_insert_with(|| Arc::new(AtomicUsize::new(0)));
        let counter = entry.value().clone();
        let current = counter.fetch_add(1, Ordering::AcqRel);
        drop(entry);
        if current >= max_sse_connections_per_user() {
            if counter.fetch_sub(1, Ordering::AcqRel) == 1 {
                state.sse_connections.remove_if(user_id, |_, current| {
                    Arc::ptr_eq(current, &counter) && current.load(Ordering::Acquire) == 0
                });
            }
            return Err(AppError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_sse_connections",
                "Too many concurrent SSE connections",
            ));
        }
        Ok(Self {
            user_id: user_id.to_string(),
            connections: state.sse_connections.clone(),
            counter,
        })
    }
}

fn max_sse_connections_per_user() -> usize {
    monoize_core::runtime_settings::current().request_log_sse_max_connections_per_user
}

fn pending_ids(
    pending_request_logs: &DashMap<String, crate::users::InsertRequestLog>,
    is_admin: bool,
    user_id: &str,
) -> std::vec::IntoIter<(Timestamp, String)> {
    let mut pending: Vec<_> = pending_request_logs
        .iter()
        .filter(|entry| is_admin || entry.value().user_id == user_id)
        .map(|entry| (entry.value().created_at, entry.key().clone()))
        .collect();
    pending.sort_unstable_by_key(|(at, _)| std::cmp::Reverse(*at));
    pending.into_iter()
}

struct LiveLogStreamState {
    receiver: tokio::sync::broadcast::Receiver<Vec<crate::users::InsertRequestLog>>,
    is_admin: bool,
    user_id: String,
    _guard: SseConnectionGuard,
    runtime: Arc<tokio::sync::RwLock<Arc<monoize_core::monoize_routing::MonoizeRuntimeConfig>>>,
    pending_request_logs: Arc<DashMap<String, crate::users::InsertRequestLog>>,
    pending: std::vec::IntoIter<(Timestamp, String)>,
    ready_sent: bool,
}

async fn next_live_log_event(
    mut st: LiveLogStreamState,
) -> Option<(Result<Event, Infallible>, LiveLogStreamState)> {
    let event = loop {
        let mut batch = if st.pending.len() != 0 {
            // Never retain copies of every pending payload for a stalled
            // subscriber. The same request ID may have been reused.
            st.pending
                .by_ref()
                .take(64)
                .filter_map(|(at, id)| {
                    let log = st.pending_request_logs.get(&id)?;
                    (log.created_at == at && (st.is_admin || log.user_id == st.user_id))
                        .then(|| log.value().clone())
                })
                .collect()
        } else if !st.ready_sent {
            // `: ready` closes the initial pending snapshot, which may span
            // many frames; the client replaces its pending rows only then.
            // As the first frame it still means "nothing pending". A backlog
            // replayed after lag follows `resync` instead and gets no marker.
            st.ready_sent = true;
            break Event::default().comment("ready");
        } else {
            match st.receiver.recv().await {
                Ok(batch) => batch,
                Err(RecvError::Lagged(_)) => {
                    st.receiver = st.receiver.resubscribe();
                    st.pending = pending_ids(&st.pending_request_logs, st.is_admin, &st.user_id);
                    break Event::default().event("resync").data("{}");
                }
                Err(RecvError::Closed) => return None,
            }
        };
        if !st.is_admin {
            batch.retain(|log| log.user_id == st.user_id);
        }
        if batch.is_empty() {
            continue;
        }
        let mask = !st.is_admin && st.runtime.read().await.mask_sensitive_info;
        break Event::default()
            .event("log_batch")
            .json_data(LogBatch {
                logs: &batch,
                is_admin: st.is_admin,
                mask,
            })
            .unwrap_or_else(|_| Event::default().event("resync").data("{}"));
    };
    Some((Ok(event), st))
}

async fn next_capture_event(
    (mut receiver, user_id, is_admin): (
        tokio::sync::broadcast::Receiver<crate::request_capture::CaptureReady>,
        String,
        bool,
    ),
) -> Option<(
    Result<Event, Infallible>,
    (
        tokio::sync::broadcast::Receiver<crate::request_capture::CaptureReady>,
        String,
        bool,
    ),
)> {
    loop {
        let event = match receiver.recv().await {
            Ok(ready) if is_admin || ready.user_id == user_id => {
                match serde_json::to_string(&ready) {
                    Ok(payload) => Event::default().event("capture_ready").data(payload),
                    Err(_) => Event::default().event("resync").data("{}"),
                }
            }
            Ok(_) => continue,
            Err(RecvError::Lagged(_)) => Event::default().event("resync").data("{}"),
            Err(RecvError::Closed) => return None,
        };
        return Some((Ok(event), (receiver, user_id, is_admin)));
    }
}

pub async fn stream_request_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let is_admin = user.role.can_manage_users();
    let user_id = user.id;

    let guard = SseConnectionGuard::admit(&state, &user_id)?;
    let receiver = state.log_broadcast.subscribe();
    let capture_receiver = state.request_capture.subscribe_ready();
    let capture_user_id = user_id.clone();
    let pending_request_logs = state.pending_request_logs.clone();
    let pending = pending_ids(&pending_request_logs, is_admin, &user_id);

    let live_stream = stream::unfold(
        LiveLogStreamState {
            receiver,
            is_admin,
            user_id,
            _guard: guard,
            runtime: state.gateway.monoize_runtime.clone(),
            pending_request_logs,
            pending,
            ready_sent: false,
        },
        next_live_log_event,
    );
    let capture_stream = stream::unfold(
        (capture_receiver, capture_user_id, is_admin),
        next_capture_event,
    );
    let stream = stream::select(live_stream, capture_stream).take_until(
        monoize_core::gateway::tasks::wait_for_shutdown(state.gateway.background_shutdown),
    );

    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store, no-transform"),
    );
    response.headers_mut().insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    Ok(response)
}

struct LogBatch<'a> {
    logs: &'a [crate::users::InsertRequestLog],
    is_admin: bool,
    mask: bool,
}

impl serde::Serialize for LogBatch<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.logs.iter().map(|log| {
            let mut row = log.to_request_log_row();
            if !self.is_admin {
                row.hide_admin_details();
            }
            if self.mask {
                row.mask_error_detail_for_non_admin();
            }
            row
        }))
    }
}
