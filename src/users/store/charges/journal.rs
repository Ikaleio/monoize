use super::super::*;
use super::queue::{Charge, Outcome};
use super::{LEDGER_CONFLICT, retryable};
use std::time::Duration;

impl UserStore {
    pub(super) async fn recover_batch(
        &self,
        user: &str,
        jobs: &[Charge],
        error: BillingError,
    ) -> Vec<Outcome> {
        // A lost COMMIT response is ambiguous. Publish the exact IDs before
        // any retry, and exclude the replay scanner until this writer finishes.
        // Independent failed batches can still journal concurrently.
        let _owner = self.charges.recovery.read().await;
        let path = self.persist_failure(user, jobs, &error).await;
        let mut outcomes = Vec::with_capacity(jobs.len());
        let mut stack = vec![(jobs, Some(error))];
        while let Some((part, failed)) = stack.pop() {
            let mut result = match failed {
                Some(error) => Err(error),
                None => self.retry_charges(user, part).await,
            };
            for delay in [0, 5, 25, 100] {
                let Err(error) = &result else { break };
                if error.message != LEDGER_CONFLICT && !retryable(error) {
                    break;
                }
                if self.charges.force_journal.is_cancelled() {
                    break;
                }
                if delay != 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                result = self.retry_charges(user, part).await;
            }
            match result {
                Ok(values) => outcomes.extend(values.into_iter().map(Ok)),
                Err(error) if !retryable(&error) && part.len() > 1 => {
                    // Always commit the earlier half first: prefix sums and
                    // fallback debits must match serial settlement order.
                    let (left, right) = part.split_at(part.len() / 2);
                    stack.push((right, None));
                    stack.push((left, None));
                }
                Err(error) => {
                    // The durable failure fence now protects this owner until replay.
                    if retryable(&error) {
                        for job in part {
                            self.charges.deferred.insert(job.id.clone());
                        }
                    }
                    if let Some(account) = self.charges.pending().get_mut(user) {
                        account.pending_debits.release(part);
                    }
                    outcomes.extend(part.iter().map(|_| Err(error.clone())));
                }
            }
        }
        if outcomes.iter().all(Result::is_ok) {
            match self.remove_charge_journal(user, &path, jobs).await {
                Ok(()) => return outcomes,
                Err(error) => tracing::warn!(%error, "committed charge journal awaits cleanup"),
            }
        }
        self.charges.replay.notify_one();
        outcomes
    }

    async fn persist_failure(
        &self,
        user: &str,
        jobs: &[Charge],
        error: &BillingError,
    ) -> std::path::PathBuf {
        tracing::error!(user, count = jobs.len(), error = %error.message, "journaling unsettled charges");
        self.charges.journal(user, jobs);
        let bytes = Arc::new(serde_json::to_vec(&(user, jobs)).expect("charge metadata is JSON"));
        // Retry the same name if the rename succeeded but directory sync failed.
        let path = crate::db_cache::failure_batch_path(&self.request_log_batcher.journal_dir());
        loop {
            let target = path.clone();
            let payload = bytes.clone();
            match tokio::task::spawn_blocking(move || {
                crate::db_cache::journal_charges(&target, &payload)
            })
            .await
            {
                Ok(Ok(())) => break,
                failure => {
                    // Neither a DB nor journal acknowledgement exists. Retain
                    // the bounded tickets and backpressure this writer.
                    tracing::error!(?failure, "charge journal unavailable");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
        metrics::counter!("monoize_charge_journaled_total").increment(jobs.len() as u64);
        path
    }

    async fn remove_charge_journal(
        &self,
        user: &str,
        path: &std::path::Path,
        jobs: &[Charge],
    ) -> Result<(), String> {
        tokio::fs::remove_file(path)
            .await
            .map_err(|e| e.to_string())?;
        self.charges.unjournal(user, jobs);
        Ok(())
    }

    async fn repair_replayed_request_log(
        &self,
        user: &str,
        job: &Charge,
        allocation: PlanChargeAllocation,
    ) -> bool {
        let mut breakdown = job.meta.get("billing_breakdown").cloned();
        if let Some(value) = &mut breakdown {
            allocation.apply_to_breakdown(value);
        }
        let repaired = self
            .db
            .write()
            .await
            .execute_raw(self.db.stmt(
                "UPDATE request_logs SET charge_nano_usd = $1, billing_breakdown_json = COALESCE($4, billing_breakdown_json) \
                 WHERE id = $2 AND user_id = $3 AND (charge_nano_usd IS DISTINCT FROM $1 OR (billing_breakdown_json IS NULL AND $4 IS NOT NULL))",
                vec![
                    allocation.adjusted_charge_nano_usd.to_string().into(),
                    job.id.as_str().into(),
                    user.into(),
                    breakdown.map(|v| v.to_string()).into(),
                ],
            ))
            .await;
        if repaired.as_ref().is_ok_and(|r| r.rows_affected() > 0) {
            self.db.usage.clear();
        }
        repaired.is_ok()
    }

    async fn replay_charge_file(
        &self,
        path: std::path::PathBuf,
        startup: bool,
    ) -> Result<(), String> {
        let bytes = tokio::fs::read(&path).await.map_err(|e| e.to_string())?;
        let (user, jobs): (String, Vec<Charge>) =
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if startup {
            self.charges.journal(&user, &jobs);
        }
        let mut complete = true;
        let mut permanent = false;
        let mut transient = false;
        let mut released_deferred = false;
        let mut parts = vec![jobs.as_slice()];
        while let Some(part) = parts.pop() {
            match self.retry_charges(&user, part).await {
                Ok(allocations) => {
                    for (job, allocation) in part.iter().zip(allocations) {
                        released_deferred |= self.charges.deferred.remove(&job.id).is_some();
                        if !self
                            .repair_replayed_request_log(&user, job, allocation)
                            .await
                        {
                            complete = false;
                            transient = true;
                        }
                    }
                }
                Err(e) if !retryable(&e) && part.len() > 1 => {
                    let (left, right) = part.split_at(part.len() / 2);
                    parts.push(right);
                    parts.push(left);
                }
                Err(e) => {
                    tracing::error!(%user, error = %e.message, "charge journal remains pending");
                    if retryable(&e) {
                        for job in part {
                            self.charges.deferred.insert(job.id.clone());
                        }
                        transient = true;
                    } else {
                        for job in part {
                            released_deferred |= self.charges.deferred.remove(&job.id).is_some();
                        }
                        permanent = true;
                    }
                    complete = false;
                }
            }
        }
        if released_deferred {
            self.charges.committed.notify_waiters();
        }
        if permanent && !transient {
            // The file stays for manual repair. Its owner keeps spending and
            // editing balances; the next startup retries it once more.
            tracing::error!(%user, path = %path.display(), "charge requires repair; quarantined until restart");
            self.charges.quarantined.insert(path);
            self.charges.unjournal(&user, &jobs);
        } else if complete {
            self.remove_charge_journal(&user, &path, &jobs).await?;
        } else {
            self.charges.replay.notify_one();
        }
        Ok(())
    }

    // Startup and the failure-only worker are the sole consumers. Never
    // unlink before both COMMIT and the corresponding terminal-log repair.
    pub(in crate::users::store) async fn replay_charges(
        &self,
        startup: bool,
    ) -> Result<(), String> {
        let _recovery = self.charges.recovery.write().await;
        if !startup
            && (self.charges.force_journal.is_cancelled() || self.charges.journaled.is_empty())
        {
            return Ok(());
        }
        let mut dir = match tokio::fs::read_dir(self.request_log_batcher.journal_dir()).await {
            Ok(dir) => dir,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let mut files = Vec::new();
        while let Some(entry) = dir.next_entry().await.map_err(|e| e.to_string())? {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "batch")
                && !self.charges.quarantined.contains(&path)
            {
                files.push(path);
            }
        }
        files.sort_unstable();
        for path in files {
            self.replay_charge_file(path, startup).await?;
        }
        Ok(())
    }

    pub(in crate::users::store) fn spawn_charge_recovery(&self) {
        let store = self.clone();
        tokio::spawn(async move {
            loop {
                store.charges.replay.notified().await;
                tokio::time::sleep(Duration::from_secs(5)).await;
                if let Err(error) = store.replay_charges(false).await {
                    tracing::error!(%error, "cannot replay failed charges");
                    store.charges.replay.notify_one();
                }
            }
        });
    }
}
