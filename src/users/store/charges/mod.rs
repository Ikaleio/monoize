mod commit;
mod journal;
mod queue;

pub(in crate::users) use queue::ChargeQueue;

use super::*;
use queue::{Charge, Outcome, POSTGRES_BATCH, POSTGRES_FLUSH_AT, SQLITE_BATCH, Settlement, Ticket};
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, oneshot, watch};

const LEDGER_CONFLICT: &str = "settlement already recorded";

// Preserve the driver's error class on the transaction path. A single
// constraint/data failure must not turn into a retry of unrelated debits.
fn sqlx_database(sqlx: &sqlx::Error, display: impl std::fmt::Display) -> BillingError {
    let transient = match sqlx {
        sqlx::Error::Database(db) => {
            let code = db.code();
            let Some(code) = code.as_deref() else {
                return internal(display);
            };
            if db.try_downcast_ref::<sqlx::sqlite::SqliteError>().is_some() {
                // Extended SQLite codes keep the primary result in the low byte.
                code.parse::<i32>()
                    .is_ok_and(|n| matches!(n & 255, 5 | 6 | 8 | 9 | 10 | 13 | 14 | 15))
            } else {
                matches!(code.get(..2), Some("08" | "40" | "53" | "57" | "58")) || code == "55P03"
            }
        }
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::PoolClosed
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::WorkerCrashed => true,
        _ => return internal(display),
    };
    let class = if transient { "transient" } else { "permanent" };
    internal(format!("{class} database failure: {display}"))
}

fn database(error: sea_orm::DbErr) -> BillingError {
    use sea_orm::{DbErr, RuntimeErr};
    match &error {
        DbErr::Exec(RuntimeErr::SqlxError(e))
        | DbErr::Query(RuntimeErr::SqlxError(e))
        | DbErr::Conn(RuntimeErr::SqlxError(e)) => sqlx_database(e, &error),
        _ => internal(error),
    }
}

fn retryable(error: &BillingError) -> bool {
    if error.kind != BillingErrorKind::Internal {
        return false;
    }
    if error.message.starts_with("transient database failure:") {
        return true;
    }
    if error.message.starts_with("permanent database failure:") {
        return false;
    }
    // Some lower-level reads have already converted DbErr into strings.
    // Only connection/lock failures should hold unrelated jobs for backoff.
    let message = error.message.to_ascii_lowercase();
    [
        "pool timed out",
        "pool closed",
        "connection",
        "timed out",
        "timeout",
        "broken pipe",
        "deadlock",
        "serialization failure",
        "could not serialize",
        "database is locked",
        "database table is locked",
        "database is busy",
        "could not obtain lock",
        "disk i/o error",
        "database or disk is full",
        "too many clients",
        "server closed",
        "unexpected eof",
        "no space left",
        "read-only transaction",
        "readonly database",
        "shutting down",
    ]
    .iter()
    .any(|part| message.contains(part))
}

fn uncharged(amount: i128) -> PlanChargeAllocation {
    PlanChargeAllocation {
        adjusted_charge_nano_usd: amount.max(0),
        plan_covered_nano_usd: 0,
        fallback_nano_usd: 0,
        subscription_id: None,
        plan_id: None,
        multiplier: None,
    }
}

fn fixed_allocation(amount: i128) -> PlanChargeAllocation {
    PlanChargeAllocation {
        fallback_nano_usd: amount,
        ..uncharged(amount)
    }
}

fn internal(error: impl ToString) -> BillingError {
    BillingError::new(BillingErrorKind::Internal, error.to_string())
}

struct ChargeSubmission<'a> {
    user_id: &'a str,
    sub_account: Option<&'a str>,
    amount: i128,
    meta: Value,
    breakdown: Option<&'a Value>,
    id: String,
    started: Instant,
}

struct PreparedCharge {
    job: Charge,
    plan_epoch: Option<u64>,
    balance_epoch: u64,
    balance: Option<UserBalance>,
}

impl UserStore {
    // The cached value is always the raw committed balance. Loading it and
    // looking up the debit on opposite sides of publication would let a
    // pre-commit cache hit escape the debit. Never hold the lock during I/O.
    pub(crate) async fn effective_balance(
        &self,
        user: &str,
        key: Option<&str>,
    ) -> Result<Option<UserBalance>, String> {
        let (cache, id) = match key {
            Some(id) => (&self.sub_account_balance_cache, id),
            None => (&self.balance_cache, user),
        };
        loop {
            let progress = self.charges.committed.notified();
            let epoch = cache.epoch(id);
            let wait = {
                let mut pending = self.charges.pending();
                let debits = pending.get(user).map(|a| &a.pending_debits);
                let amount = debits.map_or(0, |d| d.amount(key));
                // A disabled/deleted key redirects settlement to the owner.
                // Wait for that routing decision rather than spending either
                // side of a transfer from a stale snapshot.
                let invalidated = debits.is_some_and(|d| {
                    d.keys.iter().any(|(k, (_, generation))| {
                        key.is_none_or(|id| id == k)
                            && self.sub_account_balance_cache.epoch(k) != *generation
                    })
                });
                if !invalidated && let Some(mut balance) = cache.cached(id, &|_| true) {
                    if balance.user_id != user {
                        return Ok(None);
                    }
                    if !balance.balance_unlimited {
                        let journaled = self.charges.journaled_amount(user, key);
                        balance.balance_nano_usd = balance
                            .balance_nano_usd
                            .checked_sub(amount)
                            .and_then(|b| b.checked_sub(journaled))
                            .ok_or_else(|| "pending balance subtraction overflow".to_owned())?;
                    }
                    return Ok(Some(balance));
                }
                let wait = invalidated || amount != 0;
                if wait && let Some(account) = pending.get_mut(user) {
                    account.flush_now();
                }
                wait
            };
            if wait {
                progress.await;
                continue;
            }
            let value = cache
                .get_or_load(
                    id,
                    |_| true,
                    || async {
                        match key {
                            Some(id) => self.load_sub_account_balance(id).await,
                            None => self.load_user_balance(user).await,
                        }
                    },
                )
                .await?;
            if value.is_none() && cache.epoch(id) == epoch {
                return Ok(None);
            }
        }
    }

    pub(in crate::users) async fn wait_for_balance_writes(
        &self,
        user: &str,
    ) -> Result<(), BillingError> {
        self.wait_for_prior_charges(user).await;
        loop {
            let progress = self.charges.committed.notified();
            {
                let mut pending = self.charges.pending();
                let Some(account) = pending.get_mut(user) else {
                    break;
                };
                account.flush_now();
            }
            progress.await;
        }
        // Absolute balance edits must not race a replayed debit.
        if self.charges.journaled.contains_key(user) {
            return Err(internal(
                "balance has charges awaiting database recovery; retry shortly",
            ));
        }
        Ok(())
    }

    pub(crate) fn begin_stream_settlement(
        &self,
        user: Option<&str>,
        request: Option<&str>,
    ) -> impl Send + use<> {
        user.zip(request)
            .map(|(user, id)| self.charges.begin(user, Some(id.trim())))
    }

    pub(crate) fn claim_stream_settlement(
        &self,
        user: &str,
        request: Option<&str>,
    ) -> impl Send + use<> {
        self.claim_settlement(user, request)
    }

    fn claim_settlement(&self, user: &str, request: Option<&str>) -> Option<Settlement> {
        request.and_then(|id| {
            let mut fences = self.charges.fences();
            let sequence = fences.get_mut(user)?.requests.remove(id.trim())?;
            Some(Settlement {
                owner: self.charges.clone(),
                user: user.to_owned(),
                request: None,
                sequence,
            })
        })
    }

    /// Waits for settlements that started earlier. Journaled charges do not
    /// block here: balance reads subtract them until replay.
    pub(crate) async fn wait_for_prior_charges(&self, user: &str) {
        let pending = self.charges.fences().get_mut(user).map(|f| {
            let through = f.next;
            if let Some((_, current)) = f.waiters.back().filter(|(id, _)| *id == through) {
                return current.subscribe();
            }
            let (sender, receiver) = watch::channel(());
            f.waiters.push_back((through, sender));
            receiver
        });
        if let Some(mut progress) = pending {
            let _ = progress.changed().await;
        }
    }

    // Only server admissions can reserve a fixed debit. Both paths return
    // the actual committed allocation, including on an idempotent retry.
    pub(crate) async fn charge_balance(
        &self,
        user_id: &str,
        sub_account: Option<&str>,
        amount: i128,
        meta: Value,
    ) -> Outcome {
        self.submit_charge(user_id, sub_account, amount, meta, None)
            .await
    }

    pub(crate) async fn enqueue_settlement(
        &self,
        user_id: &str,
        sub_account: Option<&str>,
        amount: i128,
        meta: Value,
        breakdown: &Value,
    ) -> Outcome {
        self.submit_charge(user_id, sub_account, amount, meta, Some(breakdown))
            .await
    }

    async fn prepare_charge(&self, mut sub: ChargeSubmission<'_>) -> PreparedCharge {
        // Plan coverage, multiplier and fallback depend on locked, rolling
        // consumption. Do not predict them from a cached capacity snapshot.
        let group = sub
            .meta
            .get("billing_group_id")
            .and_then(Value::as_str)
            .filter(|_| {
                sub.sub_account.is_some()
                    || sub.meta.get("api_key_id").is_some_and(Value::is_string)
            });
        let plan_epoch = group.map(|_| self.plan_access.epoch(sub.user_id));
        let fixed = sub.breakdown.is_some()
            && self.request_log_batcher.settlements.is_some()
            && uuid::Uuid::parse_str(&sub.id).is_ok()
            && match group {
                None => true,
                Some(group) => match self.get_active_billing_plan_group_ids(sub.user_id).await {
                    Ok(None) => true,
                    Ok(Some(groups)) => !groups.iter().any(|id| id == group),
                    Err(_) => false,
                },
            };
        if let Some(breakdown) = sub.breakdown {
            sub.meta["billing_breakdown"] = breakdown.clone();
        }
        let job = Charge {
            id: sub.id,
            sub_account: sub.sub_account.map(str::to_owned),
            amount: sub.amount,
            meta: sub.meta,
            started: sub.started,
            fixed,
            reserved: false,
        };
        // Preflight normally warmed this entry. A long stream can outlive the
        // TTL; refresh outside the publication lock, never against a net balance.
        let (cache, target) = match sub.sub_account {
            Some(key) => (&self.sub_account_balance_cache, key),
            None => (&self.balance_cache, sub.user_id),
        };
        let balance_epoch = cache.epoch(target);
        let has_pending_debits = {
            let pending = self.charges.pending();
            pending
                .get(sub.user_id)
                .is_some_and(|account| account.pending_debits.amount(sub.sub_account) != 0)
        };
        let balance = if fixed {
            if has_pending_debits {
                // Never cold-load a potentially post-commit DB balance into the
                // cache while an earlier debit is still counted in pending_debits.
                cache.cached(target, &|_| true)
            } else {
                cache
                    .get_or_load(
                        target,
                        |_| true,
                        || async {
                            match sub.sub_account {
                                Some(key) => self.load_sub_account_balance(key).await,
                                None => self.load_user_balance(sub.user_id).await,
                            }
                        },
                    )
                    .await
                    .ok()
                    .flatten()
            }
        } else {
            None
        };
        PreparedCharge {
            job,
            plan_epoch,
            balance_epoch,
            balance,
        }
    }

    async fn submit_charge(
        &self,
        user_id: &str,
        sub_account: Option<&str>,
        amount: i128,
        meta: Value,
        breakdown: Option<&Value>,
    ) -> Outcome {
        let started = Instant::now();
        if amount <= 0 {
            return Ok(uncharged(amount));
        }
        let request_id = meta
            .get("request_id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| internal("request charge metadata is missing request_id"))?;
        let id = meta
            .get("settlement_id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("local:{user_id}:{request_id}"), str::to_owned);
        let settlement = self
            .claim_settlement(user_id, Some(request_id))
            .unwrap_or_else(|| self.charges.begin(user_id, None));
        let slot = self
            .charges
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(internal)?;
        let prepared = self
            .prepare_charge(ChargeSubmission {
                user_id,
                sub_account,
                amount,
                meta,
                breakdown,
                id,
                started,
            })
            .await;
        let (complete, result) = oneshot::channel();
        let (release, start_worker) = self.enqueue_prepared_charge(
            user_id,
            sub_account,
            prepared,
            settlement,
            complete,
            slot,
        );
        // Publish the debit and transfer the slot before waking the next turn.
        // No cancellation point separates publication from starting the worker.
        drop(release);
        if start_worker {
            let store = self.clone();
            let user_id = user_id.to_owned();
            tokio::spawn(async move { store.run_charge_queue(user_id).await });
        }
        // The reservation is in-flight, never an acknowledgement. The worker
        // owns the job even if the submitting request is cancelled here.
        result.await.map_err(internal)?
    }

    fn enqueue_prepared_charge(
        &self,
        user_id: &str,
        sub_account: Option<&str>,
        mut prepared: PreparedCharge,
        settlement: Settlement,
        complete: oneshot::Sender<Outcome>,
        slot: OwnedSemaphorePermit,
    ) -> (Option<Settlement>, bool) {
        let (cache, target) = match sub_account {
            Some(key) => (&self.sub_account_balance_cache, key),
            None => (&self.balance_cache, user_id),
        };
        let mut release = Some(settlement);
        let mut pending = self.charges.pending();
        let (account, start) = match pending.get_mut(user_id) {
            Some(account) => (account, false),
            None => (pending.entry(user_id.to_owned()).or_default(), true),
        };
        // A previous batch can publish between the hot read and this lock.
        // Pair its new balance with the remaining reservations instead of
        // turning concurrent fixed admissions into a transactional batch.
        let current = cache.epoch(target);
        let balance = if prepared.job.fixed && current != prepared.balance_epoch {
            cache.cached(target, &|_| true)
        } else {
            prepared.balance.take()
        };
        let fence = if let Some(balance) = balance
            && balance.user_id == user_id
            && !balance.balance_unlimited
            && cache.epoch(target) == current
            && prepared
                .plan_epoch
                .is_none_or(|epoch| self.plan_access.epoch(user_id) == epoch)
            && account
                .pending_debits
                .reserve(&prepared.job, balance.balance_nano_usd, current)
        {
            prepared.job.reserved = true;
            None
        } else {
            prepared.job.fixed = false;
            release.take()
        };
        if !prepared.job.fixed || account.queue.len() + 1 == POSTGRES_FLUSH_AT {
            account.flush_now();
        }
        account.queue.push_back((
            prepared.job,
            Ticket {
                complete,
                fence,
                _slot: slot,
            },
        ));
        (release, start)
    }

    async fn run_charge_queue(&self, user: String) {
        let limit = if self.db.is_sqlite() {
            SQLITE_BATCH
        } else {
            POSTGRES_BATCH
        };
        let mut jobs = Vec::new();
        let mut tickets = Vec::new();
        loop {
            if self.db.is_postgres() {
                self.charges.coalesce_postgres(&user).await;
            }
            let permit = self
                .charges
                .transactions
                .acquire()
                .await
                .expect("charge queue is open");
            {
                let mut pending = self.charges.pending();
                let account = pending.get_mut(&user).expect("active charge queue");
                account.wake = None;
                account.flush_requested = false;
                for (job, ticket) in account.queue.drain(..account.queue.len().min(limit)) {
                    account.committing.push(job.id.clone());
                    jobs.push(job);
                    tickets.push(ticket);
                }
            }
            let check_ledger = jobs.iter().any(|job| job.id.starts_with("local:"));
            let batch = self
                .commit_before_shutdown(&user, &jobs, check_ledger)
                .await;
            drop(permit);
            let outcomes = match batch {
                Ok(allocations) => Ok(allocations),
                Err(error) => {
                    self.balance_cache.invalidate(&user);
                    self.plan_capacity.invalidate(&user);
                    for key in jobs.iter().filter_map(|job| job.sub_account.as_deref()) {
                        self.sub_account_balance_cache.invalidate(key);
                    }
                    Err(self.recover_batch(&user, &jobs, error).await)
                }
            };
            jobs.clear();
            let done = {
                let mut pending = self.charges.pending();
                let account = pending.get_mut(&user).expect("active charge queue");
                account.committing.clear();
                if account.queue.is_empty() {
                    pending.remove(&user);
                    true
                } else {
                    false
                }
            };
            self.charges.committed.notify_waiters();
            // Drain acquires every slot. Release them only after commit or
            // synced failure recovery AND removal from the pending index.
            match outcomes {
                Ok(allocations) => {
                    for (ticket, allocation) in tickets.drain(..).zip(allocations) {
                        ticket.finish(Ok(allocation));
                    }
                }
                Err(recovered) => {
                    for (ticket, outcome) in tickets.drain(..).zip(recovered) {
                        ticket.finish(outcome);
                    }
                }
            }
            if done {
                break;
            }
        }
    }

    async fn retry_charges(
        &self,
        user: &str,
        jobs: &[Charge],
    ) -> Result<Vec<PlanChargeAllocation>, BillingError> {
        let _permit = self
            .charges
            .transactions
            .acquire()
            .await
            .expect("charge queue is open");
        self.commit_before_shutdown(user, jobs, true).await
    }

    async fn commit_before_shutdown(
        &self,
        user: &str,
        jobs: &[Charge],
        check_ledger: bool,
    ) -> Result<Vec<PlanChargeAllocation>, BillingError> {
        // A deadline can interrupt an in-flight COMMIT. Treat that exactly
        // like a lost response, never as either a success or a safe rollback.
        tokio::select! {
            biased;
            result = self.commit_charges(user, jobs, check_ledger) => result,
            _ = self.charges.force_journal.cancelled() => {
                Err(internal("transient database failure: settlement drain deadline reached"))
            }
        }
    }
}
