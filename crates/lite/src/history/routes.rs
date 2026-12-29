use super::*;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{
        IntoResponse, Sse,
        sse::{Event, KeepAlive},
    },
    routing::get,
};
use futures_util::{StreamExt, stream};
use monoize_core::error::{AppError, AppResult};
use std::{convert::Infallible, time::Duration};

pub(crate) fn routes() -> Router<Control> {
    Router::new()
        .route("/request-logs", get(list))
        .route("/request-logs/stream", get(live))
}

fn usage_matches(tokens: &RequestLogTokens, field: &str, value: i64) -> bool {
    let counts = [
        ("input", tokens.input),
        ("output", tokens.output),
        ("read", tokens.cache_read),
        ("write", tokens.cache_creation),
        ("reason", tokens.reasoning),
        (
            "tokens",
            tokens
                .input
                .zip(tokens.output)
                .and_then(|(a, b)| a.checked_add(b)),
        ),
        (
            "uncached",
            tokens.input.map(|n| {
                n.saturating_sub(tokens.cache_read.unwrap_or_default())
                    .saturating_sub(tokens.cache_creation.unwrap_or_default())
                    .max(0)
            }),
        ),
    ];
    counts
        .iter()
        .any(|(k, v)| (field == "any" || *k == field) && *v == Some(value))
}

fn matches(query: &RequestLogsQuery) -> impl Fn(&RequestLogRow) -> bool + '_ {
    let models: Vec<_> = query
        .model
        .iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let terms: Vec<_> = query
        .search
        .iter()
        .flat_map(|s| s.split_whitespace())
        .collect();
    let exact = &query.exact;
    let session = exact
        .session_id
        .as_deref()
        .and_then(monoize_core::client_sessions::normalize);
    let trace = exact
        .trace_id
        .as_deref()
        .and_then(monoize_core::client_sessions::normalize);
    let usage: Vec<_> = exact
        .usage
        .iter()
        .flat_map(|s| usage_terms(s))
        .flatten()
        .collect();
    let from = query
        .time_from
        .as_deref()
        .map(|s| timestamps::parse(s).unwrap().as_millisecond());
    let to = query
        .time_to
        .as_deref()
        .map(|s| timestamps::parse(s).unwrap().as_millisecond());
    let contains = |value: &str, term: &str| {
        value
            .as_bytes()
            .windows(term.len())
            .any(|s| s.eq_ignore_ascii_case(term.as_bytes()))
    };
    move |row| {
        if from.is_some() || to.is_some() {
            let ms = timestamps::parse(&row.created_at).unwrap().as_millisecond();
            if from.is_some_and(|n| ms < n) || to.is_some_and(|n| ms >= n) {
                return false;
            }
        }
        query
            .status
            .as_deref()
            .map(str::trim)
            .is_none_or(|s| s.is_empty() || s == row.status)
            && query.api_key_id.as_deref().map(str::trim).is_none_or(|id| {
                id.is_empty() || row.api_key.as_ref().and_then(|k| k.id.as_deref()) == Some(id)
            })
            && query
                .channel_id
                .as_deref()
                .map(str::trim)
                .is_none_or(|s| s.is_empty() || Some(s) == row.channel.id.as_deref())
            && (models.is_empty() || models.iter().any(|m| contains(&row.model, m)))
            && terms.iter().all(|term| {
                [
                    Some(row.model.as_str()),
                    row.upstream_model.as_deref(),
                    row.request_id.as_deref(),
                    row.request_ip.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|s| contains(s, term))
            })
            && exact.request_id.as_deref().is_none_or(|id| {
                row.request_id.as_deref().is_some_and(|request| {
                    id == request || id.strip_prefix("req_") == Some(request)
                })
            })
            && session.as_ref().is_none_or(|s| row.session_ids.contains(s))
            && trace.as_ref().is_none_or(|s| {
                row.request_id.as_ref() == Some(s)
                    || row.request_id == exact.trace_id
                    || row.session_ids.contains(s)
            })
            && usage
                .iter()
                .all(|(field, n)| usage_matches(&row.tokens, field, *n))
    }
}

async fn list(
    State(c): State<Control>,
    Query(q): Query<RequestLogsQuery>,
) -> AppResult<axum::response::Response> {
    validate_request_log_model_filter(q.model.as_deref()).map_err(|e| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "request_log_model_filter_too_many_terms",
            e,
        )
        .with_param("model")
    })?;
    let (limit, offset, cursor) = pagination(&q)?;
    let mut rows = {
        let rows = c.history.rows.lock().unwrap();
        rows.recent
            .iter()
            .chain(rows.pending.values())
            .cloned()
            .collect::<Vec<_>>()
    };
    let accept = matches(&q);
    rows.retain(|row| {
        accept(row)
            && cursor
                .as_ref()
                .is_none_or(|k| (&row.created_at, &row.id) < (&k.created_at, &k.id))
    });
    let totals = (q.view != RequestLogView::Page).then_some(RequestLogTotals {
        total: rows.len() as i64,
        total_charge_nano_usd: None,
    });
    if q.view == RequestLogView::Summary {
        return Ok(Json(totals).into_response());
    }
    rows.sort_unstable_by(|a, b| (&b.created_at, &b.id).cmp(&(&a.created_at, &a.id)));
    let data: Vec<_> = rows
        .iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(Arc::as_ref)
        .collect();
    let next_cursor = if q.view == RequestLogView::Page && rows.len() > data.len() {
        let row = data.last().unwrap();
        let cursor = RequestLogCursor {
            ms: Some(timestamps::parse(&row.created_at).unwrap().as_millisecond()),
            created_at: row.created_at.clone(),
            id: row.id.clone(),
        };
        Some(serde_json::to_string(&cursor).unwrap())
    } else {
        None
    };
    Ok(Json(RequestLogList {
        data,
        totals,
        limit,
        offset,
        next_cursor,
    })
    .into_response())
}

fn batch(rows: &[Arc<RequestLogRow>]) -> Event {
    let data: Vec<_> = rows.iter().map(Arc::as_ref).collect();
    Event::default().event("log_batch").json_data(data).unwrap()
}

async fn live(State(c): State<Control>) -> impl IntoResponse {
    // Take the snapshot and the broadcast cursor under one lock, then release
    // before serializing or waiting for a possibly slow reader.
    let (initial, events) = {
        let rows = c.history.rows.lock().unwrap();
        (
            rows.pending.values().cloned().collect::<Vec<_>>(),
            c.history.events.subscribe(),
        )
    };
    let ready = stream::iter(
        initial
            .chunks(32)
            .map(batch)
            .chain([Event::default().comment("ready")])
            .collect::<Vec<_>>(),
    );
    let events = stream::unfold(events, |mut events| async move {
        let event = match events.recv().await {
            Ok(row) => batch(&[row]),
            Err(broadcast::error::RecvError::Lagged(_)) => {
                Event::default().event("resync").data("{}")
            }
            Err(broadcast::error::RecvError::Closed) => return None,
        };
        Some((event, events))
    });
    Sse::new(ready.chain(events).map(Ok::<_, Infallible>))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(12)))
}
