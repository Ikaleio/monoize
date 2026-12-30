use super::last_used::{POSTGRES_LAST_USED, last_used_postgres};
use super::request_logs::RequestLogAdmissionError;
use crate::db::DbPool;
use crate::users::InsertRequestLog;
use jiff::Timestamp;
use std::time::Duration;

const REQUEST_LOG_INSERT_COLUMNS: usize = 43;
// SQLite must stay below 999 binds. PostgreSQL UNNEST uses a fixed
// parameter count regardless of row count, so backlog drains can commit up to
// POSTGRES_LOG_BATCH rows per WAL sync while normal traffic flushes at 64.
pub(crate) const REQUEST_LOG_INSERT_CHUNK_ENTRIES: usize = 20;
pub(super) const REQUEST_LOG_GROUP: usize = 64;
pub(super) const POSTGRES_LOG_BATCH: usize = 512;
pub(super) const POSTGRES_LOG_INTERVAL: Duration = Duration::from_millis(15);
pub(crate) const REQUEST_LOG_MIN_ENTRY_BYTES: u64 = 4_096;

pub(crate) fn log_insert_limit(db: &DbPool) -> usize {
    if db.is_postgres() {
        REQUEST_LOG_GROUP
    } else {
        REQUEST_LOG_INSERT_CHUNK_ENTRIES
    }
}

pub(super) const REQUEST_LOG_BATCH_BYTES: u64 = 2 * 1024 * 1024;
pub(super) const REQUEST_LOG_RETRY_INITIAL_DELAY: Duration = Duration::from_millis(10);
pub(super) const REQUEST_LOG_RETRY_MAX_DELAY: Duration = Duration::from_secs(1);
pub(super) const REQUEST_LOG_UNARMED_MARKER: &[u8] = b"monoize-request-log-reservation\n";

const REQUEST_LOG_INSERT_PREFIX: &str = r#"INSERT INTO request_logs
       (id, request_id, user_id, api_key_id, model, provider_id, upstream_model, upstream_response_model, channel_id, is_stream,
        input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, tool_prompt_tokens, reasoning_tokens,
        accepted_prediction_tokens, rejected_prediction_tokens,
        provider_multiplier, charge_nano_usd, status, usage_breakdown_json,
        billing_breakdown_json, error_code, error_message, error_http_status,
        duration_ms, ttfb_ms, ttft_ms,
        request_ip, reasoning_effort, tried_providers_json, request_kind,
        effective_provider_type, affinity_hit, affinity_key_hash, affinity_target,
        session_affinity_value, session_ids_json, upstream_dispatch_json, arrived_at_once,
        created_at, created_at_unix_ms) "#;

/// Delivery target for replica request-log shipment (PRP12 / M4–M5).
#[async_trait::async_trait]
pub(crate) trait MeteringSink: Send + Sync {
    /// Deliver one batch durably on the receiving side. Returning `Err` MUST mean
    /// nothing was persisted so the caller can retry the identical entries later.
    async fn deliver(&self, entries: &[SpoolRequestLog]) -> Result<(), String>;
}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct SpoolRequestLog {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_at_unix_us: Option<i64>,
    pub request_id: Option<String>,
    pub user_id: String,
    pub api_key_id: Option<String>,
    pub model: String,
    pub provider_id: Option<String>,
    pub upstream_model: Option<String>,
    #[serde(default)]
    pub upstream_response_model: Option<String>,
    pub channel_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "crate::users::RequestLogNameSnapshots::is_empty"
    )]
    pub names: crate::users::RequestLogNameSnapshots,
    pub is_stream: bool,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_creation_tokens: Option<u64>,
    pub tool_prompt_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub accepted_prediction_tokens: Option<u64>,
    pub rejected_prediction_tokens: Option<u64>,
    pub provider_multiplier: Option<String>,
    pub charge_nano_usd: Option<String>,
    pub status: String,
    pub usage_breakdown_json: Option<serde_json::Value>,
    pub billing_breakdown_json: Option<serde_json::Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub error_http_status: Option<u16>,
    pub duration_ms: Option<u64>,
    pub ttfb_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
    pub request_ip: Option<String>,
    pub reasoning_effort: Option<String>,
    pub tried_providers_json: Option<serde_json::Value>,
    pub request_kind: Option<String>,
    pub effective_provider_type: Option<String>,
    pub affinity_hit: Option<bool>,
    pub affinity_key_hash: Option<String>,
    pub affinity_target: Option<String>,
    pub session_affinity_value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_dispatch: Option<monoize_core::upstream_websocket::UpstreamDispatch>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arrived_at_once: bool,
    pub created_at: String,
    pub created_at_unix_ms: i64,
}

impl SpoolRequestLog {
    pub(super) fn from_log(id: String, log: InsertRequestLog) -> Self {
        Self {
            id,
            terminal_at_unix_us: None,
            request_id: log.request_id,
            user_id: log.user_id,
            api_key_id: log.api_key_id,
            model: log.model,
            provider_id: log.provider_id,
            upstream_model: log.upstream_model,
            upstream_response_model: log.upstream_response_model,
            channel_id: log.channel_id,
            names: log.names,
            is_stream: log.is_stream,
            input_tokens: log.input_tokens,
            output_tokens: log.output_tokens,
            cache_read_tokens: log.cache_read_tokens,
            cache_creation_tokens: log.cache_creation_tokens,
            tool_prompt_tokens: log.tool_prompt_tokens,
            reasoning_tokens: log.reasoning_tokens,
            accepted_prediction_tokens: log.accepted_prediction_tokens,
            rejected_prediction_tokens: log.rejected_prediction_tokens,
            provider_multiplier: log.provider_multiplier.as_ref().map(ToString::to_string),
            charge_nano_usd: log.charge_nano_usd.map(|value| value.to_string()),
            status: log.status,
            usage_breakdown_json: log.usage_breakdown_json,
            billing_breakdown_json: log.billing_breakdown_json,
            error_code: log.error_code,
            error_message: log.error_message,
            error_http_status: log.error_http_status,
            duration_ms: log.duration_ms,
            ttfb_ms: log.ttfb_ms,
            ttft_ms: log.ttft_ms,
            request_ip: log.request_ip,
            reasoning_effort: log.reasoning_effort,
            tried_providers_json: log.tried_providers_json,
            request_kind: log.request_kind,
            effective_provider_type: log.effective_provider_type,
            affinity_hit: log.affinity_hit,
            affinity_key_hash: log.affinity_key_hash,
            affinity_target: log.affinity_target,
            session_affinity_value: log.session_affinity_value,
            session_ids: log.session_ids,
            upstream_dispatch: log.upstream_dispatch,
            arrived_at_once: log.arrived_at_once,
            created_at: crate::timestamps::rfc3339(log.created_at),
            created_at_unix_ms: log.created_at.as_millisecond(),
        }
    }

    pub(crate) fn apply_charge_meta(&mut self, meta: &serde_json::Value) {
        self.charge_nano_usd = meta
            .get("charge_nano_usd")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        if self.billing_breakdown_json.is_none()
            && let Some(mut breakdown) = meta.get("billing_breakdown").cloned()
            && let Ok(allocation) = crate::users::allocation_from_meta(meta)
        {
            allocation.apply_to_breakdown(&mut breakdown);
            self.billing_breakdown_json = Some(breakdown);
        }
        let usage = |name: &str| meta.get(name).and_then(|v| v.as_u64());
        self.input_tokens = self.input_tokens.or_else(|| usage("prompt_tokens"));
        self.output_tokens = self.output_tokens.or_else(|| usage("completion_tokens"));
        self.cache_read_tokens = self.cache_read_tokens.or_else(|| usage("cached_tokens"));
        self.cache_creation_tokens = self
            .cache_creation_tokens
            .or_else(|| usage("cache_creation_tokens"));
        self.reasoning_tokens = self.reasoning_tokens.or_else(|| usage("reasoning_tokens"));
        if self.provider_id.is_none() {
            self.provider_id = meta["provider_id"].as_str().map(str::to_owned);
        }
        if self.upstream_model.is_none() {
            self.upstream_model = meta["upstream_model"].as_str().map(str::to_owned);
        }
        if self.channel_id.is_none() {
            self.channel_id = meta["channel_id"].as_str().map(str::to_owned);
        }
    }

    pub fn to_insert_log(&self) -> InsertRequestLog {
        let created_at = crate::timestamps::parse(&self.created_at).unwrap_or_else(|_| {
            Timestamp::from_millisecond(self.created_at_unix_ms)
                .unwrap_or_else(|_| Timestamp::now())
        });
        InsertRequestLog {
            request_id: self.request_id.clone(),
            user_id: self.user_id.clone(),
            api_key_id: self.api_key_id.clone(),
            model: self.model.clone(),
            provider_id: self.provider_id.clone(),
            upstream_model: self.upstream_model.clone(),
            upstream_response_model: self.upstream_response_model.clone(),
            channel_id: self.channel_id.clone(),
            names: self.names.clone(),
            is_stream: self.is_stream,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_creation_tokens: self.cache_creation_tokens,
            tool_prompt_tokens: self.tool_prompt_tokens,
            reasoning_tokens: self.reasoning_tokens,
            accepted_prediction_tokens: self.accepted_prediction_tokens,
            rejected_prediction_tokens: self.rejected_prediction_tokens,
            provider_multiplier: self
                .provider_multiplier
                .as_deref()
                .and_then(|value| value.parse().ok()),
            charge_nano_usd: self
                .charge_nano_usd
                .as_deref()
                .and_then(|value| value.parse().ok()),
            status: self.status.clone(),
            usage_breakdown_json: self.usage_breakdown_json.clone(),
            billing_breakdown_json: self.billing_breakdown_json.clone(),
            error_code: self.error_code.clone(),
            error_message: self.error_message.clone(),
            error_http_status: self.error_http_status,
            duration_ms: self.duration_ms,
            ttfb_ms: self.ttfb_ms,
            ttft_ms: self.ttft_ms,
            request_ip: self.request_ip.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            tried_providers_json: self.tried_providers_json.clone(),
            request_kind: self.request_kind.clone(),
            effective_provider_type: self.effective_provider_type.clone(),
            affinity_hit: self.affinity_hit,
            affinity_key_hash: self.affinity_key_hash.clone(),
            affinity_target: self.affinity_target.clone(),
            session_affinity_value: self.session_affinity_value.clone(),
            session_ids: self.session_ids.clone(),
            upstream_dispatch: self.upstream_dispatch,
            arrived_at_once: self.arrived_at_once,
            created_at,
        }
    }
}

// Count the serialized bytes for admission without materializing a second
// JSON copy. A real serialization buffer is needed only for a failed batch.
pub(super) fn entry_bytes(
    log: &SpoolRequestLog,
    max: u64,
) -> Result<u64, RequestLogAdmissionError> {
    struct Counter(u64);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len() as u64);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut size = Counter(0);
    serde_json::to_writer(&mut size, log)
        .map_err(|e| RequestLogAdmissionError::Unavailable(e.to_string()))?;
    if size.0 > max {
        return Err(RequestLogAdmissionError::EntryTooLarge);
    }
    Ok(size.0)
}

fn request_log_u64_value(
    field: &'static str,
    value: Option<u64>,
    request_id: Option<&str>,
) -> Option<i64> {
    match value {
        Some(value) => match i64::try_from(value) {
            Ok(value) => Some(value),
            Err(_) => {
                tracing::warn!(
                    field,
                    value,
                    request_id = request_id.unwrap_or("<missing>"),
                    "request log scalar exceeds i64 and will be stored as null"
                );
                None
            }
        },
        None => None,
    }
}

// One projection for both row-wise VALUES and column-wise UNNEST. Bind
// nullable arrays directly through SQLx: SeaORM arrays require non-null elements.
macro_rules! request_log_bindings {
    ($log:ident => $($field:expr),+ $(,)?) => {
        fn request_log_insert_values($log: &SpoolRequestLog) -> [sea_orm::Value; REQUEST_LOG_INSERT_COLUMNS] {
            [$(sea_orm::Value::from($field)),+]
        }

        pub(super) fn postgres_log_args(
            logs: &[SpoolRequestLog], stamps: &[(String, Timestamp)],
        ) -> Result<sqlx::postgres::PgArguments, sqlx::error::BoxDynError> {
            use sqlx::Arguments;
            let mut args = sqlx::postgres::PgArguments::default();
            args.reserve(REQUEST_LOG_INSERT_COLUMNS + 2, 0);
            if !stamps.is_empty() {
                let (ids, timestamps) = last_used_postgres(stamps);
                args.add(ids)?;
                args.add(timestamps)?;
            }
            $(args.add(logs.iter().map(|$log| $field).collect::<Vec<_>>())?;)+
            Ok(args)
        }
    };
}

request_log_bindings!(log =>
    log.id.as_str(),
    log.request_id.as_deref(),
    log.user_id.as_str(),
    log.api_key_id.as_deref(),
    log.model.as_str(),
    log.provider_id.as_deref(),
    log.upstream_model.as_deref(),
    log.upstream_response_model.as_deref(),
    log.channel_id.as_deref(),
    i32::from(log.is_stream),
    request_log_u64_value("input_tokens", log.input_tokens, log.request_id.as_deref()),
    request_log_u64_value("output_tokens", log.output_tokens, log.request_id.as_deref()),
    request_log_u64_value("cache_read_tokens", log.cache_read_tokens, log.request_id.as_deref()),
    request_log_u64_value("cache_creation_tokens", log.cache_creation_tokens, log.request_id.as_deref()),
    request_log_u64_value("tool_prompt_tokens", log.tool_prompt_tokens, log.request_id.as_deref()),
    request_log_u64_value("reasoning_tokens", log.reasoning_tokens, log.request_id.as_deref()),
    request_log_u64_value("accepted_prediction_tokens", log.accepted_prediction_tokens, log.request_id.as_deref()),
    request_log_u64_value("rejected_prediction_tokens", log.rejected_prediction_tokens, log.request_id.as_deref()),
    log.provider_multiplier.as_deref(),
    log.charge_nano_usd.as_deref(),
    log.status.as_str(),
    log.usage_breakdown_json.as_ref().map(serde_json::Value::to_string),
    log.billing_breakdown_json.as_ref().map(serde_json::Value::to_string),
    log.error_code.as_deref(),
    log.error_message.as_deref(),
    log.error_http_status.map(i64::from),
    request_log_u64_value("duration_ms", log.duration_ms, log.request_id.as_deref()),
    request_log_u64_value("ttfb_ms", log.ttfb_ms, log.request_id.as_deref()),
    request_log_u64_value("ttft_ms", log.ttft_ms, log.request_id.as_deref()),
    log.request_ip.as_deref(),
    log.reasoning_effort.as_deref(),
    log.tried_providers_json.as_ref().map(serde_json::Value::to_string),
    log.request_kind.as_deref(),
    log.effective_provider_type.as_deref(),
    log.affinity_hit.map(i32::from),
    log.affinity_key_hash.as_deref(),
    log.affinity_target.as_deref(),
    log.session_affinity_value.as_deref(),
    (!log.session_ids.is_empty()).then(|| serde_json::to_string(&log.session_ids).expect("session IDs serialize")),
    log.upstream_dispatch.map(|dispatch| serde_json::to_string(&dispatch).expect("dispatch serializes")),
    log.arrived_at_once.then_some(1_i32),
    log.created_at.as_str(),
    log.created_at_unix_ms,
);

static REQUEST_LOG_CONFLICT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    use std::fmt::Write as _;
    let mut sql = String::new();
    // A late replica delivery or failed-batch replay may have more detail
    // than the crash-recovery row. Never overwrite a real terminal row.
    sql.push_str(" ON CONFLICT(id) DO UPDATE SET ");
    let columns = REQUEST_LOG_INSERT_PREFIX
        .split_once('(')
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0;
    for (index, column) in columns.split(',').map(str::trim).skip(1).enumerate() {
        if index != 0 {
            sql.push(',');
        }
        write!(sql, "{column}=excluded.{column}").expect("write to String");
    }
    sql.push_str(" WHERE request_logs.error_code='request_log_recovered_from_ledger' AND request_logs.user_id=excluded.user_id AND excluded.error_code IS DISTINCT FROM 'request_log_recovered_from_ledger'");
    sql
});

// SQLx sends the concrete array OIDs at prepare time. Only two statement
// shapes are needed, independent of the number of logs and dirty keys.
pub(super) fn postgres_log_sql(touch_keys: bool) -> &'static str {
    static SQL: std::sync::LazyLock<[String; 2]> = std::sync::LazyLock::new(|| {
        [false, true].map(|touch| {
            let mut sql = String::new();
            if touch {
                sql.push_str(&format!("WITH touched AS ({POSTGRES_LAST_USED}) "));
            }
            sql.push_str(REQUEST_LOG_INSERT_PREFIX);
            sql.push_str("SELECT * FROM unnest(");
            let offset = if touch { 2 } else { 0 };
            for n in 1..=REQUEST_LOG_INSERT_COLUMNS {
                use std::fmt::Write;
                if n != 1 {
                    sql.push(',');
                }
                write!(sql, "${}", n + offset).unwrap();
            }
            sql.push(')');
            sql.push_str(&REQUEST_LOG_CONFLICT);
            sql
        })
    });
    &SQL[usize::from(touch_keys)]
}

pub(crate) fn request_log_insert_chunk<'a>(
    logs: impl ExactSizeIterator<Item = &'a SpoolRequestLog>,
) -> (String, Vec<sea_orm::Value>) {
    use std::fmt::Write as _;

    let row_count = logs.len();
    debug_assert!(row_count > 0 && row_count <= REQUEST_LOG_GROUP);
    let mut sql = String::from(REQUEST_LOG_INSERT_PREFIX);
    sql.push_str("VALUES ");
    let mut values = Vec::with_capacity(row_count.saturating_mul(REQUEST_LOG_INSERT_COLUMNS));
    for (row_index, log) in logs.enumerate() {
        if row_index > 0 {
            sql.push_str(", ");
        }
        sql.push('(');
        let first_bind = row_index
            .saturating_mul(REQUEST_LOG_INSERT_COLUMNS)
            .saturating_add(1);
        for column_index in 0..REQUEST_LOG_INSERT_COLUMNS {
            if column_index > 0 {
                sql.push_str(", ");
            }
            write!(sql, "${}", first_bind.saturating_add(column_index))
                .expect("writing to String cannot fail");
        }
        sql.push(')');
        values.extend(request_log_insert_values(log));
    }
    sql.push_str(&REQUEST_LOG_CONFLICT);
    debug_assert_eq!(values.len(), row_count * REQUEST_LOG_INSERT_COLUMNS);
    (sql, values)
}

// An interrupted request may have committed its charge before replacing the
// in-memory fallback. Correlate by the server UUID, never x-request-id.
pub(super) async fn reconcile_aborted_charges(
    db: &DbPool,
    entries: &mut [SpoolRequestLog],
    replay: bool,
) -> Result<(), String> {
    use sea_orm::ConnectionTrait;
    let ids: Vec<sea_orm::Value> = entries
        .iter()
        .filter(|log| {
            replay
                || (log.charge_nano_usd.is_none()
                    && log.status != crate::users::REQUEST_LOG_STATUS_SUCCESS)
        })
        .map(|log| log.id.as_str().into())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let params = (1..=ids.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let rows = db
        .read()
        .query_all_raw(db.stmt(
            &format!(
                "SELECT idempotency_key, user_id, meta_json FROM billing_ledger \
                 WHERE idempotency_key IN ({params})"
            ),
            ids,
        ))
        .await
        .map_err(|e| e.to_string())?;
    for row in rows {
        let id: String = row
            .try_get("", "idempotency_key")
            .map_err(|e| e.to_string())?;
        let user: String = row.try_get("", "user_id").map_err(|e| e.to_string())?;
        let raw: String = row.try_get("", "meta_json").map_err(|e| e.to_string())?;
        let Some(log) = entries
            .iter_mut()
            .find(|log| log.id == id && log.user_id == user)
        else {
            continue;
        };
        let meta: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if let Some(breakdown) = &mut log.billing_breakdown_json {
            crate::users::allocation_from_meta(&meta)?.apply_to_breakdown(breakdown);
        }
        log.apply_charge_meta(&meta);
        metrics::counter!("monoize_recovered_charged_admissions_total").increment(1);
    }
    Ok(())
}
