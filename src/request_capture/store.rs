//! Which captures exist, who owns them and how long they live.

use super::queue::{Job, Queue};
use super::shared::{SharedTexts, TEXTS};
use super::{Finished, Opening, writer};
use crate::db::DbPool;
use jiff::Timestamp;
use monoize_core::auth::AuthResult;
use monoize_core::capture::{CaptureDownstreamProtocol, Recorder};
use monoize_core::monoize_routing::MonoizeRuntimeConfig;
use sea_orm::{ConnectionTrait, QueryResult};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime};
use tokio::sync::{RwLock, broadcast, watch};
use tokio::time::MissedTickBehavior;

const PLAIN: &str = "jsonl";
const HOUR_MS: i64 = 3_600_000;
/// Nothing went wrong, but somebody can still find out that the answer was bad.
const NORMAL_LIFETIME_MS: i64 = HOUR_MS;
const CLEANUP_EVERY: Duration = Duration::from_secs(60);
/// Files without a row are rare, and finding them reads the whole directory.
const ORPHANS_EVERY_PASSES: u32 = 60;
const ORPHAN_AGE: Duration = Duration::from_secs(86_400);
/// More than the last line of a complete capture.
const END_BYTES: u64 = 1024;
/// Bounds the parameters of one statement.
const BATCH: usize = 400;

const COLUMNS: &str = "file_name, request_id, user_id, api_key_id, created_at, \
    created_at_unix_ms, size_bytes, expires_at_unix_ms, abnormal, pinned";

#[derive(Clone)]
pub struct RequestCaptureStore {
    dump_dir: Arc<PathBuf>,
    shared: Arc<SharedTexts>,
    db: Option<DbPool>,
    runtime: Arc<RwLock<Arc<MonoizeRuntimeConfig>>>,
    /// Absent without a database, because nobody could find the captures.
    queue: Option<Queue>,
    is_stopping: Arc<AtomicBool>,
    /// The threads have the receivers.
    threads: watch::Sender<()>,
    next: Arc<AtomicU64>,
    ready: broadcast::Sender<CaptureReady>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct CaptureReady {
    pub request_id: String,
    pub user_id: String,
}

#[derive(Clone, Debug)]
pub struct CaptureRecord {
    pub file_name: String,
    pub request_id: String,
    pub user_id: String,
    pub api_key_id: String,
    pub created_at: String,
    pub created_at_unix_ms: i64,
    /// Without the texts that captures share.
    pub size_bytes: i64,
    pub expires_at_unix_ms: i64,
    pub abnormal: bool,
    pub pinned: bool,
}

impl CaptureRecord {
    fn read(row: &QueryResult) -> Result<Self, sea_orm::DbErr> {
        Ok(Self {
            file_name: row.try_get("", "file_name")?,
            request_id: row.try_get("", "request_id")?,
            user_id: row.try_get("", "user_id")?,
            api_key_id: row.try_get("", "api_key_id")?,
            created_at: row.try_get("", "created_at")?,
            created_at_unix_ms: row.try_get("", "created_at_unix_ms")?,
            size_bytes: row.try_get("", "size_bytes")?,
            expires_at_unix_ms: row.try_get("", "expires_at_unix_ms")?,
            abnormal: row.try_get("", "abnormal")?,
            pinned: row.try_get("", "pinned")?,
        })
    }

    /// Names the capture in the API. The rest of the file name says how it is stored.
    pub fn id(&self) -> &str {
        self.file_name
            .split_once('.')
            .map_or(self.file_name.as_str(), |(id, _)| id)
    }
}

impl RequestCaptureStore {
    pub fn new(database_dsn: &str, runtime: Arc<RwLock<Arc<MonoizeRuntimeConfig>>>) -> Self {
        let dump_dir = data_dir(database_dsn).join("dumps");
        Self {
            shared: Arc::new(SharedTexts::new(&dump_dir)),
            dump_dir: Arc::new(dump_dir),
            db: None,
            runtime,
            queue: None,
            is_stopping: Arc::default(),
            threads: watch::channel(()).0,
            next: Arc::default(),
            ready: broadcast::channel(256).0,
        }
    }

    /// Starts the threads and the cleanup. Without this call nothing is recorded.
    pub fn start(mut self, db: DbPool) -> io::Result<Self> {
        self.db = Some(db);
        let (queue, jobs) = Queue::new();
        writer::spawn(self.clone(), jobs, self.threads.subscribe())?;
        tokio::spawn(self.clone().clean_up());
        self.queue = Some(queue);
        Ok(self)
    }

    /// Writes down what is still in the queue and ends the threads. They need the database until then.
    /// What is not compressed yet stays as a plain file for the next start.
    pub async fn stop(&self) {
        self.is_stopping.store(true, Relaxed);
        if let Some(queue) = &self.queue {
            queue.send(Job::Stop);
        }
        self.threads.closed().await;
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.is_stopping.load(Relaxed)
    }

    pub(super) fn dump_dir(&self) -> &Path {
        &self.dump_dir
    }

    /// A receiver that lagged has to load its rows again.
    pub fn subscribe_ready(&self) -> broadcast::Receiver<CaptureReady> {
        self.ready.subscribe()
    }

    /// The files that the last process did not compress and register, also of requests that ran when
    /// it died. Only valid before the first recording.
    pub(super) fn left_behind(&self) -> Vec<Finished> {
        let Ok(entries) = fs::read_dir(self.dump_dir()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|kind| kind == PLAIN))
            .filter_map(|path| read_ends(&path).ok())
            .collect()
    }

    /// Compresses a finished file and makes it known. Until then the plain file stays, so that the
    /// next start can repeat this.
    pub(super) async fn keep(&self, finished: Finished) {
        let Finished {
            opening,
            is_abnormal,
        } = finished;
        let plain_name = format!("{}.{PLAIN}", opening.id);
        let packed_name = format!("{plain_name}.zst");
        let plain = self.dump_dir.join(&plain_name);
        let packed = self.dump_dir.join(&packed_name);
        let packed = writer::pack(&plain, &packed, &self.shared);
        let is_packed = packed.is_ok();
        let stored = match packed {
            Ok(size) => Ok((packed_name, size)),
            Err(error) => {
                tracing::warn!("cannot compress a request capture: {error}");
                fs::metadata(&plain).map(|plain| (plain_name, plain.len()))
            }
        };
        let (file_name, size) = match stored {
            Ok(stored) => stored,
            Err(error) => {
                tracing::warn!("lost a request capture: {error}");
                return;
            }
        };
        let lifetime = match is_abnormal {
            true => opening.retention_ms,
            false => opening.retention_ms.min(NORMAL_LIFETIME_MS),
        };
        let record = CaptureRecord {
            file_name,
            request_id: opening.request_id,
            user_id: opening.user_id,
            api_key_id: opening.api_key_id,
            created_at: opening.created_at,
            created_at_unix_ms: opening.created_at_ms,
            size_bytes: size as i64,
            expires_at_unix_ms: opening.created_at_ms.saturating_add(lifetime),
            abnormal: is_abnormal,
            pinned: false,
        };
        if let Err(error) = self.insert(&record).await {
            tracing::warn!("cannot register a request capture: {error}");
            return;
        }
        if is_packed && let Err(error) = fs::remove_file(&plain) {
            tracing::warn!("cannot delete an uncompressed request capture: {error}");
        }
        let _ = self.ready.send(CaptureReady {
            request_id: record.request_id,
            user_id: record.user_id,
        });
        if let Err(error) = self.enforce_size_budget().await {
            tracing::warn!("cannot make room for request captures: {error}");
        }
    }

    /// Keeps the row that is there when the process died between this and the end of [`Self::keep`].
    async fn insert(&self, record: &CaptureRecord) -> Result<(), String> {
        let sql = format!(
            "INSERT INTO request_capture_records ({COLUMNS}) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT (file_name) DO NOTHING"
        );
        let values = vec![
            record.file_name.as_str().into(),
            record.request_id.as_str().into(),
            record.user_id.as_str().into(),
            record.api_key_id.as_str().into(),
            record.created_at.as_str().into(),
            record.created_at_unix_ms.into(),
            record.size_bytes.into(),
            record.expires_at_unix_ms.into(),
            record.abnormal.into(),
            record.pinned.into(),
        ];
        self.execute(&sql, values).await
    }

    /// The living captures of a request, newest first.
    pub async fn find(
        &self,
        request_id: &str,
        user_id: Option<&str>,
    ) -> Result<Vec<CaptureRecord>, String> {
        let mut sql = format!(
            "SELECT {COLUMNS} FROM request_capture_records \
             WHERE request_id = $1 AND (pinned OR expires_at_unix_ms > $2)"
        );
        let now = Timestamp::now().as_millisecond();
        let mut values: Vec<sea_orm::Value> = vec![request_id.into(), now.into()];
        if let Some(user_id) = user_id {
            sql.push_str(" AND user_id = $3");
            values.push(user_id.into());
        }
        sql.push_str(" ORDER BY created_at_unix_ms DESC, file_name DESC");
        self.records(&sql, values).await
    }

    /// Returns when the capture expires now. One that is let go lives for at least another hour,
    /// so that a wrong click does not destroy it.
    pub async fn pin(&self, record: &CaptureRecord, pinned: bool) -> Result<i64, String> {
        let expires_at = match pinned {
            true => record.expires_at_unix_ms,
            false => record
                .expires_at_unix_ms
                .max(Timestamp::now().as_millisecond() + HOUR_MS),
        };
        self.execute(
            "UPDATE request_capture_records SET pinned = $1, expires_at_unix_ms = $2 \
             WHERE file_name = $3",
            vec![
                pinned.into(),
                expires_at.into(),
                record.file_name.as_str().into(),
            ],
        )
        .await?;
        Ok(expires_at)
    }

    /// Drops the row of a capture whose file is gone.
    pub async fn forget(&self, file_name: &str) -> Result<(), String> {
        self.execute(
            "DELETE FROM request_capture_records WHERE file_name = $1",
            vec![file_name.into()],
        )
        .await
    }

    async fn clean_up(self) {
        let mut interval = tokio::time::interval(CLEANUP_EVERY);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut pass = 0;
        loop {
            interval.tick().await;
            if let Err(error) = self.delete_expired().await {
                tracing::warn!("cannot delete expired request captures: {error}");
            }
            // The first pass also has to find out what the shared texts take.
            if pass == 0
                && let Err(error) = self.delete_orphans().await
            {
                tracing::warn!("cannot delete stray request captures: {error}");
            }
            pass = (pass + 1) % ORPHANS_EVERY_PASSES;
            // The limit can have changed.
            if let Err(error) = self.enforce_size_budget().await {
                tracing::warn!("cannot make room for request captures: {error}");
            }
        }
    }

    async fn delete_expired(&self) -> Result<(), String> {
        let sql = format!(
            "SELECT {COLUMNS} FROM request_capture_records \
             WHERE NOT pinned AND expires_at_unix_ms <= $1 \
             ORDER BY expires_at_unix_ms LIMIT {BATCH}"
        );
        loop {
            let now = Timestamp::now().as_millisecond();
            let expired = self.records(&sql, vec![now.into()]).await?;
            let count = expired.len();
            self.delete(expired, u64::MAX).await?;
            if count < BATCH {
                return Ok(());
            }
        }
    }

    /// Normal captures go first, or a busy hour of them would push out the ones that matter.
    async fn enforce_size_budget(&self) -> Result<(), String> {
        let budget = self.runtime.read().await.request_capture_max_total_bytes;
        if budget == 0 {
            return Ok(());
        }
        let budget = i64::try_from(budget).unwrap_or(i64::MAX);
        let sql = format!(
            "SELECT {COLUMNS} FROM request_capture_records WHERE NOT pinned \
             ORDER BY abnormal, created_at_unix_ms, file_name LIMIT {BATCH}"
        );
        loop {
            let excess = self.total_bytes().await? - budget;
            let Some(excess) = u64::try_from(excess).ok().filter(|excess| *excess > 0) else {
                return Ok(());
            };
            let victims = self.records(&sql, Vec::new()).await?;
            if victims.is_empty() {
                return Ok(());
            }
            self.delete(victims, excess).await?;
        }
    }

    async fn total_bytes(&self) -> Result<i64, String> {
        // PostgreSQL sums BIGINT as NUMERIC.
        let sql = "SELECT CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total \
                   FROM request_capture_records";
        let rows = self.query(sql, Vec::new()).await?;
        let total = rows.first().map(|row| row.try_get("", "total"));
        let total: i64 = total.transpose().map_err(|e| e.to_string())?.unwrap_or(0);
        Ok(total + self.shared.bytes())
    }

    /// Files that have no row: a crash came between the two, or an older version wrote them.
    async fn delete_orphans(&self) -> Result<(), String> {
        let dir = self.dump_dir.clone();
        let old = tokio::task::spawn_blocking(move || captures_older_than(&dir, ORPHAN_AGE))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        for names in old.chunks(BATCH) {
            let sql = format!(
                "SELECT {COLUMNS} FROM request_capture_records WHERE file_name IN ({})",
                placeholders(names.len())
            );
            let values = names.iter().map(|name| name.as_str().into()).collect();
            let known = self.records(&sql, values).await?;
            let is_orphan = |name: &&String| known.iter().all(|it| it.file_name != **name);
            let orphans = names.iter().filter(is_orphan).cloned().collect();
            self.delete_files(orphans, u64::MAX).await?;
        }
        let shared = self.shared.clone();
        tokio::task::spawn_blocking(move || shared.sweep())
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }

    /// Deletes captures from the start of the list until they freed `enough` bytes. The files go first.
    /// One that stays behind has no row and is found as an orphan later.
    async fn delete(&self, captures: Vec<CaptureRecord>, enough: u64) -> Result<(), String> {
        let names = captures.into_iter().map(|it| it.file_name).collect();
        let gone = self.delete_files(names, enough).await?;
        if gone.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "DELETE FROM request_capture_records WHERE file_name IN ({})",
            placeholders(gone.len())
        );
        let values = gone.iter().map(|name| name.as_str().into()).collect();
        self.execute(&sql, values).await
    }

    /// Returns the names that it went through. Nobody knows before what one frees, because captures
    /// share their texts.
    async fn delete_files(&self, names: Vec<String>, enough: u64) -> Result<Vec<String>, String> {
        let (dir, shared) = (self.dump_dir.clone(), self.shared.clone());
        let deleted = tokio::task::spawn_blocking(move || {
            let mut freed = 0;
            let mut gone = names;
            let last = gone.iter().position(|name| {
                match shared.delete(&dir.join(name)) {
                    Ok(bytes) => freed += bytes,
                    Err(error) => {
                        tracing::warn!("cannot delete the request capture {name}: {error}");
                    }
                }
                freed >= enough
            });
            gone.truncate(last.map_or(gone.len(), |last| last + 1));
            gone
        });
        deleted.await.map_err(|error| error.to_string())
    }

    async fn records(
        &self,
        sql: &str,
        values: Vec<sea_orm::Value>,
    ) -> Result<Vec<CaptureRecord>, String> {
        let rows = self.query(sql, values).await?;
        let records: Result<_, _> = rows.iter().map(CaptureRecord::read).collect();
        records.map_err(|error| error.to_string())
    }

    async fn query(
        &self,
        sql: &str,
        values: Vec<sea_orm::Value>,
    ) -> Result<Vec<QueryResult>, String> {
        let Some(db) = &self.db else {
            return Ok(Vec::new());
        };
        let rows = db.read().query_all_raw(db.stmt(sql, values)).await;
        rows.map_err(|error| error.to_string())
    }

    async fn execute(&self, sql: &str, values: Vec<sea_orm::Value>) -> Result<(), String> {
        let Some(db) = &self.db else {
            return Ok(());
        };
        let done = db.write().await.execute_raw(db.stmt(sql, values)).await;
        done.map(|_| ()).map_err(|error| error.to_string())
    }
}

fn placeholders(count: usize) -> String {
    let numbers: Vec<_> = (1..=count).map(|number| format!("${number}")).collect();
    numbers.join(", ")
}

/// What the first and the last line of a plain file say. Without an end the request was interrupted.
fn read_ends(path: &Path) -> io::Result<Finished> {
    #[derive(serde::Deserialize)]
    struct End {
        abnormal: bool,
    }
    let mut file = BufReader::new(fs::File::open(path)?);
    let mut first = String::new();
    file.read_line(&mut first)?;
    let opening = serde_json::from_str(&first)?;
    let size = file.get_ref().metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(END_BYTES)))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    let last = tail.trim_ascii_end().rsplit(|byte| *byte == b'\n').next();
    let end = last.and_then(|line| serde_json::from_slice::<End>(line).ok());
    Ok(Finished {
        opening,
        is_abnormal: end.is_none_or(|end| end.abnormal),
    })
}

/// The file names of old captures, also of those that only left their texts behind.
fn captures_older_than(dir: &Path, age: Duration) -> io::Result<Vec<String>> {
    let horizon = SystemTime::now() - age;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let metadata = entry.metadata()?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if metadata.modified()? >= horizon {
            continue;
        }
        if metadata.is_file() {
            names.push(name);
        } else if let Some(id) = name.strip_suffix(TEXTS) {
            names.push(format!("{id}.{PLAIN}.zst"));
        }
    }
    Ok(names)
}

/// The directory of the SQLite file, or `./data` with any other database.
fn data_dir(dsn: &str) -> PathBuf {
    let path = dsn
        .strip_prefix("sqlite://")
        .filter(|raw| !raw.contains(":memory:") && !raw.contains("mode=memory"))
        .and_then(|raw| raw.split('?').next())
        .filter(|path| !path.is_empty());
    path.and_then(|path| Path::new(path).parent())
        .map_or_else(|| PathBuf::from("./data"), Path::to_path_buf)
}

#[async_trait::async_trait]
impl monoize_core::capture::Capture for RequestCaptureStore {
    /// The recorder of a request whose API key asks for captures.
    async fn record(
        &self,
        auth: &AuthResult,
        request_id: Option<&str>,
        protocol: CaptureDownstreamProtocol,
        is_stream: bool,
    ) -> Option<Recorder> {
        let queue = self.queue.as_ref()?;
        if !self.runtime.read().await.request_capture_enabled {
            return None;
        }
        let created_at = Timestamp::now();
        let seconds = auth.request_capture_retention.duration_seconds();
        let opening = Opening {
            capture: self.next.fetch_add(1, Relaxed),
            max_bytes: monoize_core::runtime_settings::current().request_capture_max_session_bytes,
            id: uuid::Uuid::new_v4().simple().to_string(),
            request_id: request_id?.to_owned(),
            user_id: auth.user_id.clone()?,
            api_key_id: auth.api_key_id.clone()?,
            created_at: format!("{created_at:.3}"),
            created_at_ms: created_at.as_millisecond(),
            retention_ms: seconds as i64 * 1000,
            protocol: protocol.as_str().to_owned(),
            stream: is_stream,
        };
        let recorder =
            super::record::WireRecording::start(opening.capture, queue.clone(), opening.max_bytes);
        queue.send(Job::Open(Box::new(opening)));
        Some(recorder)
    }
}
