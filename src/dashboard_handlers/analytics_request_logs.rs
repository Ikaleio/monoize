use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::get_current_user;
use crate::error::{AppError, AppResult};
use crate::users::{RequestLogCursor, RequestLogView};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive};
use axum::response::{IntoResponse, Sse};
use chrono::{DateTime, NaiveTime, Utc};
use dashmap::DashMap;
use futures_util::{StreamExt, stream};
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
                chrono::DateTime::parse_from_rfc3339(value).map_err(|_| {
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

pub async fn list_my_request_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<RequestLogsQuery>,
) -> AppResult<impl IntoResponse> {
    validate_request_log_model_filter(&query)?;
    let scope_self = request_logs_scope_self(query.scope.as_deref())?;
    let user = get_current_user(&headers, &state).await?;
    validate_request_log_time_filters(&query)?;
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
    let is_admin = user.role.can_manage_users();
    let limit = query.limit.clamp(1, 200);
    let offset = query.offset.max(0);
    let restrict_to_self = scope_self || !is_admin;
    // Channels are admin-only information; non-admin callers ignore this filter.
    let channel_id = if is_admin {
        query.channel_id.as_deref()
    } else {
        None
    };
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
        username: if restrict_to_self {
            None
        } else {
            query.username.as_deref()
        },
        search: query.search.as_deref(),
        exact: Some(&query.exact),
        time_from: query.time_from.as_deref(),
        time_to: query.time_to.as_deref(),
    };
    let mut logs = state
        .user_store
        .list_request_logs(
            restrict_to_self.then_some(user.id.as_str()),
            filters,
            limit,
            offset,
            query.view,
            cursor,
        )
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    // RL-API14 / SAN-14: only admins may read the stored full error detail.
    // SAN-CFG5 item 5: skipped entirely when masking is disabled.
    // RL-API15: non-admin callers never receive the actual upstream response model.
    if !is_admin {
        let mask_errors = state.monoize_runtime.read().await.mask_sensitive_info;
        for log in &mut logs.data {
            log.hide_upstream_response_model();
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
        .then(|| usage.cache_read_tokens as f64 / usage.input_tokens as f64);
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

/// Start of the calendar day containing `now` at a fixed offset, as a UTC instant (DH-10).
fn local_day_start(now: DateTime<Utc>, tz_offset_minutes: i64) -> DateTime<Utc> {
    let offset = chrono::Duration::minutes(tz_offset_minutes);
    (now + offset)
        .date_naive()
        .and_time(NaiveTime::MIN)
        .and_utc()
        - offset
}

fn default_analytics_buckets() -> i64 {
    8
}

fn default_analytics_range_hours() -> i64 {
    24
}

pub async fn get_dashboard_analytics(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<AnalyticsQuery>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let buckets = query.buckets.clamp(1, 48);
    let range_hours = query.range_hours.clamp(1, 720);
    if query.tz_offset_minutes.abs() > MAX_TZ_OFFSET_MINUTES {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_tz_offset",
            "tz_offset_minutes must be between -840 and 840",
        )
        .with_param("tz_offset_minutes"));
    }

    let now = Utc::now();
    let time_to = now.to_rfc3339();
    let time_from = (now - chrono::Duration::hours(range_hours)).to_rfc3339();
    let today_start = local_day_start(now, query.tz_offset_minutes).to_rfc3339();

    let user_id_filter = Some(user.id.clone());

    let raw = state
        .user_store
        .get_dashboard_analytics(
            user_id_filter.as_deref(),
            &time_from,
            &time_to,
            &today_start,
            buckets,
        )
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let has_any_request = state
        .user_store
        .user_has_request_logs(&user.id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let range_ms = (range_hours as f64) * 3600.0 * 1000.0;
    let time_from_ms = now.timestamp_millis() as f64 - range_ms;
    let bucket_width_ms = range_ms / (buckets as f64);

    let mut bucket_labels: Vec<String> = Vec::with_capacity(buckets as usize);
    for i in 0..buckets {
        let ms = time_from_ms + (i as f64) * bucket_width_ms;
        let secs = (ms / 1000.0) as i64;
        let dt = chrono::DateTime::from_timestamp(secs, 0).unwrap_or(now);
        let label = dt.format("%m-%d %H:00").to_string();
        bucket_labels.push(label);
    }

    let mut cost_by_model_buckets: Vec<BTreeMap<String, i128>> =
        (0..buckets).map(|_| BTreeMap::new()).collect();
    let mut calls_by_model_buckets: Vec<BTreeMap<String, i64>> =
        (0..buckets).map(|_| BTreeMap::new()).collect();
    let mut tokens_by_model_buckets: Vec<BTreeMap<String, i64>> =
        (0..buckets).map(|_| BTreeMap::new()).collect();
    let mut calls_by_provider_buckets: Vec<BTreeMap<String, i64>> =
        (0..buckets).map(|_| BTreeMap::new()).collect();
    // (input_tokens, cache_read_tokens) over the whole window.
    let mut cache_by_model: BTreeMap<String, (i64, i64)> = BTreeMap::new();

    for row in &raw.model_buckets {
        let idx = row.bucket_idx.clamp(0, buckets - 1) as usize;
        if row.input_tokens != 0 || row.cache_read_tokens != 0 {
            let (input, cache_read) = cache_by_model.entry(row.model.clone()).or_insert((0, 0));
            *input = input.checked_add(row.input_tokens).ok_or_else(|| {
                AppError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "analytics token count overflow",
                )
            })?;
            *cache_read = cache_read
                .checked_add(row.cache_read_tokens)
                .ok_or_else(|| {
                    AppError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        "analytics token count overflow",
                    )
                })?;
        }
        let cost = cost_by_model_buckets[idx]
            .entry(row.model.clone())
            .or_insert(0);
        *cost = cost.checked_add(row.cost_nano).ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "analytics cost aggregate overflow",
            )
        })?;
        let calls = calls_by_model_buckets[idx]
            .entry(row.model.clone())
            .or_insert(0);
        *calls = calls.checked_add(row.call_count).ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "analytics call count overflow",
            )
        })?;
        if row.token_count != 0 {
            let tokens = tokens_by_model_buckets[idx]
                .entry(row.model.clone())
                .or_insert(0);
            *tokens = tokens.checked_add(row.token_count).ok_or_else(|| {
                AppError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "analytics token count overflow",
                )
            })?;
        }
    }

    for row in &raw.provider_buckets {
        let idx = row.bucket_idx.clamp(0, buckets - 1) as usize;
        let calls = calls_by_provider_buckets[idx]
            .entry(row.provider_label.clone())
            .or_insert(0);
        *calls = calls.checked_add(row.call_count).ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "analytics call count overflow",
            )
        })?;
    }

    let response_buckets: Vec<Value> = (0..buckets as usize)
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
    std::env::var("MONOIZE_REQUEST_LOG_SSE_MAX_CONNECTIONS_PER_USER")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(5)
}

fn collect_visible_pending_logs(
    pending_request_logs: &DashMap<String, crate::users::InsertRequestLog>,
    is_admin: bool,
    user_id: &str,
) -> Vec<crate::users::InsertRequestLog> {
    let mut pending: Vec<_> = pending_request_logs
        .iter()
        .filter(|entry| is_admin || entry.value().user_id == user_id)
        .map(|entry| entry.value().clone())
        .collect();
    pending.sort_by_key(|log| std::cmp::Reverse(log.created_at));
    pending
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
    let runtime = state.monoize_runtime.clone();
    let pending_request_logs = state.pending_request_logs.clone();

    let initial_pending = collect_visible_pending_logs(&pending_request_logs, is_admin, &user_id);
    let initial_event = if initial_pending.is_empty() {
        Event::default().comment("ready")
    } else {
        // RL-API14 / SAN-14: non-admin SSE rows carry masked detail unless
        // masking is disabled (SAN-CFG5 item 5).
        let mask_batch = !is_admin && runtime.read().await.mask_sensitive_info;
        log_batch_event(initial_pending, is_admin, mask_batch)
    };

    let live_stream = stream::unfold(
        (
            receiver,
            is_admin,
            user_id,
            guard,
            runtime,
            pending_request_logs,
            None::<Event>,
        ),
        |(
            mut receiver,
            is_admin,
            user_id,
            guard,
            runtime,
            pending_request_logs,
            mut queued_event,
        )| async move {
            if let Some(event) = queued_event.take() {
                return Some((
                    Ok::<Event, Infallible>(event),
                    (
                        receiver,
                        is_admin,
                        user_id,
                        guard,
                        runtime,
                        pending_request_logs,
                        queued_event,
                    ),
                ));
            }
            loop {
                match receiver.recv().await {
                    Ok(batch) => {
                        let filtered: Vec<_> = if is_admin {
                            batch
                        } else {
                            batch
                                .into_iter()
                                .filter(|log| log.user_id == user_id)
                                .collect()
                        };
                        if filtered.is_empty() {
                            continue;
                        }
                        // RL-API14 / SAN-14 with the SAN-CFG5 item 5 gate,
                        // re-read per batch so a settings change applies to
                        // subsequent frames of an open connection.
                        let mask_batch = !is_admin && runtime.read().await.mask_sensitive_info;
                        let event = log_batch_event(filtered, is_admin, mask_batch);
                        return Some((
                            Ok::<Event, Infallible>(event),
                            (
                                receiver,
                                is_admin,
                                user_id,
                                guard,
                                runtime,
                                pending_request_logs,
                                queued_event,
                            ),
                        ));
                    }
                    Err(RecvError::Lagged(_)) => {
                        let pending =
                            collect_visible_pending_logs(&pending_request_logs, is_admin, &user_id);
                        if !pending.is_empty() {
                            let mask_batch = !is_admin && runtime.read().await.mask_sensitive_info;
                            queued_event = Some(log_batch_event(pending, is_admin, mask_batch));
                        }
                        let event = Event::default().event("resync").data("{}");
                        return Some((
                            Ok::<Event, Infallible>(event),
                            (
                                receiver,
                                is_admin,
                                user_id,
                                guard,
                                runtime,
                                pending_request_logs,
                                queued_event,
                            ),
                        ));
                    }
                    Err(RecvError::Closed) => return None,
                }
            }
        },
    );
    let capture_stream = stream::unfold(
        (capture_receiver, capture_user_id),
        move |(mut receiver, user_id)| async move {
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
                return Some((Ok::<Event, Infallible>(event), (receiver, user_id)));
            }
        },
    );
    let stream = stream::once(async move { Ok::<Event, Infallible>(initial_event) })
        .chain(stream::select(live_stream, capture_stream))
        .take_until(super::wait_for_shutdown(state.background_shutdown));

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

fn log_batch_event(
    logs: Vec<crate::users::InsertRequestLog>,
    is_admin: bool,
    mask_batch: bool,
) -> Event {
    let rows: Vec<_> = logs
        .into_iter()
        .map(|log| {
            let mut row = log.to_request_log_row();
            if !is_admin {
                row.hide_upstream_response_model();
            }
            if mask_batch {
                row.mask_error_detail_for_non_admin();
            }
            row
        })
        .collect();
    match serde_json::to_string(&rows) {
        Ok(payload) => Event::default().event("log_batch").data(payload),
        Err(_) => Event::default().event("resync").data("{}"),
    }
}
