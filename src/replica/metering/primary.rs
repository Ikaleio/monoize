use super::*;

async fn lock_delta_charge_account(
    db: &DbPool,
    tx: &sea_orm::DatabaseTransaction,
    delta: &BalanceDelta,
) -> Result<Option<(String, i128)>, String> {
    let mut sub_account: Option<(String, i128)> = None;
    if delta.kind == "api_key_charge" {
        let api_key_id = delta.api_key_id.as_deref().unwrap_or_default();
        let lock_suffix = if db.is_sqlite() { "" } else { " FOR UPDATE" };
        let row = tx
            .query_one(db.stmt(
                &format!("SELECT user_id, sub_account_enabled, sub_account_balance_nano FROM api_keys WHERE id = $1{lock_suffix}"),
                vec![api_key_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        match row {
            None => return Ok(None),
            Some(row) => {
                let owner: String = row
                    .try_get("", "user_id")
                    .map_err(|error| error.to_string())?;
                if owner != delta.user_id {
                    return Err("replica charge API key owner mismatch".to_string());
                }
                let enabled = row
                    .try_get::<Option<i32>>("", "sub_account_enabled")
                    .map_err(|error| error.to_string())?
                    .unwrap_or(0)
                    != 0;
                if enabled {
                    let raw = row
                        .try_get::<Option<String>>("", "sub_account_balance_nano")
                        .map_err(|error| error.to_string())?
                        .unwrap_or_else(|| "0".to_string());
                    let current = raw
                        .parse::<i128>()
                        .map_err(|_| "malformed stored sub-account balance".to_string())?;
                    sub_account = Some((api_key_id.to_string(), current));
                }
            }
        }
    }

    Ok(sub_account)
}

async fn insert_delta_ledger(
    db: &DbPool,
    tx: &sea_orm::DatabaseTransaction,
    delta: &BalanceDelta,
    allocation: &crate::users::PlanChargeAllocation,
    balance_after: Option<i128>,
) -> Result<(), String> {
    let ledger_meta = crate::users::plan_charge_meta(&delta.meta_json, allocation);
    let conflict_clause =
        "ON CONFLICT(idempotency_key) WHERE idempotency_key IS NOT NULL DO NOTHING";
    let sql = format!(
        "INSERT INTO billing_ledger (id, user_id, kind, delta_nano_usd, balance_after_nano_usd, meta_json, created_at, idempotency_key) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) {conflict_clause}"
    );
    let insert_result = tx
        .execute(db.stmt(
            &sql,
            vec![
                delta.delta_id.clone().into(),
                delta.user_id.clone().into(),
                delta.kind.clone().into(),
                (-allocation.fallback_nano_usd).to_string().into(),
                balance_after.map(|value| value.to_string()).into(),
                ledger_meta.to_string().into(),
                delta.created_at.clone().into(),
                delta.delta_id.clone().into(),
            ],
        ))
        .await
        .map_err(|error| error.to_string())?;
    if insert_result.rows_affected() == 0 {
        return Err("replica delta idempotency raced with another apply".to_string());
    }

    Ok(())
}

// A durable delta can reach the primary before its terminal log. Resolve the
// matching allocations in one indexed query per INSERT chunk in that case.
async fn insert_metered_logs(
    db: &DbPool,
    tx: &sea_orm::DatabaseTransaction,
    chunk: &[SpoolRequestLog],
) -> Result<u64, String> {
    let mut rows = std::borrow::Cow::Borrowed(chunk);
    let charged: Vec<_> = chunk
        .iter()
        .filter(|row| {
            row.charge_nano_usd.is_some() || row.status != crate::users::REQUEST_LOG_STATUS_SUCCESS
        })
        .collect();
    if !charged.is_empty() {
        let placeholders = (1..=charged.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let ledger = tx.query_all(db.stmt(
            &format!("SELECT idempotency_key, user_id, meta_json FROM billing_ledger WHERE idempotency_key IN ({placeholders})"),
            charged.iter().map(|log| log.id.as_str().into()).collect(),
        )).await.map_err(|e| e.to_string())?;
        for record in ledger {
            let id: String = record
                .try_get("", "idempotency_key")
                .map_err(|e| e.to_string())?;
            let user_id: String = record.try_get("", "user_id").map_err(|e| e.to_string())?;
            let raw: String = record.try_get("", "meta_json").map_err(|e| e.to_string())?;
            let allocation = crate::users::allocation_from_ledger(&raw)?;
            if let Some(log) = rows
                .to_mut()
                .iter_mut()
                .find(|log| log.id == id && log.user_id == user_id)
            {
                log.charge_nano_usd = Some(allocation.adjusted_charge_nano_usd.to_string());
                if let Some(breakdown) = log.billing_breakdown_json.as_mut() {
                    allocation.apply_to_breakdown(breakdown);
                }
            }
        }
    }
    let (sql, values) = crate::db_cache::request_log_insert_chunk(rows.iter());
    tx.execute(db.stmt(&sql, values))
        .await
        .map(|res| res.rows_affected())
        .map_err(|e| e.to_string())
}

async fn update_delta_request_log(
    db: &DbPool,
    tx: &sea_orm::DatabaseTransaction,
    delta: &BalanceDelta,
    request_id: &str,
    allocation: &crate::users::PlanChargeAllocation,
    changed: &mut Vec<(String, i64)>,
) -> Result<(), String> {
    // Pre-admission-UUID spools have only the external request id. Never
    // rewrite every row sharing that client-controlled string.
    let (query, key) = match delta.meta_json.get("settlement_id").and_then(Value::as_str) {
        Some(id) => (
            "SELECT id, billing_breakdown_json, created_at_unix_ms FROM request_logs WHERE id = $1 AND user_id = $2",
            id,
        ),
        None => (
            "SELECT id, billing_breakdown_json, created_at_unix_ms FROM request_logs WHERE request_id = $1 AND user_id = $2 ORDER BY created_at_unix_ms DESC NULLS LAST, created_at DESC, id DESC LIMIT 1",
            request_id,
        ),
    };
    let Some(row) = tx
        .query_one(db.stmt(query, vec![key.into(), delta.user_id.as_str().into()]))
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
    let raw: Option<String> = row
        .try_get("", "billing_breakdown_json")
        .map_err(|e| e.to_string())?;
    let breakdown = raw
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map(|mut value| {
            allocation.apply_to_breakdown(&mut value);
            value.to_string()
        });
    tx.execute(db.stmt(
        "UPDATE request_logs SET charge_nano_usd = $1, billing_breakdown_json = COALESCE($2, billing_breakdown_json) WHERE id = $3",
        vec![allocation.adjusted_charge_nano_usd.to_string().into(), breakdown.into(), id.into()],
    )).await.map_err(|e| e.to_string())?;
    if let Some(at) = row
        .try_get::<Option<i64>>("", "created_at_unix_ms")
        .map_err(|e| e.to_string())?
    {
        changed.push((delta.user_id.clone(), at));
    }
    Ok(())
}
// ---------------------------------------------------------------------------
// Primary-side ingest endpoint (I1–I6)
// ---------------------------------------------------------------------------

pub fn sha256_hex_lower(input: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(input.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn metering_error(
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> axum::response::Response {
    (
        status,
        axum::Json(serde_json::json!({ "error": { "code": code, "message": message.into() } })),
    )
        .into_response()
}

/// I2: bearer compared by SHA-256 digest equality (constant-time).
pub(crate) fn verify_ingest_token(headers: &HeaderMap, expected_digest: &[u8; 32]) -> bool {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| raw.strip_prefix("Bearer "))
        .map(str::trim);
    let Some(provided) = provided else {
        return false;
    };
    constant_time_eq(&sha256_hex_lower(provided), expected_digest)
}

pub(crate) async fn ingest_metering_handler(
    State(state): State<crate::app::AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(expected) = state.metering_token_digest else {
        return metering_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "ingest endpoint disabled",
        );
    };
    if !verify_ingest_token(&headers, &expected) {
        return metering_error(
            StatusCode::UNAUTHORIZED,
            "replica_auth_failed",
            "invalid replica token",
        );
    }
    let batch: MeteringBatch = match serde_json::from_slice(&body) {
        Ok(batch) => batch,
        Err(error) => {
            return metering_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "metering_batch_invalid",
                error.to_string(),
            );
        }
    };
    if batch.total_entries() > METERING_BATCH_HARD_CAP {
        return metering_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "metering_batch_too_large",
            format!("batch exceeds hard cap of {METERING_BATCH_HARD_CAP} entries"),
        );
    }
    for pair in &batch.last_used {
        if pair.api_key_id.is_empty()
            || chrono::DateTime::parse_from_rfc3339(&pair.last_used_at).is_err()
        {
            return metering_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "metering_batch_invalid",
                "last_used entries require api_key_id and last_used_at",
            );
        }
    }
    for delta in &batch.balance_deltas {
        if let Err(message) = validate_delta(delta) {
            return metering_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "metering_batch_invalid",
                message,
            );
        }
        if delta.kind == "api_key_charge" && delta.api_key_id.as_deref().unwrap_or("").is_empty() {
            return metering_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "metering_batch_invalid",
                "api_key_charge requires api_key_id",
            );
        }
    }

    if let Some(replica) = batch.replica.clone() {
        if replica.id.trim().is_empty() {
            return metering_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "metering_batch_invalid",
                "replica.id must be non-empty",
            );
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        state.replica_heartbeats.insert(
            replica.id.clone(),
            ReplicaHeartbeatRecord {
                heartbeat: replica,
                last_seen_unix_ms: now_ms,
            },
        );
    }

    match apply_metering_batch(&state.db_pool, &state.user_store, &batch).await {
        Ok(ack) => {
            if !batch.request_logs.is_empty() && state.log_broadcast.receiver_count() != 0 {
                let rows = batch
                    .request_logs
                    .iter()
                    .map(SpoolRequestLog::to_insert_log)
                    .collect::<Vec<_>>();
                let _ = state.log_broadcast.send(rows);
            }
            axum::Json(ack).into_response()
        }
        Err(error) => {
            tracing::warn!(error = %error, "metering batch apply failed; replica will retry");
            metering_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "metering_apply_failed",
                error,
            )
        }
    }
}

// ---------------------------------------------------------------------------
// Idempotent apply (I4–I5), also reused by the PRP9 promotion drain
// ---------------------------------------------------------------------------

const LAST_USED_CHUNK_ENTRIES: usize = 256;

async fn lock_metering_targets_pg(
    db: &DbPool,
    tx: &sea_orm::DatabaseTransaction,
    batch: &MeteringBatch,
) -> Result<(), String> {
    let owners = batch
        .balance_deltas
        .iter()
        .map(|d| d.user_id.as_str())
        .chain(
            batch
                .request_logs
                .iter()
                .filter(|l| {
                    l.charge_nano_usd.is_some()
                        || l.status != crate::users::REQUEST_LOG_STATUS_SUCCESS
                })
                .map(|l| l.user_id.as_str()),
        )
        .collect::<std::collections::BTreeSet<_>>();
    let keys = batch
        .balance_deltas
        .iter()
        .filter(|d| d.kind == "api_key_charge")
        .filter_map(|d| d.api_key_id.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    for (table, ids) in [("users", owners), ("api_keys", keys)] {
        if ids.is_empty() {
            continue;
        }
        let params = (1..=ids.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        tx.query_all(db.stmt(
            &format!("SELECT id FROM {table} WHERE id IN ({params}) ORDER BY id FOR UPDATE"),
            ids.into_iter().map(Into::into).collect(),
        ))
        .await
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn apply_metering_batch_tx(
    db: &DbPool,
    user_store: &crate::users::UserStore,
    tx: &sea_orm::DatabaseTransaction,
    batch: &MeteringBatch,
    changed: &mut Vec<(String, i64)>,
) -> Result<(u64, u64), String> {
    let mut applied_request_logs = 0u64;
    for chunk in batch
        .request_logs
        .chunks(crate::db_cache::log_insert_limit(db))
    {
        applied_request_logs += insert_metered_logs(db, tx, chunk)
            .await
            .map_err(|error| error.to_string())?;
    }
    for chunk in batch.last_used.chunks(LAST_USED_CHUNK_ENTRIES) {
        let pairs = chunk
            .iter()
            .filter_map(|pair| {
                chrono::DateTime::parse_from_rfc3339(&pair.last_used_at)
                    .ok()
                    .map(|parsed| (pair.api_key_id.clone(), parsed.with_timezone(&chrono::Utc)))
            })
            .collect::<Vec<_>>();
        if !pairs.is_empty() {
            crate::db_cache::execute_last_used_update(db, tx, &pairs)
                .await
                .map_err(|error| error.to_string())?;
        }
    }
    let mut applied_balance_deltas = 0u64;
    for delta in &batch.balance_deltas {
        applied_balance_deltas += apply_balance_delta(db, user_store, tx, delta, changed).await?;
    }
    Ok((applied_request_logs, applied_balance_deltas))
}

pub async fn apply_metering_batch(
    db: &DbPool,
    user_store: &crate::users::UserStore,
    batch: &MeteringBatch,
) -> Result<MeteringAck, String> {
    use sea_orm::TransactionTrait;

    let write = db.write().await;
    let tx = write.begin().await.map_err(|error| error.to_string())?;
    // All mutators lock users before API keys. Serialize split log/delta
    // shipments on the same user so neither side can miss the other's commit.
    if db.is_postgres() {
        lock_metering_targets_pg(db, &tx, batch).await?;
    }

    let mut changed = Vec::new();
    let (applied_request_logs, applied_balance_deltas) =
        match apply_metering_batch_tx(db, user_store, &tx, batch, &mut changed).await {
            Ok(counts) => counts,
            Err(error) => {
                if let Err(rollback_error) = tx.rollback().await {
                    tracing::warn!("metering apply rollback error: {rollback_error}");
                }
                return Err(error);
            }
        };

    tx.commit().await.map_err(|error| error.to_string())?;
    drop(write);
    let committed = chrono::Utc::now().timestamp_micros();
    crate::db_cache::observe_log_commit_batch(&batch.request_logs, committed);
    db.usage.invalidate(
        batch
            .request_logs
            .iter()
            .map(|log| (log.user_id.as_str(), log.created_at_unix_ms))
            .chain(changed.iter().map(|(user, at)| (user.as_str(), *at))),
    );
    // DPT-BP3: primary spend preflight reads balances through these caches.
    for delta in &batch.balance_deltas {
        user_store.balance_cache.invalidate(&delta.user_id);
        user_store.plan_capacity.invalidate(&delta.user_id);
        if let Some(api_key_id) = delta.api_key_id.as_deref() {
            user_store.sub_account_balance_cache.invalidate(api_key_id);
        }
    }
    metrics::counter!("monoize_primary_metering_applied_total").increment(applied_balance_deltas);
    Ok(MeteringAck {
        applied_request_logs,
        applied_last_used: batch.last_used.len() as u64,
        applied_balance_deltas,
    })
}

/// Apply one replica charge atomically. The pre-check avoids replaying plan usage. The
/// unique ledger key remains the database idempotency anchor for concurrent applies.
async fn apply_balance_delta(
    db: &DbPool,
    user_store: &crate::users::UserStore,
    tx: &sea_orm::DatabaseTransaction,
    delta: &BalanceDelta,
    changed: &mut Vec<(String, i64)>,
) -> Result<u64, String> {
    let already_applied = tx
        .query_one(db.stmt(
            "SELECT id FROM billing_ledger WHERE idempotency_key = $1",
            vec![delta.delta_id.clone().into()],
        ))
        .await
        .map_err(|error| error.to_string())?
        .is_some();
    if already_applied {
        return Ok(0);
    }
    let amount = delta
        .amount_nano_usd
        .trim()
        .parse::<i128>()
        .map_err(|_| "amount_nano_usd must be decimal i128 text".to_string())?;
    let request_id = delta
        .meta_json
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "replica charge metadata is missing request_id".to_string())?;
    let billing_group_id = delta
        .meta_json
        .get("billing_group_id")
        .and_then(Value::as_str);
    let user = user_store
        .lock_user_balance_tx(tx, &delta.user_id)
        .await
        .map_err(|error| error.message)?;
    let now = chrono::Utc::now();

    // Deletion or disabling already returned the sub-account funds to the
    // owner. Settle a delayed debit against that owner, as the primary does.
    let sub_account = lock_delta_charge_account(db, tx, delta).await?;
    let bypass = sub_account.is_none() && user.unlimited;
    let allocation = if bypass {
        crate::users::PlanChargeAllocation {
            adjusted_charge_nano_usd: amount,
            plan_covered_nano_usd: 0,
            fallback_nano_usd: 0,
            subscription_id: None,
            plan_id: None,
            multiplier: None,
        }
    } else {
        user_store
            .allocate_plan_charge_tx(
                tx,
                crate::users::PlanChargeRequest {
                    user_id: &delta.user_id,
                    api_key_id: delta
                        .api_key_id
                        .as_deref()
                        .or_else(|| delta.meta_json.get("api_key_id").and_then(Value::as_str)),
                    billing_group_id,
                    request_id: &delta.delta_id,
                    settled_charge_nano_usd: amount,
                    now,
                },
            )
            .await
            .map_err(|error| error.message)?
    };

    let balance_after = if let Some((api_key_id, current)) = sub_account {
        let next = checked_sub_allow_negative(current, allocation.fallback_nano_usd)?;
        if allocation.fallback_nano_usd > 0 {
            tx.execute(db.stmt(
                "UPDATE api_keys SET sub_account_balance_nano = $1 WHERE id = $2",
                vec![next.to_string().into(), api_key_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        }
        Some(next)
    } else if bypass {
        None
    } else {
        let next = checked_sub_allow_negative(user.balance, allocation.fallback_nano_usd)?;
        if allocation.fallback_nano_usd > 0 {
            tx.execute(db.stmt(
                "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
                vec![
                    next.to_string().into(),
                    now.to_rfc3339().into(),
                    delta.user_id.clone().into(),
                ],
            ))
            .await
            .map_err(|error| error.to_string())?;
        }
        Some(next)
    };

    insert_delta_ledger(db, tx, delta, &allocation, balance_after).await?;

    update_delta_request_log(db, tx, delta, request_id, &allocation, changed).await?;
    Ok(1)
}

fn checked_sub_allow_negative(current: i128, amount: i128) -> Result<i128, String> {
    // I5: negative results are allowed; only genuine i128 overflow aborts the batch.
    current
        .checked_sub(amount)
        .ok_or_else(|| "balance overflow".to_string())
}

/// PRP9: drain leftover delta spool entries directly into the local database when a
/// former replica starts as the primary. Runs after migrations, before serving traffic.
pub async fn drain_delta_spool_to_local_db(
    db: &DbPool,
    user_store: &crate::users::UserStore,
    spool: &DeltaSpool,
) -> Result<(), String> {
    loop {
        let files = spool.load_batch(METERING_BATCH_HARD_CAP).await;
        if files.is_empty() {
            if spool.pending_files() != 0 {
                return Err(format!(
                    "unreadable balance deltas remain at {}",
                    spool.dir_display()
                ));
            }
            return Ok(());
        }
        let batch = MeteringBatch {
            replica: None,
            request_logs: Vec::new(),
            last_used: Vec::new(),
            balance_deltas: files.iter().map(|(_, _, delta)| delta.clone()).collect(),
        };
        let ack = apply_metering_batch(db, user_store, &batch)
            .await
            .map_err(|error| {
                format!(
                    "promotion drain failed: {error}; spool entries preserved at {}",
                    spool.dir_display()
                )
            })?;
        // Every entry is now either applied or already present server-side under the
        // same idempotency key, so releasing all of them is safe.
        let refs: Vec<(PathBuf, u64)> = files
            .iter()
            .map(|(path, size, _)| (path.clone(), *size))
            .collect();
        let _ = ack.applied_balance_deltas;
        if spool.release(&refs).await.contains(&false) {
            return Err(format!(
                "could not release applied balance deltas at {}",
                spool.dir_display()
            ));
        }
        if files.len() < METERING_BATCH_HARD_CAP && spool.pending_files() == 0 {
            return Ok(());
        }
    }
}
