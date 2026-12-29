use super::super::listing::SummaryCache;
use super::{
    FINISHED, KEY, charge, col, primary_session, row_optional_i64, split_charge, split_charge_value,
};
use crate::db::DbPool;
use crate::db_cache::SpoolRequestLog;
use futures_util::TryStreamExt;
use sea_orm::{QueryResult, StreamTrait};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;
use xxhash_rust::xxh3::xxh3_128;

pub(super) const HOUR: i64 = 3_600_000;
const LOOKBACK: i64 = 30 * 24 * HOUR;
const MAX_USERS: usize = 8;
const MAX_BYTES: usize = 16 * 1024 * 1024;
// Match the per-user byte cap (~9.4 MiB of Points) so normal high-volume hours
// cache completely instead of tripping partial eviction on every read.
const FILL_ROWS: usize = 65_536;
const MAX_PENDING_LOGS: usize = 4096;
const EXACT_CHUNK_HOURS: i64 = 12;
const HOURLY_CHUNK_HOURS: i64 = 72;

pub(crate) type PerformanceCacheKey = (Vec<(String, String, Vec<String>)>, Vec<String>);

type FlightCell<V> = Arc<OnceCell<(Instant, Result<V, String>)>>;

#[derive(Debug)]
pub(crate) struct TtlFlightCache<K, V> {
    entries: Mutex<HashMap<K, FlightCell<V>>>,
    capacity: usize,
}

impl<K, V> Default for TtlFlightCache<K, V> {
    fn default() -> Self {
        Self::new(16)
    }
}

impl<K, V> TtlFlightCache<K, V> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            capacity,
        }
    }

    pub(crate) fn clear(&self) {
        self.entries.lock().unwrap().clear();
    }
}

impl<K: Eq + Hash + Clone, V: Clone> TtlFlightCache<K, V> {
    pub(crate) fn get(&self, key: &K, ttl: Duration) -> Option<V> {
        let entries = self.entries.lock().unwrap();
        let (at, result) = entries.get(key)?.get()?;
        if at.elapsed() < ttl {
            result.as_ref().ok().cloned()
        } else {
            None
        }
    }

    pub(crate) async fn get_or_try_init<F>(
        &self,
        key: K,
        ttl: Duration,
        load: F,
    ) -> Result<V, String>
    where
        F: Future<Output = Result<V, String>>,
    {
        let cell = {
            let mut entries = self.entries.lock().unwrap();
            entries.retain(|_, cell| match cell.get() {
                Some((at, result)) => result.is_ok() && at.elapsed() < ttl,
                None => Arc::strong_count(cell) > 1,
            });
            if let Some(cell) = entries.get(&key) {
                cell.clone()
            } else {
                if entries.len() >= self.capacity
                    && let Some(evict) = entries
                        .iter()
                        .filter_map(|(k, c)| c.get().map(|(at, _)| (k.clone(), *at)))
                        .min_by_key(|(_, at)| *at)
                        .map(|(k, _)| k)
                {
                    entries.remove(&evict);
                }
                let cell = Arc::new(OnceCell::new());
                entries.insert(key, cell.clone());
                cell
            }
        };
        let (_, result) = cell
            .get_or_init(|| async move { (Instant::now(), load.await) })
            .await;
        result.clone()
    }
}

// Only committed data enters this cache. Timestamps remain exact: two requests
// a millisecond apart can land on opposite sides of a rolling chart boundary.
#[derive(Debug)]
pub(super) struct Point {
    pub at: i64,
    pub last: i64,
    pub calls: u64,
    pub errors: u64,
    pub input: u64,
    pub output: u64,
    pub read: u64,
    pub write: u64,
    pub fees: [i128; 5],
}

impl Point {
    fn decode(row: &QueryResult, at: i64) -> Result<Self, String> {
        let count = |name| row_optional_i64(row, name).map(|n| n.unwrap_or_default().max(0) as u64);
        let input = count("input_tokens")?;
        let read = count("cache_read_tokens")?.min(input);
        let amount = charge(row)?;
        let fees = if amount == 0 {
            [0; 5]
        } else {
            col::<Option<String>>(row, "billing_breakdown_json")?
                .and_then(|raw| split_charge(&raw, amount))
                .unwrap_or([0, 0, 0, 0, amount])
        };
        Ok(Self {
            at,
            last: at,
            calls: 1,
            errors: u64::from(col::<String>(row, "status")? != "success"),
            input,
            output: count("output_tokens")?,
            read,
            write: count("cache_creation_tokens")?.min(input - read),
            fees,
        })
    }

    fn from_committed(log: &CommittedLog) -> Self {
        Self {
            at: log.at,
            last: log.at,
            calls: 1,
            errors: log.errors,
            input: log.input,
            output: log.output,
            read: log.read,
            write: log.write,
            fees: log.fees,
        }
    }

    fn merge(&mut self, other: Point) -> Result<(), String> {
        self.at = self.at.min(other.at);
        self.last = self.last.max(other.last);
        self.calls += other.calls;
        self.errors += other.errors;
        self.input += other.input;
        self.output += other.output;
        self.read += other.read;
        self.write += other.write;
        for (dst, amount) in self.fees.iter_mut().zip(other.fees) {
            *dst = dst.checked_add(amount).ok_or("Usage charge overflow")?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct CommittedLog {
    slot: i64,
    id_hash: u128,
    at: i64,
    model: String,
    key: String,
    session: Option<String>,
    finished: bool,
    errors: u64,
    input: u64,
    output: u64,
    read: u64,
    write: u64,
    fees: [i128; 5],
}

impl CommittedLog {
    fn from_spool(log: &SpoolRequestLog) -> Option<Self> {
        let amount = match log.charge_nano_usd.as_deref() {
            Some(raw) => crate::users::currency::parse_nano_usd(raw).ok()?,
            None => 0,
        };
        let fees = if amount == 0 {
            [0; 5]
        } else {
            log.billing_breakdown_json
                .as_ref()
                .and_then(|raw| split_charge_value(raw, amount))
                .unwrap_or([0, 0, 0, 0, amount])
        };
        let input = log.input_tokens.unwrap_or(0);
        let read = log.cache_read_tokens.unwrap_or(0).min(input);
        let write = log.cache_creation_tokens.unwrap_or(0).min(input - read);
        let finished = matches!(log.status.as_str(), "success" | "error" | "client_gone");
        Some(Self {
            slot: log.created_at_unix_ms / HOUR,
            id_hash: xxh3_128(log.id.as_bytes()),
            at: log.created_at_unix_ms,
            model: log.model.clone(),
            key: log.api_key_id.clone().unwrap_or_default(),
            session: log.session_ids.first().cloned(),
            finished,
            errors: u64::from(log.status != "success"),
            input,
            output: log.output_tokens.unwrap_or(0),
            read,
            write,
            fees,
        })
    }
}

#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Copy, Clone)]
enum Detail {
    #[default]
    Choices,
    Hourly,
    Exact,
}

// Coalesce old hours only when no interval boundary cuts through them. Keep
// the two most recent days exact for the rolling 24h view and its comparison.
fn detail(slot: i64, q: &super::UsageQuery, now: i64) -> Detail {
    let (from, to, previous) = (q.from, q.to, q.previous);
    let start = slot * HOUR;
    let end = start.saturating_add(HOUR);
    if end <= previous || start >= to {
        return Detail::Choices;
    }
    if end > now - 48 * HOUR {
        return Detail::Exact;
    }
    if start >= previous && end <= previous + (to - from) {
        return Detail::Hourly;
    }
    if start >= from && end <= to && q.bucket(start) == q.bucket(end - 1) {
        return Detail::Hourly;
    }
    Detail::Exact
}

#[derive(Debug, Default)]
pub(super) struct Hour {
    // The selector needs the most recent sighting, not a join per request.
    pub choices: HashMap<(String, String), i64>,
    pub streams: HashMap<(String, String, Option<String>), Vec<Point>>,
    // Track committed row IDs only for the active/previous hour so live flushes
    // fold in incrementally without double-counting across snapshot boundaries.
    seen_ids: Option<HashSet<u128>>,
    detail: Detail,
    partial: bool,
    retained: usize,
}

impl Hour {
    fn deliver(
        &mut self,
        visit: &mut impl FnMut(&Hour) -> Result<(), String>,
    ) -> Result<(), String> {
        for points in self.streams.values_mut() {
            points.sort_unstable_by_key(|point| point.at);
            if !self.partial {
                points.shrink_to_fit();
            }
        }
        visit(self)
    }

    fn seal_ids(&mut self) -> usize {
        self.seen_ids
            .take()
            .map_or(0, |set| set.capacity() * size_of::<u128>())
    }

    fn apply_committed(&mut self, log: &CommittedLog) -> Result<bool, String> {
        if self.detail == Detail::Choices {
            self.choices
                .entry((log.model.clone(), log.key.clone()))
                .and_modify(|latest| *latest = (*latest).max(log.at))
                .or_insert(log.at);
            return Ok(false);
        }
        let Some(seen) = self.seen_ids.as_mut() else {
            return Ok(true);
        };
        if !seen.insert(log.id_hash) {
            return Ok(false);
        }
        self.choices
            .entry((log.model.clone(), log.key.clone()))
            .and_modify(|latest| *latest = (*latest).max(log.at))
            .or_insert(log.at);
        if !log.finished {
            return Ok(false);
        }
        let point = Point::from_committed(log);
        let series = self
            .streams
            .entry((log.model.clone(), log.key.clone(), log.session.clone()))
            .or_default();
        if self.detail == Detail::Hourly
            && let Some(aggregate) = series.first_mut()
        {
            aggregate.merge(point)?;
        } else if series.last().is_none_or(|last| last.at <= point.at) {
            series.push(point);
            self.retained += 1;
        } else {
            let pos = series.partition_point(|existing| existing.at <= point.at);
            series.insert(pos, point);
            self.retained += 1;
        }
        Ok(false)
    }

    fn bytes(&self) -> usize {
        size_of::<Self>()
            + self
                .seen_ids
                .as_ref()
                .map_or(0, |set| set.capacity() * size_of::<u128>())
            + self
                .choices
                .iter()
                .map(|((m, k), _)| m.len() + k.len() + 80)
                .sum::<usize>()
            + self
                .streams
                .iter()
                .map(|((m, k, s), points)| {
                    m.len()
                        + k.len()
                        + s.as_ref().map_or(0, String::len)
                        + 128
                        + points.capacity() * size_of::<Point>()
                })
                .sum::<usize>()
    }
}

#[derive(Debug, Default)]
struct Pages {
    hours: BTreeMap<i64, Hour>,
    bytes: usize,
}

impl Pages {
    fn remove(&mut self, slot: i64) {
        if let Some(page) = self.hours.remove(&slot) {
            self.bytes -= page.bytes();
        }
    }

    fn evict_if_over_budget(&mut self) {
        while self.bytes > MAX_BYTES || self.hours.len() > 24 * 92 {
            let Some((_, page)) = self.hours.pop_first() else {
                break;
            };
            self.bytes -= page.bytes();
        }
    }

    fn insert(&mut self, slot: i64, page: Hour) {
        self.remove(slot);
        let bytes = page.bytes();
        if bytes > MAX_BYTES {
            return;
        }
        self.bytes += bytes;
        self.hours.insert(slot, page);
        self.evict_if_over_budget();
    }

    fn apply_pending(&mut self, pending: PendingChanges, current: i64) -> Result<(), String> {
        for slot in pending.dirty {
            self.remove(slot);
        }
        let seal_before = current.saturating_sub(1);
        for (&slot, page) in &mut self.hours {
            if slot < seal_before && page.seen_ids.is_some() {
                self.bytes -= page.seal_ids();
            }
        }
        for log in pending.inserts {
            let slot = log.slot;
            let Some(page) = self.hours.get_mut(&slot) else {
                continue;
            };
            let before = page.bytes();
            match page.apply_committed(&log) {
                Ok(true) => self.remove(slot),
                Ok(false) => self.bytes = self.bytes - before + page.bytes(),
                Err(err) => {
                    self.remove(slot);
                    return Err(err);
                }
            }
        }
        self.evict_if_over_budget();
        Ok(())
    }
}

#[derive(Default, Debug)]
struct PendingChanges {
    dirty: BTreeSet<i64>,
    inserts: Vec<CommittedLog>,
}

impl PendingChanges {
    fn mark_dirty(&mut self, slot: i64) {
        self.dirty.insert(slot);
    }

    fn push_insert(&mut self, log: CommittedLog) {
        if self.dirty.contains(&log.slot) {
            return;
        }
        if self.inserts.len() >= MAX_PENDING_LOGS {
            for pending in self.inserts.drain(..) {
                self.dirty.insert(pending.slot);
            }
            self.dirty.insert(log.slot);
            return;
        }
        self.inserts.push(log);
    }
}

#[derive(Default, Debug)]
struct History {
    // Readers share one fill. The write path only appends or marks slots dirty,
    // never waits for a reader or a database operation. Updates during a fill survive it.
    pages: tokio::sync::Mutex<Pages>,
    pending: Mutex<PendingChanges>,
}

#[derive(Default, Debug)]
pub(crate) struct UsageCache {
    users: Mutex<HashMap<String, (Instant, Arc<History>)>>,
    pub(in crate::users::request_logs) summaries: SummaryCache,
    pub(crate) performance: TtlFlightCache<PerformanceCacheKey, serde_json::Value>,
    pub(crate) admin_spend: TtlFlightCache<&'static str, crate::users::AdminSpendSnapshot>,
}

impl UsageCache {
    pub(crate) fn record_committed<'a>(&self, logs: impl IntoIterator<Item = &'a SpoolRequestLog>) {
        let mut affected = HashSet::new();
        let mut users = self.users.lock().unwrap();
        for log in logs {
            affected.insert(log.user_id.as_str());
            let Some((_, history)) = users.get(log.user_id.as_str()) else {
                continue;
            };
            let mut pending = history.pending.lock().unwrap();
            match CommittedLog::from_spool(log) {
                Some(entry) => pending.push_insert(entry),
                None => pending.mark_dirty(log.created_at_unix_ms / HOUR),
            }
            if pending.dirty.len() > 24 * 92 {
                drop(pending);
                users.remove(log.user_id.as_str());
            }
        }
        drop(users);
        self.summaries.invalidate_users(&affected);
    }

    pub(crate) fn invalidate<'a>(&self, changes: impl Iterator<Item = (&'a str, i64)>) {
        let mut affected = HashSet::new();
        let mut users = self.users.lock().unwrap();
        for (user, at) in changes {
            affected.insert(user);
            if let Some((_, history)) = users.get(user) {
                let mut pending = history.pending.lock().unwrap();
                pending.mark_dirty(at / HOUR);
                if pending.dirty.len() > 24 * 92 {
                    drop(pending);
                    users.remove(user);
                }
            }
        }
        drop(users);
        self.summaries.invalidate_users(&affected);
    }

    pub(crate) fn clear(&self) {
        self.summaries.clear();
        self.performance.clear();
        self.admin_spend.clear();
        self.users.lock().unwrap().clear()
    }

    pub(crate) fn expire_before(&self, cutoff: i64) {
        self.summaries.clear();
        self.performance.clear();
        self.admin_spend.clear();
        let mut users = self.users.lock().unwrap();
        users.retain(|_, (_, history)| {
            let Ok(mut pages) = history.pages.try_lock() else {
                return false;
            };
            while let Some((&slot, _)) = pages.hours.first_key_value() {
                if slot * HOUR >= cutoff {
                    break;
                }
                pages.remove(slot);
            }
            true
        });
    }

    fn history(&self, user: &str) -> Arc<History> {
        let mut users = self.users.lock().unwrap();
        if let Some((last, history)) = users.get_mut(user) {
            *last = Instant::now();
            return history.clone();
        }
        if users.len() >= MAX_USERS
            && let Some(key) = users
                .iter()
                .min_by_key(|(_, v)| v.0)
                .map(|(key, _)| key.clone())
        {
            users.remove(&key);
        }
        let history = Arc::new(History::default());
        users.insert(user.to_owned(), (Instant::now(), history.clone()));
        history
    }

    pub(super) async fn try_visit_cached(
        &self,
        user: &str,
        q: &super::UsageQuery,
        now: i64,
        mut visit: impl FnMut(&Hour) -> Result<(), String>,
    ) -> Result<bool, String> {
        let history = self.history(user);
        let mut pages = history.pages.lock().await;
        let current = now / HOUR;
        let pending = std::mem::take(&mut *history.pending.lock().unwrap());
        pages.apply_pending(pending, current)?;
        let ranges = slot_ranges(q, now);
        let required = |slot| detail(slot, q, now);
        let all_hit = ranges.iter().all(|&(start, end)| {
            (start..=end).all(|slot| {
                pages
                    .hours
                    .get(&slot)
                    .is_some_and(|p| p.detail >= required(slot))
            })
        });
        if !all_hit {
            return Ok(false);
        }
        for (start, end) in ranges {
            for slot in start..=end {
                visit(&pages.hours[&slot])?;
            }
        }
        Ok(true)
    }

    pub(super) async fn visit(
        &self,
        db: &DbPool,
        user: &str,
        q: &super::UsageQuery,
        now: i64,
        mut visit: impl FnMut(&Hour) -> Result<(), String>,
    ) -> Result<(), String> {
        let history = self.history(user);
        let mut pages = history.pages.lock().await;
        let current = now / HOUR;
        let pending = std::mem::take(&mut *history.pending.lock().unwrap());
        pages.apply_pending(pending, current)?;
        let ranges = slot_ranges(q, now);
        let required = |slot| detail(slot, q, now);
        for (start, end) in ranges {
            let mut slot = start;
            while slot <= end {
                let usable = |slot| {
                    pages
                        .hours
                        .get(&slot)
                        .is_some_and(|p| p.detail >= required(slot))
                };
                if usable(slot) {
                    visit(&pages.hours[&slot])?;
                    slot += 1;
                    continue;
                }
                let first = slot;
                let first_detail = required(first);
                let chunk_limit = match first_detail {
                    Detail::Choices => i64::MAX,
                    Detail::Hourly => HOURLY_CHUNK_HOURS,
                    Detail::Exact => EXACT_CHUNK_HOURS,
                };
                while slot <= end
                    && !usable(slot)
                    && required(slot) == first_detail
                    && slot - first < chunk_limit
                {
                    slot += 1;
                }
                let spec = RangeSpec {
                    first,
                    until: slot,
                    current,
                    detail: first_detail,
                };
                let loaded = read_range(db, user, spec, &mut visit).await?;
                for (index, hour) in loaded.into_iter().enumerate() {
                    if !hour.partial {
                        pages.insert(first + index as i64, hour);
                    }
                }
                tokio::task::yield_now().await;
            }
        }
        Ok(())
    }
}

fn slot_ranges(q: &super::UsageQuery, now: i64) -> [(i64, i64); 3] {
    let from = q.previous / HOUR;
    let to = (q.to - 1) / HOUR;
    let recent = (now - LOOKBACK) / HOUR;
    let current = now / HOUR;
    // Skip the gap between an older custom period and the selector window.
    [
        (from, to),
        (recent, current.min(from - 1)),
        (recent.max(to + 1), current),
    ]
}

#[derive(Clone, Copy)]
struct RangeSpec {
    first: i64,
    until: i64,
    current: i64,
    detail: Detail,
}

async fn read_range(
    db: &DbPool,
    user: &str,
    spec: RangeSpec,
    visit: &mut impl FnMut(&Hour) -> Result<(), String>,
) -> Result<Vec<Hour>, String> {
    let detailed = spec.detail != Detail::Choices;
    let track_ids = detailed && spec.until > spec.current.saturating_sub(1);
    let scope = "FROM request_logs rl WHERE rl.user_id=$1 AND rl.created_at_unix_ms >= $2 AND rl.created_at_unix_ms < $3";
    let sql = if detailed {
        let id_col = if track_ids { "rl.id," } else { "" };
        format!(
            "SELECT {id_col}rl.created_at_unix_ms AS at_ms,rl.model,{KEY} AS key_id,rl.status,
            rl.input_tokens,rl.output_tokens,rl.cache_read_tokens,rl.cache_creation_tokens,
            rl.charge_nano_usd,rl.billing_breakdown_json,{} AS session_id,({FINISHED}) AS finished {scope}",
            primary_session(db.is_sqlite())
        )
    } else {
        format!(
            "SELECT MAX(rl.created_at_unix_ms) AS at_ms,rl.model,{KEY} AS key_id
            {scope} GROUP BY rl.created_at_unix_ms/{HOUR},rl.model,rl.api_key_id"
        )
    };
    let track_from = spec.current.saturating_sub(1);
    let mut hours: Vec<_> = (spec.first..spec.until)
        .map(|slot| Hour {
            detail: spec.detail,
            seen_ids: (track_ids && slot >= track_from).then(HashSet::new),
            ..Hour::default()
        })
        .collect();
    let mut rows = db
        .read()
        .stream_raw(db.stmt(
            &sql,
            vec![
                user.into(),
                (spec.first * HOUR).into(),
                spec.until.saturating_mul(HOUR).into(),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?;
    let mut buffered = 0;
    while let Some(row) = rows.try_next().await.map_err(|e| e.to_string())? {
        let at: i64 = col(&row, "at_ms")?;
        let hour = &mut hours[(at / HOUR - spec.first) as usize];
        if let Some(seen) = hour.seen_ids.as_mut() {
            let id: String = col(&row, "id")?;
            seen.insert(xxh3_128(id.as_bytes()));
        }
        let model: String = col(&row, "model")?;
        let key: String = col(&row, "key_id")?;
        let choices = hour.choices.len();
        hour.choices
            .entry((model.clone(), key.clone()))
            .and_modify(|latest| *latest = (*latest).max(at))
            .or_insert(at);
        if detailed && col::<bool>(&row, "finished")? {
            let series = hour
                .streams
                .entry((model, key, col(&row, "session_id")?))
                .or_default();
            let point = Point::decode(&row, at)?;
            if hour.detail == Detail::Hourly
                && let Some(aggregate) = series.first_mut()
            {
                aggregate.merge(point)?;
            } else {
                series.push(point);
                buffered += 1;
                hour.retained += 1;
            }
        } else if choices != hour.choices.len() {
            buffered += 1;
            hour.retained += 1;
        }
        // The cache's eviction limit cannot constrain an in-progress fill.
        // Drain the largest slot, keeping complete neighboring slots cacheable.
        if buffered >= FILL_ROWS {
            let largest = hours.iter_mut().max_by_key(|hour| hour.retained).unwrap();
            buffered -= largest.retained;
            largest.partial = true;
            largest.deliver(visit)?;
            *largest = Hour {
                detail: largest.detail,
                partial: true,
                ..Hour::default()
            };
            tokio::task::yield_now().await;
        }
    }
    drop(rows);
    for hour in &mut hours {
        hour.deliver(visit)?;
    }
    Ok(hours)
}
