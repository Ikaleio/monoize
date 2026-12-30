use super::extract::Query;
use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::require_admin;
use crate::dashboard_handlers::settings::redact_dsn;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub struct AdminOverviewQuery {
    pub spend_window: Option<String>,
}

fn parse_spend_window(raw: Option<&str>) -> AppResult<(&'static str, i64)> {
    match raw {
        None => Ok(("24h", 24)),
        Some("24h") => Ok(("24h", 24)),
        Some("7d") => Ok(("7d", 168)),
        Some("30d") => Ok(("30d", 720)),
        _ => Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_spend_window",
            "spend_window must be one of 24h, 7d, 30d",
        )
        .with_param("spend_window")),
    }
}

/// security-access-control.spec.md SAC-1..SAC-5: metrics expose runtime topology
/// and therefore use the same authorization boundary as the admin dashboard.
pub async fn get_metrics(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl axum::response::IntoResponse> {
    require_admin(&headers, &state).await?;
    Ok(state.gateway.metrics.render())
}

/// admin-dashboard.spec.md AD-1..AD-5: one admin-only aggregate snapshot of
/// node/system status, replica state, user usage ranking, and channel health.
pub async fn get_admin_overview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminOverviewQuery>,
) -> AppResult<Json<Value>> {
    require_admin(&headers, &state).await?;
    let (spend_window, window_hours) = parse_spend_window(query.spend_window.as_deref())?;

    let now = jiff::Timestamp::now();
    let started_at = state.started_at;
    let uptime_seconds = now.duration_since(started_at).as_secs().max(0) as u64;

    let db = state.full_db();
    let database_backend = if db.db_pool.is_sqlite() {
        "sqlite"
    } else if db.db_pool.is_postgres() {
        "postgres"
    } else {
        "unknown"
    };
    let dsn_redacted = redact_dsn(&state.runtime.database_dsn);
    let role = state.node.role.as_str();

    let (spool_pending_count, spool_pending_bytes) = match (role, state.metering.as_ref()) {
        ("replica", Some(metering)) => metering.delta_spool().pending_stats(),
        _ => (0usize, 0u64),
    };

    let sse_connections: usize = state
        .sse_connections
        .iter()
        .map(|entry| entry.value().load(std::sync::atomic::Ordering::Relaxed))
        .sum::<usize>();

    let spend = if let Some(cached) = db
        .db_pool
        .usage
        .admin_spend
        .get(&spend_window, std::time::Duration::from_secs(5))
    {
        cached
    } else {
        let _report = super::report_slot().await?;
        let user_store = db.user_store.clone();
        db.db_pool
            .usage
            .admin_spend
            .get_or_try_init(
                spend_window,
                std::time::Duration::from_secs(5),
                async move { user_store.get_admin_spend_snapshot(window_hours, 20).await },
            )
            .await
            .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
    };

    let users_ranking: Vec<Value> = spend
        .users_ranking
        .iter()
        .map(|row| {
            json!({
                "user_id": row.user_id,
                "username": row.username,
                "call_count": row.call_count,
                "cost_nano_usd": row.cost_nano_usd.to_string(),
            })
        })
        .collect();

    let channel_health = overview_channel_health(&state, &spend.channels).await?;
    let replicas = overview_replicas(&state, now);

    Ok(Json(json!({
        "node": {
            "role": role,
            "version": env!("CARGO_PKG_VERSION"),
            "started_at": crate::timestamps::rfc3339(started_at),
            "uptime_seconds": uptime_seconds,
            "listen": state.runtime.listen,
            "metrics_path": state.runtime.metrics_path,
            "database_backend": database_backend,
            "database_dsn_redacted": dsn_redacted,
            "upstream_proxy_url": state.gateway.http_clients.global_proxy_url().as_deref().and_then(|url| reqwest::Url::parse(url).ok()).map(|url| url.origin().ascii_serialization()),
        },
        "replica": {
            "ingest_enabled": state.metering_token_digest.is_some(),
            "spool_pending_count": spool_pending_count,
            "spool_pending_bytes": spool_pending_bytes,
            "replicas": replicas,
        },
        "system": {
            "pending_request_logs": state.pending_request_logs.len(),
            "sse_connections": sse_connections,
            "channel_health_entries": state.gateway.channel_health.lock().unwrap().len(),
            "channel_affinity_entries": state.gateway.channel_affinity.lock().unwrap().len(),
            "routing_config_revision": state.gateway.routing_config_revision
                .load(std::sync::atomic::Ordering::Relaxed)
                .to_string(),
        },
        "spend": {
            "window": spend_window,
            "window_hours": window_hours,
            "time_from": spend.time_from_rfc,
            "time_to": spend.time_to_rfc,
            "calls": spend.window_calls,
            "cost_nano_usd": spend.window_cost_nano_usd.to_string(),
        },
        "users_ranking": users_ranking,
        "channel_health": channel_health,
    })))
}

async fn overview_channel_health(
    state: &AppState,
    channel_window: &HashMap<String, crate::users::ChannelWindowUsage>,
) -> AppResult<Vec<Value>> {
    let providers = state
        .monoize_store
        .list_providers()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let health = state.gateway.channel_health.lock().unwrap();
    // Health state stores unix seconds; AD-2 serializes these timestamps as unix milliseconds.
    let now_secs = monoize_core::handlers::routing::now_ts();
    let mut channel_health: Vec<Value> = Vec::new();
    for provider in providers {
        for channel in provider.channels {
            let summary = super::providers::runtime::summarize_channel_health(
                &channel,
                provider.circuit_breaker_enabled,
                provider.per_model_circuit_break,
                &health,
                now_secs,
            );
            let window = channel_window.get(&channel.id);
            channel_health.push(json!({
                "provider_id": provider.id,
                "provider_name": provider.name,
                "channel_id": channel.id,
                "channel_name": channel.name,
                "enabled": channel.enabled,
                "weight": channel.weight,
                "session_affinity_auto": channel.session_affinity_auto.unwrap_or(false),
                "healthy": !summary.unhealthy,
                "last_success_at": summary.last_success_at.map(|secs| secs.saturating_mul(1000)),
                "next_recovery_at": summary.next_recovery_at.map(|secs| secs.saturating_mul(1000)),
                "probe_success_count": summary.probe_success_count,
                "last_probe_at": summary.last_probe_at.map(|secs| secs.saturating_mul(1000)),
                "unhealthy_models": summary.unhealthy_models,
                "window_calls": window.map(|row| row.window_calls).unwrap_or(0),
                "window_cost_nano_usd": window
                    .map(|row| row.window_cost_nano_usd.to_string())
                    .unwrap_or_else(|| "0".to_string()),
            }));
        }
    }
    Ok(channel_health)
}

fn overview_replicas(state: &AppState, now: jiff::Timestamp) -> Vec<Value> {
    let stale_after_ms = (state.node.metering_ship_interval.as_millis() as i64)
        .saturating_mul(crate::replica::metering::HEARTBEAT_STALE_INTERVALS as i64);
    let now_unix_ms = now.as_millisecond();
    crate::replica::metering::evict_expired_heartbeats(
        &state.replica_heartbeats,
        now_unix_ms,
        state.node.metering_ship_interval,
    );
    let mut replicas: Vec<Value> = state
        .replica_heartbeats
        .iter()
        .map(|entry| {
            let record = entry.value();
            let stale = now_unix_ms.saturating_sub(record.last_seen_unix_ms) > stale_after_ms;
            json!({
                "id": record.heartbeat.id,
                "hostname": record.heartbeat.hostname,
                "listen": record.heartbeat.listen,
                "version": record.heartbeat.version,
                "started_at": record.heartbeat.started_at,
                "last_seen_at": crate::timestamps::rfc3339(jiff::Timestamp::from_millisecond(record.last_seen_unix_ms).unwrap_or(now)),
                "uptime_seconds": record.heartbeat.uptime_seconds,
                "spool_pending_count": record.heartbeat.spool_pending_count,
                "spool_pending_bytes": record.heartbeat.spool_pending_bytes,
                "stale": stale,
            })
        })
        .collect();
    replicas.sort_by(|left, right| {
        let left_host = left.get("hostname").and_then(Value::as_str).unwrap_or("");
        let right_host = right.get("hostname").and_then(Value::as_str).unwrap_or("");
        left_host.cmp(right_host)
    });

    replicas
}
