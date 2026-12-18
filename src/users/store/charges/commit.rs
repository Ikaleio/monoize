use super::super::*;
use super::queue::Charge;
use super::{LEDGER_CONFLICT, database, fixed_allocation, internal, sqlx_database, uncharged};
use std::collections::HashMap;
use std::fmt::Write;
use std::time::Instant;

const POSTGRES_FIXED_USER_SQL: &str = "\
WITH debit AS (\
    UPDATE users SET balance_nano_usd=(balance_nano_usd::numeric-$2::text::numeric)::text, updated_at=$3 \
    WHERE id=$1 AND balance_unlimited=0 AND CASE WHEN balance_nano_usd ~ '^-?[0-9]{1,39}$' THEN \
        balance_nano_usd::numeric <= 170141183460469231731687303715884105727 AND \
        balance_nano_usd::numeric-$2::text::numeric >= -170141183460469231731687303715884105728 ELSE FALSE END \
    RETURNING balance_nano_usd AS balance\
), ledger AS (\
    INSERT INTO billing_ledger (id,user_id,kind,delta_nano_usd,balance_after_nano_usd,meta_json,created_at,idempotency_key) \
    SELECT v.id,$1,'request_charge',v.delta,(debit.balance::numeric+v.tail::numeric)::text,v.meta,$3,v.sid \
    FROM debit CROSS JOIN unnest($4::text[], $5::text[], $6::text[], $7::text[], $8::text[]) \
    AS v(id,delta,tail,meta,sid)\
) SELECT balance FROM debit";

const POSTGRES_FIXED_KEY_SQL: &str = "\
WITH owner AS (SELECT id FROM users WHERE id=$1 FOR UPDATE), \
debit AS (\
    UPDATE api_keys SET sub_account_balance_nano=(sub_account_balance_nano::numeric-$2::text::numeric)::text \
    WHERE id=$9 AND user_id=(SELECT id FROM owner) AND sub_account_enabled=1 AND CASE WHEN sub_account_balance_nano ~ '^-?[0-9]{1,39}$' THEN \
        sub_account_balance_nano::numeric <= 170141183460469231731687303715884105727 AND \
        sub_account_balance_nano::numeric-$2::text::numeric >= -170141183460469231731687303715884105728 ELSE FALSE END \
    RETURNING sub_account_balance_nano AS balance\
), ledger AS (\
    INSERT INTO billing_ledger (id,user_id,kind,delta_nano_usd,balance_after_nano_usd,meta_json,created_at,idempotency_key) \
    SELECT v.id,$1,'api_key_charge',v.delta,(debit.balance::numeric+v.tail::numeric)::text,v.meta,$3,v.sid \
    FROM debit CROSS JOIN unnest($4::text[], $5::text[], $6::text[], $7::text[], $8::text[]) \
    AS v(id,delta,tail,meta,sid)\
) SELECT balance FROM debit";

type KeyBalanceMap = BTreeMap<String, (i128, i128, u64)>;

struct BatchWriteContext<'a> {
    user_id: &'a str,
    user_unlimited: bool,
    jobs: &'a [Charge],
    previous: &'a HashMap<String, PlanChargeAllocation>,
    now: jiff::Timestamp,
    now_raw: &'a str,
    active: Option<&'a crate::users::plans::SubscriptionSnapshot>,
}

struct BatchWritePlan {
    allocations: Vec<PlanChargeAllocation>,
    usage: crate::users::plans::PlanUsageBatch,
    sql: String,
    values: Vec<SeaValue>,
}

struct BatchExecInput<'a> {
    user_id: &'a str,
    original_main: i128,
    main_balance: i128,
    keys: &'a KeyBalanceMap,
    now_raw: String,
    sql: String,
    values: Vec<SeaValue>,
}

struct BalanceCommit {
    balance: i128,
    epoch: u64,
}

enum SubAccountCommits<'a> {
    None,
    Single { id: &'a str, commit: BalanceCommit },
    Batch(KeyBalanceMap),
}

struct CommittedChargeBatch<'a> {
    user_id: &'a str,
    jobs: &'a [Charge],
    committed_at: Instant,
    had_previous: bool,
    main_balance: Option<BalanceCommit>,
    sub_accounts: SubAccountCommits<'a>,
    plan_capacity: Option<(crate::users::plans::PlanCapacity, u64)>,
}

impl UserStore {
    // One implicit PostgreSQL transaction, including the owner lock and WAL
    // sync. No ON CONFLICT DO NOTHING: a collision must roll back the debit
    // as well. The normal locked retry can then read the original allocation.
    async fn commit_fixed_postgres(
        &self,
        user: &str,
        jobs: &[Charge],
    ) -> Result<Option<Vec<PlanChargeAllocation>>, BillingError> {
        let key = jobs[0].sub_account.as_deref();
        if !jobs
            .iter()
            .all(|j| j.fixed && j.sub_account.as_deref() == key)
        {
            return Ok(None);
        }
        let Some(total) = jobs
            .iter()
            .try_fold(0i128, |sum, job| sum.checked_add(job.amount))
        else {
            return Ok(None);
        };
        let sql = match key {
            Some(_) => POSTGRES_FIXED_KEY_SQL,
            None => POSTGRES_FIXED_USER_SQL,
        };
        // Keep one prepared statement per target across all batch sizes. The
        // tail in each row preserves its exact serial balance without a sort.
        let mut ids = Vec::with_capacity(jobs.len());
        let mut deltas = Vec::with_capacity(jobs.len());
        let mut tails = Vec::with_capacity(jobs.len());
        let mut metadata = Vec::with_capacity(jobs.len());
        let mut settlements = Vec::with_capacity(jobs.len());
        let mut tail = total;
        let mut allocations = Vec::with_capacity(jobs.len());
        for job in jobs {
            let allocation = fixed_allocation(job.amount);
            tail -= job.amount;
            ids.push(uuid::Uuid::new_v4().to_string());
            deltas.push((-job.amount).to_string());
            tails.push(tail.to_string());
            metadata.push(plan_charge_meta(&job.meta, &allocation).to_string());
            settlements.push(job.id.clone());
            allocations.push(allocation);
        }
        let mut query = sqlx::query_scalar::<_, String>(sql)
            .bind(user)
            .bind(total.to_string())
            .bind(crate::timestamps::rfc3339(Timestamp::now()))
            .bind(ids)
            .bind(deltas)
            .bind(tails)
            .bind(metadata)
            .bind(settlements);
        if let Some(id) = key {
            query = query.bind(id);
        }
        let epoch = match key {
            Some(id) => self.sub_account_balance_cache.epoch(id),
            None => self.balance_cache.epoch(user),
        };
        // Drain the whole response: an error after RETURNING is still a failed
        // statement. Do not publish a row before the implicit commit finishes.
        let rows = query
            .fetch_all(self.db.write().await.get_postgres_connection_pool())
            .await
            .map_err(|e| {
                if matches!(&e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
                {
                    internal(LEDGER_CONFLICT)
                } else {
                    sqlx_database(&e, &e)
                }
            })?;
        let committed_at = Instant::now();
        let Some(raw) = rows.first() else {
            return Ok(None);
        };
        let balance = parse_nano_usd(raw).map_err(internal)?;
        let (main_balance, sub_accounts) = match key {
            Some(id) => (
                None,
                SubAccountCommits::Single {
                    id,
                    commit: BalanceCommit { balance, epoch },
                },
            ),
            None => (
                Some(BalanceCommit { balance, epoch }),
                SubAccountCommits::None,
            ),
        };
        metrics::counter!("monoize_pg_fixed_charge_batches_total").increment(1);
        self.publish_committed_charges(CommittedChargeBatch {
            user_id: user,
            jobs,
            committed_at,
            had_previous: false,
            main_balance,
            sub_accounts,
            plan_capacity: None,
        });
        Ok(Some(allocations))
    }

    async fn lock_sub_account_keys_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        user_id: &str,
        jobs: &[Charge],
    ) -> Result<KeyBalanceMap, BillingError> {
        let mut keys = BTreeMap::new();
        let ids = jobs
            .iter()
            .filter_map(|job| job.sub_account.as_deref())
            .collect::<BTreeSet<_>>();
        if ids.is_empty() {
            return Ok(keys);
        }
        let params = (2..=ids.len() + 1)
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let mut values = vec![SeaValue::from(user_id)];
        values.extend(ids.into_iter().map(SeaValue::from));
        let rows = tx
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT id, sub_account_balance_nano FROM api_keys \
                     WHERE user_id=$1 AND sub_account_enabled=1 AND id IN ({params}) ORDER BY id{lock}"
                ),
                values,
            ))
            .await
            .map_err(database)?;
        for row in rows {
            let id: String = row.try_get("", "id").map_err(internal)?;
            let raw: String = row
                .try_get("", "sub_account_balance_nano")
                .map_err(internal)?;
            let balance = parse_nano_usd(&raw)
                .map_err(|e| BillingError::new(BillingErrorKind::InvalidStoredBalance, e))?;
            let epoch = self.sub_account_balance_cache.epoch(&id);
            keys.insert(id, (balance, balance, epoch));
        }
        Ok(keys)
    }

    async fn load_existing_ledger_allocations_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        user_id: &str,
        jobs: &[Charge],
    ) -> Result<HashMap<String, PlanChargeAllocation>, BillingError> {
        let mut previous = HashMap::new();
        let ids = (1..=jobs.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let rows = tx
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT idempotency_key, user_id, meta_json FROM billing_ledger \
                     WHERE idempotency_key IN ({ids})"
                ),
                jobs.iter().map(|job| job.id.as_str().into()).collect(),
            ))
            .await
            .map_err(database)?;
        for row in rows {
            let owner: String = row.try_get("", "user_id").map_err(internal)?;
            if owner != user_id {
                return Err(internal("settlement owner mismatch"));
            }
            let id: String = row.try_get("", "idempotency_key").map_err(internal)?;
            let raw: String = row.try_get("", "meta_json").map_err(internal)?;
            previous.insert(id, allocation_from_ledger(&raw).map_err(internal)?);
        }
        Ok(previous)
    }

    fn build_charge_batch_writes(
        ctx: BatchWriteContext<'_>,
        main_balance: &mut i128,
        keys: &mut KeyBalanceMap,
        mut capacity: Option<&mut crate::users::plans::PlanCapacity>,
    ) -> Result<BatchWritePlan, BillingError> {
        let mut usage = crate::users::plans::PlanUsageBatch::default();
        let mut allocations: Vec<PlanChargeAllocation> = Vec::with_capacity(ctx.jobs.len());
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut sql = String::from(
            "INSERT INTO billing_ledger (id, user_id, kind, delta_nano_usd, balance_after_nano_usd, meta_json, created_at, idempotency_key) VALUES ",
        );
        let mut values: Vec<SeaValue> = Vec::with_capacity(ctx.jobs.len() * 8 + 3);
        for job in ctx.jobs {
            if let Some(allocation) = ctx.previous.get(job.id.as_str()) {
                allocations.push(allocation.clone());
                continue;
            }
            if let Some(&index) = seen.get(job.id.as_str()) {
                allocations.push(allocations[index].clone());
                continue;
            }
            seen.insert(job.id.as_str(), allocations.len());
            let (kind, balance) = match job
                .sub_account
                .as_ref()
                .and_then(|id| keys.get_mut(id.as_str()))
            {
                Some((_, current, _)) => ("api_key_charge", current),
                None if ctx.user_unlimited => {
                    allocations.push(uncharged(job.amount));
                    continue;
                }
                None => ("request_charge", &mut *main_balance),
            };
            let allocation = if job.fixed {
                fixed_allocation(job.amount)
            } else {
                Self::allocate_charge(
                    PlanChargeRequest {
                        user_id: ctx.user_id,
                        api_key_id: job
                            .sub_account
                            .as_deref()
                            .or_else(|| job.meta.get("api_key_id").and_then(Value::as_str)),
                        billing_group_id: job.meta.get("billing_group_id").and_then(Value::as_str),
                        request_id: &job.id,
                        settled_charge_nano_usd: job.amount,
                        now: ctx.now,
                    },
                    ctx.active,
                    capacity.as_deref_mut(),
                    &mut usage,
                )?
            };
            *balance = balance
                .checked_sub(allocation.fallback_nano_usd)
                .ok_or_else(|| {
                    BillingError::new(BillingErrorKind::Overflow, "balance subtraction overflow")
                })?;
            if !values.is_empty() {
                sql.push(',');
            }
            let base = values.len();
            for i in 1..=8 {
                sql.push(if i == 1 { '(' } else { ',' });
                write!(&mut sql, "${}", base + i).expect("write to String");
            }
            sql.push(')');
            values.extend([
                SeaValue::from(uuid::Uuid::new_v4().to_string()),
                ctx.user_id.into(),
                kind.into(),
                (-allocation.fallback_nano_usd).to_string().into(),
                balance.to_string().into(),
                plan_charge_meta(&job.meta, &allocation).to_string().into(),
                ctx.now_raw.into(),
                job.id.as_str().into(),
            ]);
            allocations.push(allocation);
        }
        Ok(BatchWritePlan {
            allocations,
            usage,
            sql,
            values,
        })
    }

    async fn execute_charge_batch_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        mut input: BatchExecInput<'_>,
    ) -> Result<bool, BillingError> {
        let expected = (input.values.len() / 8) as u64;
        input
            .sql
            .push_str(" ON CONFLICT(idempotency_key) WHERE idempotency_key IS NOT NULL DO NOTHING");
        // PostgreSQL data-modifying CTEs let both balance tables and the
        // ledger share one round trip. SQLite shares the same WAL commit.
        let mut updates = Vec::new();
        if input.main_balance != input.original_main {
            let base = if self.db.is_postgres() {
                input.values.len()
            } else {
                0
            };
            let update = format!(
                "UPDATE users SET balance_nano_usd = ${}, updated_at = ${} WHERE id = ${}",
                base + 1,
                base + 2,
                base + 3
            );
            let params = vec![
                SeaValue::from(input.main_balance.to_string()),
                input.now_raw.into(),
                input.user_id.into(),
            ];
            if self.db.is_postgres() {
                input.values.extend(params);
                updates.push(format!("debit_user AS ({update})"));
            } else {
                tx.execute_raw(self.db.stmt(&update, params))
                    .await
                    .map_err(database)?;
            }
        }
        let mut pairs = String::new();
        let mut params = Vec::new();
        let offset = if self.db.is_postgres() {
            input.values.len()
        } else {
            0
        };
        for (id, &(original, balance, _)) in input.keys {
            if balance == original {
                continue;
            }
            if !pairs.is_empty() {
                pairs.push(',');
            }
            let base = offset + params.len();
            write!(pairs, "(${},${})", base + 1, base + 2).expect("write to String");
            params.extend([SeaValue::from(id.as_str()), balance.to_string().into()]);
        }
        if !params.is_empty() {
            if self.db.is_postgres() {
                input.values.extend(params);
                updates.push(format!(
                    "debit_keys AS (UPDATE api_keys AS k SET sub_account_balance_nano = v.balance \
                     FROM (VALUES {pairs}) AS v(id,balance) WHERE k.id = v.id)"
                ));
            } else {
                let update = format!(
                    "WITH v(id,balance) AS (VALUES {pairs}) \
                     UPDATE api_keys SET sub_account_balance_nano = v.balance \
                     FROM v WHERE api_keys.id = v.id"
                );
                tx.execute_raw(self.db.stmt(&update, params))
                    .await
                    .map_err(database)?;
            }
        }
        if !updates.is_empty() {
            input
                .sql
                .insert_str(0, &format!("WITH {} ", updates.join(",")));
        }
        let written = tx
            .execute_raw(self.db.stmt(&input.sql, input.values))
            .await
            .map_err(database)?;
        Ok(written.rows_affected() == expected)
    }

    fn publish_sub_account_balance(
        &self,
        account: Option<&mut super::queue::PendingAccount>,
        user_id: &str,
        id: &str,
        commit: BalanceCommit,
    ) {
        self.sub_account_balance_cache.committed(
            id,
            commit.epoch,
            UserBalance {
                user_id: user_id.to_owned(),
                balance_nano_usd: commit.balance,
                balance_unlimited: false,
            },
        );
        if let Some(account) = account {
            account.pending_debits.advance_key(id, commit.epoch);
        }
    }

    fn publish_committed_charges(&self, batch: CommittedChargeBatch<'_>) {
        let mut pending = self.charges.pending();
        let mut account = pending.get_mut(batch.user_id);
        if let Some(account) = account.as_mut() {
            account.pending_debits.release(batch.jobs);
        }
        if batch.had_previous {
            self.balance_cache.invalidate(batch.user_id);
            match &batch.sub_accounts {
                SubAccountCommits::None => {}
                SubAccountCommits::Single { id, .. } => {
                    self.sub_account_balance_cache.invalidate(id);
                }
                SubAccountCommits::Batch(keys) => {
                    for key in keys.keys() {
                        self.sub_account_balance_cache.invalidate(key);
                    }
                }
            }
        }
        if let Some((capacity, capacity_epoch)) = batch.plan_capacity {
            self.plan_capacity
                .committed(batch.user_id, capacity_epoch, capacity);
        }
        if let Some(main) = batch.main_balance {
            self.balance_cache.committed(
                batch.user_id,
                main.epoch,
                UserBalance {
                    user_id: batch.user_id.to_owned(),
                    balance_nano_usd: main.balance,
                    balance_unlimited: false,
                },
            );
        }
        match batch.sub_accounts {
            SubAccountCommits::None => {}
            SubAccountCommits::Single { id, commit } => {
                self.publish_sub_account_balance(account.as_deref_mut(), batch.user_id, id, commit);
            }
            SubAccountCommits::Batch(keys) => {
                for (id, (original, balance, epoch)) in keys {
                    if balance != original {
                        self.publish_sub_account_balance(
                            account.as_deref_mut(),
                            batch.user_id,
                            &id,
                            BalanceCommit { balance, epoch },
                        );
                    }
                }
            }
        }
        drop(pending);
        crate::db_cache::observe_commit_batch(
            "charge",
            std::time::Duration::ZERO,
            batch
                .jobs
                .iter()
                .map(|job| batch.committed_at.duration_since(job.started)),
        );
    }

    pub(super) async fn commit_charges(
        &self,
        user_id: &str,
        jobs: &[Charge],
        check_ledger: bool,
    ) -> Result<Vec<PlanChargeAllocation>, BillingError> {
        if self.db.is_postgres()
            && !check_ledger
            && let Some(allocations) = self.commit_fixed_postgres(user_id, jobs).await?
        {
            return Ok(allocations);
        }
        let tx = self.db.begin_write().await.map_err(database)?;
        let user = self.lock_user_balance_tx(&tx, user_id).await?;
        let mut main_balance = user.balance;
        let epoch = self.balance_cache.epoch(user_id);
        let mut keys = self.lock_sub_account_keys_tx(&tx, user_id, jobs).await?;
        // Normal admissions have unique server IDs. Only conflict/recovery
        // paths need a read, always AFTER the owner lock (READ COMMITTED).
        let previous = if check_ledger {
            self.load_existing_ledger_allocations_tx(&tx, user_id, jobs)
                .await?
        } else {
            HashMap::new()
        };
        let now = Timestamp::now();
        let now_raw = crate::timestamps::rfc3339(now);
        let active = if (!user.unlimited || !keys.is_empty())
            && jobs.iter().any(|job| {
                !job.fixed
                    && job
                        .meta
                        .get("billing_group_id")
                        .is_some_and(Value::is_string)
            }) {
            self.active_subscription_on(&*tx, user_id, now, true)
                .await
                .map_err(internal)?
        } else {
            None
        };
        let capacity_epoch = self.plan_capacity.epoch(user_id);
        let mut capacity = match &active {
            Some(plan) => Some(
                self.plan_capacity_on(&*tx, plan, now)
                    .await
                    .map_err(internal)?,
            ),
            None => None,
        };
        let plan = Self::build_charge_batch_writes(
            BatchWriteContext {
                user_id,
                user_unlimited: user.unlimited,
                jobs,
                previous: &previous,
                now,
                now_raw: &now_raw,
                active: active.as_ref(),
            },
            &mut main_balance,
            &mut keys,
            capacity.as_mut(),
        )?;
        if !plan.values.is_empty() {
            let applied = self
                .execute_charge_batch_tx(
                    &tx,
                    BatchExecInput {
                        user_id,
                        original_main: user.balance,
                        main_balance,
                        keys: &keys,
                        now_raw,
                        sql: plan.sql,
                        values: plan.values,
                    },
                )
                .await?;
            if !applied {
                // Roll back even the CTE effects. Retry against the ledger
                // under a fresh owner lock, never acknowledge speculative sums.
                tx.rollback().await.map_err(database)?;
                return Err(internal(LEDGER_CONFLICT));
            }
            if let Some(active_plan) = active.as_ref() {
                self.insert_plan_usage(&tx, active_plan, now, plan.usage)
                    .await?;
            }
        }
        tx.commit().await.map_err(database)?;
        let committed_at = Instant::now();
        self.publish_committed_charges(CommittedChargeBatch {
            user_id,
            jobs,
            committed_at,
            had_previous: !previous.is_empty(),
            main_balance: (main_balance != user.balance).then_some(BalanceCommit {
                balance: main_balance,
                epoch,
            }),
            sub_accounts: SubAccountCommits::Batch(keys),
            plan_capacity: capacity.map(|cap| (cap, capacity_epoch)),
        });
        Ok(plan.allocations)
    }
}
