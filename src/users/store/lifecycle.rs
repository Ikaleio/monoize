use super::*;

impl UserStore {
    pub(crate) fn invalidate_replica_access(&self) {
        self.api_key_cache.invalidate_all();
        self.plan_access.invalidate_all();
        self.plan_capacity.invalidate_all();
    }

    pub fn is_reserved_internal_username(username: &str) -> bool {
        username
            .trim()
            .to_ascii_lowercase()
            .starts_with(RESERVED_INTERNAL_USER_PREFIX)
    }

    pub async fn new(
        db: crate::db::DbPool,
        log_broadcast: tokio::sync::broadcast::Sender<Vec<crate::users::InsertRequestLog>>,
    ) -> Result<Self, String> {
        Self::new_with_pending_request_logs(db, log_broadcast, Arc::new(dashmap::DashMap::new()))
            .await
    }

    pub async fn new_with_pending_request_logs(
        db: crate::db::DbPool,
        log_broadcast: tokio::sync::broadcast::Sender<Vec<crate::users::InsertRequestLog>>,
        pending_request_logs: Arc<dashmap::DashMap<String, crate::users::InsertRequestLog>>,
    ) -> Result<Self, String> {
        Self::new_with_pending_request_logs_and_spool_dir(
            db,
            log_broadcast,
            pending_request_logs,
            None,
        )
        .await
    }

    pub async fn new_with_pending_request_logs_and_spool_dir(
        db: crate::db::DbPool,
        log_broadcast: tokio::sync::broadcast::Sender<Vec<crate::users::InsertRequestLog>>,
        pending_request_logs: Arc<dashmap::DashMap<String, crate::users::InsertRequestLog>>,
        request_log_spool_dir: Option<std::path::PathBuf>,
    ) -> Result<Self, String> {
        Self::new_for_role(
            db,
            log_broadcast,
            pending_request_logs,
            request_log_spool_dir,
            false,
        )
        .await
    }

    /// `is_replica` skips the startup write passes (PRP11): transform-id canonicalization
    /// and expired-session deletion are primary responsibilities.
    pub async fn new_for_role(
        db: crate::db::DbPool,
        log_broadcast: tokio::sync::broadcast::Sender<Vec<crate::users::InsertRequestLog>>,
        pending_request_logs: Arc<dashmap::DashMap<String, crate::users::InsertRequestLog>>,
        request_log_spool_dir: Option<std::path::PathBuf>,
        is_replica: bool,
    ) -> Result<Self, String> {
        use std::time::Duration;
        let ttl = crate::db_cache::request_path_ttl(is_replica);
        let mut logs = crate::db_cache::RequestLogBatcher::new_with_spool_dir(
            128,
            request_log_spool_dir,
            log_broadcast,
            pending_request_logs,
        );
        let charges = Arc::new(ChargeQueue::new(db.charge_concurrency));
        if !is_replica {
            logs.settlements = Some(charges.clone());
        }
        let store = Self {
            db,
            last_used_batcher: crate::db_cache::LastUsedBatcher::new(),
            request_log_batcher: Arc::new(logs),
            api_key_cache: crate::db_cache::ApiKeyCache::new(Duration::from_secs(60)),
            charges,
            balance_cache: crate::db_cache::AccountCache::new(Duration::from_secs(30)),
            sub_account_balance_cache: crate::db_cache::AccountCache::new(Duration::from_secs(30)),
            plan_access: crate::db_cache::AccountCache::new(ttl),
            plan_capacity: crate::db_cache::AccountCache::new(ttl),
            group_ratio_cache: crate::db_cache::SnapshotCache::new(ttl),
            registration_lock: Arc::new(tokio::sync::Mutex::new(())),
            api_key_creation_lock: Arc::new(tokio::sync::Mutex::new(())),
            custom_transforms: crate::custom_transforms::CustomTransformSnapshotHandle::default(),
        };
        store
            .last_used_batcher
            .restore(&store.request_log_batcher)
            .await?;
        if !is_replica {
            store.migrate_transform_rule_ids().await?;
            store.cleanup_expired_sessions().await?;
            store.replay_charges(true).await?;
        }
        Ok(store)
    }

    /// Attaches the shared enabled custom-transform snapshot (CJS-AKV-2).
    pub fn with_custom_transforms(
        mut self,
        handle: crate::custom_transforms::CustomTransformSnapshotHandle,
    ) -> Self {
        self.custom_transforms = handle;
        self
    }

    pub fn spawn_background_tasks(&self) {
        self.spawn_background_tasks_for_role(false);
    }

    /// On a replica the DB flush loops, session cleanup, and log retention loops are
    /// replaced by the shipment pipeline (`primary-replica-deployment.spec.md` PRP12).
    pub fn spawn_background_tasks_for_role(&self, is_replica: bool) {
        if !is_replica {
            self.spawn_charge_recovery();
            self.request_log_batcher.as_ref().clone().spawn_group_flush(
                self.db.clone(),
                std::time::Duration::from_millis(16),
                Some(self.last_used_batcher.clone()),
            );
            // Keep the ledger anti-join off the startup/forwarding path. A
            // late replay with the real terminal row supersedes recovery.
            let store = self.clone();
            let before = Timestamp::now();
            tokio::spawn(async move {
                loop {
                    match store.recover_missing_charge_logs(before).await {
                        Ok(()) => break,
                        Err(error) => {
                            tracing::warn!(%error, "recovering interrupted charges failed; retrying");
                            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        }
                    }
                }
            });
        }
        self.api_key_cache
            .clone()
            .spawn_eviction_task(std::time::Duration::from_secs(30));
        if is_replica {
            return;
        }
        let store = self.clone();
        tokio::spawn(async move {
            if let Err(error) = store.warm_home_usage().await {
                tracing::warn!(%error, "failed to warm personal usage");
            }
        });
        let store = self.clone();
        tokio::spawn(async move {
            loop {
                monoize_core::runtime_settings::wait_interval(session_cleanup_interval).await;
                if let Err(error) = store.cleanup_expired_sessions().await {
                    tracing::warn!(%error, "failed to cleanup expired sessions");
                }
            }
        });
        let store = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(
                    crate::users::request_logs::REQUEST_LOG_RETENTION_INTERVAL_SECS,
                ))
                .await;
                if let Err(e) = store.cleanup_expired_request_logs().await {
                    tracing::warn!("failed to cleanup expired request logs: {e}");
                }
            }
        });
    }

    /// Replica shipment pipeline access (PRP12/M4).
    pub fn last_used_batcher_clone(&self) -> crate::db_cache::LastUsedBatcher {
        self.last_used_batcher.clone()
    }

    /// Replica shipment pipeline access (PRP12/M4).
    pub fn request_log_batcher_clone(&self) -> crate::db_cache::RequestLogBatcher {
        let mut batcher = self.request_log_batcher.as_ref().clone();
        batcher.replica_capacity = Some(self.plan_capacity.clone());
        batcher
    }

    /// Return active charge tickets and outstanding durable recovery batches.
    pub fn pending_charge_counts(&self) -> (usize, usize) {
        self.charges.pending_counts()
    }

    /// Release admitted publishers and journal stalled settlements when the
    /// graceful terminal window expires. Call only after stopping admission.
    pub fn expedite_shutdown(&self) {
        self.charges.expedite();
        self.request_log_batcher.release_shutdown_backlog();
    }

    /// After all terminal producers have exited, finish each writer or leave
    /// its uncommitted work on disk. Replicas must never flush to the local DB.
    pub async fn drain_pending_writes(&self) {
        self.charges.drain().await;
        if self.request_log_batcher.settlements.is_some() {
            // Retry already durable batches once without waiting for the
            // recovery timer. A stalled database must not hold up log spill.
            match tokio::time::timeout(
                std::time::Duration::from_secs(5),
                self.replay_charges(false),
            )
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::error!(%error, "charge drain retained recovery batches"),
                Err(_) => {
                    tracing::warn!("charge drain timed out; retaining synced recovery batches")
                }
            }
            self.charges.stop_recovery().await;
            self.request_log_batcher.flush_all(&self.db).await;
            self.last_used_batcher.flush(&self.db).await;
        } else {
            self.request_log_batcher.persist_remaining().await;
        }
        self.last_used_batcher
            .checkpoint(&self.request_log_batcher)
            .await;
    }
}
