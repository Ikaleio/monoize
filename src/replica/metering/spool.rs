use super::*;

// ---------------------------------------------------------------------------
// Durable delta spool (M3)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct DeltaSpool {
    dir: PathBuf,
    max_bytes: u64,
    bytes: std::sync::atomic::AtomicU64,
    files: std::sync::atomic::AtomicUsize,
    io_lock: tokio::sync::Mutex<()>,
}

impl DeltaSpool {
    pub fn new(dir: PathBuf, max_bytes: u64) -> Result<Self, String> {
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("metering_spool_unwritable: create dir: {error}"))?;
        let probe = dir.join(format!(".write-probe-{}", uuid::Uuid::new_v4().simple()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                let _ = std::fs::remove_file(&probe);
            }
            Err(error) => {
                return Err(format!("metering_spool_unwritable: {error}"));
            }
        }
        let mut total = 0u64;
        let mut files = 0;
        let entries =
            std::fs::read_dir(&dir).map_err(|error| format!("open delta spool dir: {error}"))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                if let Ok(meta) = entry.metadata() {
                    total += meta.len();
                    files += 1;
                }
            } else if path.file_name().and_then(|name| name.to_str())
                != Some(REPLICA_IDENTITY_FILE_NAME)
            {
                // Remove stale temporary files from an interrupted previous run; the
                // persisted replica identity (M9b) must survive this cleanup.
                let _ = std::fs::remove_file(&path);
            }
        }
        Ok(Self {
            dir,
            max_bytes: max_bytes.max(1),
            bytes: std::sync::atomic::AtomicU64::new(total),
            files: std::sync::atomic::AtomicUsize::new(files),
            io_lock: tokio::sync::Mutex::new(()),
        })
    }

    fn list_json_files(&self) -> Vec<(String, u64)> {
        match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                        return None;
                    }
                    let size = entry.metadata().ok()?.len();
                    let name = path.file_name()?.to_str()?.to_string();
                    Some((name, size))
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn reconstruct_pending_amounts(&self) -> Vec<(String, i128)> {
        let mut names = self.list_json_files();
        names.sort_by(|left, right| left.0.cmp(&right.0));
        let mut amounts = Vec::new();
        for (name, _) in names {
            let path = self.dir.join(&name);
            match std::fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<BalanceDelta>(&bytes) {
                    Ok(delta) => {
                        let Some(subject) = delta_subject(&delta) else {
                            continue;
                        };
                        let Ok(amount) = delta.amount_nano_usd.trim().parse::<i128>() else {
                            continue;
                        };
                        amounts.push((subject, amount));
                    }
                    Err(error) => {
                        tracing::warn!(
                            file = %name,
                            error = %error,
                            "skipping unreadable delta spool file during pending reconstruction"
                        );
                    }
                },
                Err(error) => {
                    tracing::warn!(
                        file = %name,
                        error = %error,
                        "skipping unreadable delta spool file during pending reconstruction"
                    );
                }
            }
        }
        amounts
    }

    pub fn pending_files(&self) -> usize {
        self.files.load(Ordering::Acquire)
    }

    /// `(pending file count, total pending bytes)` over the durable spool.
    pub fn pending_stats(&self) -> (usize, u64) {
        (self.pending_files(), self.bytes.load(Ordering::Acquire))
    }

    pub fn dir_display(&self) -> String {
        self.dir.display().to_string()
    }

    pub(super) async fn enqueue(
        &self,
        delta: &BalanceDelta,
        published: impl FnOnce(),
    ) -> Result<(), String> {
        let payload = serde_json::to_vec(delta).map_err(|error| error.to_string())?;
        let _io_guard = self.io_lock.lock().await;
        let current = self.bytes.load(Ordering::Acquire);
        if current + payload.len() as u64 > self.max_bytes {
            return Err(format!(
                "replica metering spool quota exhausted ({}/{})",
                current, self.max_bytes
            ));
        }
        let name = format!(
            "{:020}-{}.json",
            jiff::Timestamp::now().as_millisecond(),
            uuid::Uuid::new_v4().simple()
        );
        let final_path = self.dir.join(&name);
        let tmp_path = self.dir.join(format!(".tmp-{name}"));
        write_durable(&tmp_path, &payload).await?;
        if let Err(error) = tokio::fs::rename(&tmp_path, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(format!("publish delta spool file: {error}"));
        }
        if let Err(error) = sync_dir(&self.dir).await {
            tracing::warn!(error = %error, "delta spool directory sync failed");
        }
        self.bytes.fetch_add(payload.len() as u64, Ordering::AcqRel);
        self.files.fetch_add(1, Ordering::AcqRel);
        // The shipper cannot read (and ACK) this file until the matching
        // pending deduction is visible, even when a timer triggered shipping.
        published();
        Ok(())
    }

    pub async fn load_batch(&self, max_entries: usize) -> Vec<(PathBuf, u64, BalanceDelta)> {
        let _io_guard = self.io_lock.lock().await;
        let mut names: Vec<(String, u64)> = self.list_json_files();
        // Oldest first: the timestamp prefix sorts lexicographically.
        names.sort_by(|left, right| left.0.cmp(&right.0));
        let mut loaded = Vec::with_capacity(names.len().min(max_entries));
        for (name, size) in names.into_iter().take(max_entries) {
            let path = self.dir.join(&name);
            match tokio::fs::read(&path).await {
                Ok(bytes) => match serde_json::from_slice::<BalanceDelta>(&bytes) {
                    Ok(delta) => loaded.push((path, size, delta)),
                    Err(error) => {
                        let quarantine_dir = self.dir.join("quarantine");
                        let quarantined = quarantine_dir.join(&name);
                        let moved = tokio::fs::create_dir_all(&quarantine_dir)
                            .await
                            .and_then(|()| std::fs::rename(&path, &quarantined));
                        match moved {
                            Ok(()) => {
                                self.bytes.fetch_sub(size, Ordering::AcqRel);
                                self.files.fetch_sub(1, Ordering::AcqRel);
                                tracing::error!(
                                    file = %name,
                                    quarantined = %quarantined.display(),
                                    error = %error,
                                    "quarantined unreadable balance delta for recovery"
                                );
                            }
                            Err(move_err) => {
                                tracing::error!(
                                    file = %name,
                                    error = %error,
                                    move_error = %move_err,
                                    "retaining unreadable balance delta for recovery"
                                );
                            }
                        }
                    }
                },
                Err(error) => {
                    tracing::warn!(file = %name, error = %error, "reading delta spool file failed");
                }
            }
        }
        loaded
    }

    pub(super) async fn release(&self, files: &[(PathBuf, u64)]) -> Vec<bool> {
        let _io_guard = self.io_lock.lock().await;
        let mut released = Vec::with_capacity(files.len());
        for (path, size) in files {
            match tokio::fs::remove_file(path).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(path = %path.display(), error = %error, "removing shipped delta file failed");
                    released.push(false);
                    continue;
                }
            }
            self.bytes.fetch_sub(*size, Ordering::AcqRel);
            self.files.fetch_sub(1, Ordering::AcqRel);
            released.push(true);
        }
        released
    }
}

async fn write_durable(path: &std::path::Path, payload: &[u8]) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|error| format!("create temp file: {error}"))?;
    file.write_all(payload)
        .await
        .map_err(|error| format!("write temp file: {error}"))?;
    file.sync_all()
        .await
        .map_err(|error| format!("sync temp file: {error}"))?;
    Ok(())
}

async fn sync_dir(dir: &std::path::Path) -> Result<(), String> {
    let file = tokio::fs::File::open(dir)
        .await
        .map_err(|error| error.to_string())?;
    file.sync_all().await.map_err(|error| error.to_string())
}
