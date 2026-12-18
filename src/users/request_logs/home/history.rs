use super::super::listing::{SummaryCache, report_snapshot};
use super::{FINISHED, KEY, charge, col, primary_session, row_optional_i64, split_charge};
use crate::db::DbPool;
use futures_util::TryStreamExt;
use sea_orm::{QueryResult, StreamTrait};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub(super) const HOUR: i64 = 3_600_000;
const LOOKBACK: i64 = 30 * 24 * HOUR;
const MAX_USERS: usize = 8;
const MAX_BYTES: usize = 12 * 1024 * 1024;
const FILL_ROWS: usize = 4096;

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

#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Copy, Clone)]
enum Detail {
    #[default]
    Choices,
    Hourly,
    Exact,
}

// Only retain exact timestamps when an interval boundary cuts through the hour.
fn detail(slot: i64, q: &super::UsageQuery) -> Detail {
    let (from, to, previous) = (q.from, q.to, q.previous);
    let start = slot * HOUR;
    let end = start.saturating_add(HOUR);
    if end <= previous || start >= to {
        return Detail::Choices;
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

    fn bytes(&self) -> usize {
        size_of::<Self>()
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

    fn insert(&mut self, slot: i64, page: Hour) {
        self.remove(slot);
        let bytes = page.bytes();
        if bytes > MAX_BYTES {
            return;
        }
        self.bytes += bytes;
        self.hours.insert(slot, page);
        while self.bytes > MAX_BYTES || self.hours.len() > 24 * 92 {
            let Some((_, page)) = self.hours.pop_first() else {
                break;
            };
            self.bytes -= page.bytes();
        }
    }
}

#[derive(Default, Debug)]
struct History {
    // Readers share one fill. The write path only marks slots dirty, never
    // waits for a reader or a database operation. Marks during a fill survive it.
    pages: tokio::sync::Mutex<Pages>,
    dirty: Mutex<std::collections::BTreeSet<i64>>,
}

#[derive(Default, Debug)]
pub(crate) struct UsageCache {
    users: Mutex<HashMap<String, (Instant, Arc<History>)>>,
    pub(in crate::users::request_logs) summaries: SummaryCache,
}

impl UsageCache {
    pub(crate) fn invalidate<'a>(&self, changes: impl Iterator<Item = (&'a str, i64)>) {
        let mut affected = std::collections::HashSet::new();
        let mut users = self.users.lock().unwrap();
        for (user, at) in changes {
            affected.insert(user);
            if let Some((_, history)) = users.get(user) {
                let mut dirty = history.dirty.lock().unwrap();
                dirty.insert(at / HOUR);
                if dirty.len() > 24 * 92 {
                    drop(dirty);
                    users.remove(user);
                }
            }
        }
        drop(users);
        self.summaries.invalidate_users(&affected);
    }

    pub(crate) fn clear(&self) {
        self.summaries.clear();
        self.users.lock().unwrap().clear()
    }

    pub(crate) fn expire_before(&self, cutoff: i64) {
        self.summaries.clear();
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
        for slot in std::mem::take(&mut *history.dirty.lock().unwrap()) {
            pages.remove(slot)
        }
        let from = q.previous / HOUR;
        let to = (q.to - 1) / HOUR;
        let recent = (now - LOOKBACK) / HOUR;
        let current = now / HOUR;
        // Skip the gap between an older custom period and the selector window.
        let ranges = [
            (from, to),
            (recent, current.min(from - 1)),
            (recent.max(to + 1), current),
        ];
        let required = |slot| detail(slot, q);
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
                let choices = required(first) == Detail::Choices;
                while slot <= end && !usable(slot) && (choices || slot - first < 12) {
                    slot += 1;
                }
                let loaded = read_range(db, user, first, slot, required, &mut visit).await?;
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

async fn read_range(
    db: &DbPool,
    user: &str,
    first: i64,
    until: i64,
    required: impl Fn(i64) -> Detail,
    visit: &mut impl FnMut(&Hour) -> Result<(), String>,
) -> Result<Vec<Hour>, String> {
    let detailed = required(first) != Detail::Choices;
    let scope = "FROM request_logs rl WHERE rl.user_id=$1 AND rl.created_at_unix_ms >= $2 AND rl.created_at_unix_ms < $3";
    let sql = if detailed {
        format!("SELECT rl.created_at_unix_ms AS at_ms,rl.model,{KEY} AS key_id,rl.status,
            rl.input_tokens,rl.output_tokens,rl.cache_read_tokens,rl.cache_creation_tokens,
            rl.charge_nano_usd,rl.billing_breakdown_json,{} AS session_id,({FINISHED}) AS finished {scope}",primary_session(db.is_sqlite()))
    } else {
        format!(
            "SELECT MAX(rl.created_at_unix_ms) AS at_ms,rl.model,{KEY} AS key_id
            {scope} GROUP BY rl.created_at_unix_ms/{HOUR},rl.model,rl.api_key_id"
        )
    };
    let mut hours: Vec<_> = (first..until)
        .map(|slot| Hour {
            detail: required(slot),
            ..Hour::default()
        })
        .collect();
    let snapshot = report_snapshot(db).await?;
    let mut rows = snapshot
        .stream_raw(db.stmt(
            &sql,
            vec![
                user.into(),
                (first * HOUR).into(),
                until.saturating_mul(HOUR).into(),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?;
    let mut buffered = 0;
    while let Some(row) = rows.try_next().await.map_err(|e| e.to_string())? {
        let at: i64 = col(&row, "at_ms")?;
        let hour = &mut hours[(at / HOUR - first) as usize];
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
    snapshot.commit().await.map_err(|e| e.to_string())?;
    for hour in &mut hours {
        hour.deliver(visit)?;
    }
    Ok(hours)
}
