mod history;
pub(crate) use history::UsageCache;

use super::{
    SeaValue, UserStore, charge_aggregate_columns, decode_charge_aggregate,
    request_log_row_value as col, row_optional_i64,
};
use futures_util::TryStreamExt;
use jiff::Timestamp;
use sea_orm::{ConnectionTrait, QueryResult, StreamTrait};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Dimension {
    Model,
    Key,
}

#[derive(Deserialize)]
pub(crate) struct Filter {
    field: Dimension,
    pub ids: Vec<String>,
    exclude: bool,
}

pub(crate) struct UsageQuery {
    pub from: i64,
    pub to: i64,
    pub previous: i64,
    pub boundaries: Vec<i64>,
    pub model: Option<String>,
    pub key: Option<String>,
    pub session: Option<String>,
    pub filter: Option<Filter>,
    pub failed: bool,
    pub page: u32,
}

impl UsageQuery {
    fn bucket(&self, at: i64) -> i64 {
        self.boundaries.partition_point(|&t| t <= at) as i64 - 1
    }
}

#[derive(Deserialize)]
struct TokenLine<'a> {
    usage_class: &'a str,
    charge_nano: &'a str,
}

#[derive(Deserialize)]
struct Breakdown<'a> {
    base_charge_nano: &'a str,
    #[serde(borrow)]
    token_line_items: Vec<TokenLine<'a>>,
}

fn fee_bucket(usage_class: &str) -> Option<usize> {
    match usage_class {
        "cache_read" => Some(0),
        "input_uncached" => Some(1),
        "cache_write" | "cache_write_1h" | "cache_write_30m" | "cache_write_12h" => Some(2),
        "output" | "reasoning_output" => Some(3),
        _ => None,
    }
}

fn allocate_charge(base: i128, charge: i128, mut parts: [i128; 5]) -> Option<[i128; 5]> {
    if base <= 0 {
        return None;
    }
    let (mut cumulative, mut paid) = (0i128, 0i128);
    for part in &mut parts[..4] {
        cumulative = cumulative.checked_add(*part)?;
        if cumulative > base {
            return None;
        }
        let next = if base == charge {
            cumulative
        } else {
            charge.checked_mul(cumulative)? / base
        };
        *part = next - paid;
        paid = next;
    }
    parts[4] = charge - paid;
    Some(parts)
}

// Token lines precede the channel and group multipliers. Allocate the actual
// settled charge by cumulative weights so rounding never changes the total.
fn split_charge(raw: &str, charge: i128) -> Option<[i128; 5]> {
    let breakdown: Breakdown<'_> = serde_json::from_str(raw).ok()?;
    let base = breakdown.base_charge_nano.parse::<i128>().ok()?;
    let mut parts = [0i128; 5];
    for line in breakdown.token_line_items {
        let Some(i) = fee_bucket(line.usage_class) else {
            continue;
        };
        let amount = line.charge_nano.parse::<i128>().ok()?;
        if amount < 0 {
            return None;
        }
        parts[i] = parts[i].checked_add(amount)?;
    }
    allocate_charge(base, charge, parts)
}

fn split_charge_value(raw: &serde_json::Value, charge: i128) -> Option<[i128; 5]> {
    let base = raw
        .get("base_charge_nano")?
        .as_str()?
        .parse::<i128>()
        .ok()?;
    let items = raw.get("token_line_items")?.as_array()?;
    let mut parts = [0i128; 5];
    for item in items {
        let usage_class = item.get("usage_class")?.as_str()?;
        let charge_raw = item.get("charge_nano")?.as_str()?;
        let Some(i) = fee_bucket(usage_class) else {
            continue;
        };
        let amount = charge_raw.parse::<i128>().ok()?;
        if amount < 0 {
            return None;
        }
        parts[i] = parts[i].checked_add(amount)?;
    }
    allocate_charge(base, charge, parts)
}

#[derive(Default, Serialize)]
pub(crate) struct Totals {
    calls: u64,
    errors: u64,
    input: u64,
    output: u64,
    read: u64,
    write: u64,
    #[serde(serialize_with = "serialize_costs")]
    fees: [i128; 5],
}

fn serialize_costs<S: serde::Serializer>(
    fees: &[i128; 5],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    fees.map(|fee| fee.to_string()).serialize(serializer)
}

impl Totals {
    fn record(&mut self, point: &history::Point) -> Result<(), String> {
        self.calls += point.calls;
        self.errors += point.errors;
        self.input += point.input;
        self.output += point.output;
        self.read += point.read;
        self.write += point.write;
        for (dst, amount) in self.fees.iter_mut().zip(point.fees) {
            *dst = dst.checked_add(amount).ok_or("Usage charge overflow")?;
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Bucket {
    bucket: i64,
    model: String,
    key: String,
    #[serde(flatten)]
    totals: Totals,
}

struct Session {
    first: i64,
    last: i64,
    calls: u64,
    cost: i128,
    models: BTreeMap<String, u64>,
}

#[derive(Serialize)]
struct RankedSession {
    id: String,
    key: String,
    model: String,
    first: i64,
    last: i64,
    calls: u64,
    cost: String,
}

#[derive(Serialize)]
pub(crate) struct HomeUsage {
    boundaries: Vec<i64>,
    has_any_request: bool,
    buckets: Vec<Bucket>,
    models: BTreeSet<String>,
    keys: BTreeMap<String, Option<String>>,
    sessions: Vec<RankedSession>,
}

fn charge(row: &QueryResult) -> Result<i128, String> {
    col::<Option<String>>(row, "charge_nano_usd")?
        .as_deref()
        .map(crate::users::currency::parse_nano_usd)
        .transpose()
        .map(|v| v.unwrap_or_default())
}

// Session hints are ordered by client specificity. A request with several
// hints contributes to just one session, within its own API key.
fn primary_session(sqlite: bool) -> &'static str {
    if sqlite {
        "json_extract(rl.session_ids_json, '$[0]')"
    } else {
        "rl.session_ids_json::jsonb ->> 0"
    }
}

const KEY: &str = "COALESCE(rl.api_key_id,'')";
const FINISHED: &str = "rl.status IN ('success','error','client_gone')";

fn scoped(
    user: &str,
    from: i64,
    to: i64,
    model: Option<&str>,
    key: Option<&str>,
) -> (String, Vec<SeaValue>) {
    let mut sql = format!(
        "FROM request_logs rl WHERE rl.user_id=$1 AND rl.created_at_unix_ms >= $2 AND rl.created_at_unix_ms < $3 AND {FINISHED}"
    );
    let mut args: Vec<SeaValue> = vec![user.into(), from.into(), to.into()];
    for (column, value) in [("rl.model", model), (KEY, key)] {
        if let Some(v) = value {
            args.push(v.into());
            sql.push_str(&format!(" AND {column}=${}", args.len()));
        }
    }
    (sql, args)
}

#[derive(Default)]
struct Summary {
    models: BTreeSet<String>,
    keys: BTreeMap<String, Option<String>>,
    buckets: HashMap<(i64, String, String), Totals>,
    sessions: HashMap<(String, String), Session>,
    many_sessions: bool,
}

impl Summary {
    fn add(&mut self, hour: &history::Hour, q: &UsageQuery, now: i64) -> Result<(), String> {
        for ((model, key), &latest) in &hour.choices {
            if (now - 30 * 24 * history::HOUR..now).contains(&latest)
                || (q.previous..q.to).contains(&latest)
            {
                self.models.insert(model.clone());
                self.keys.entry(key.clone()).or_default();
            }
        }
        let previous_end = q.previous + (q.to - q.from);
        for ((model, key, session), points) in &hour.streams {
            if points[0].at >= q.to || points[points.len() - 1].last < q.previous {
                continue;
            }
            let offset = |time| points.partition_point(|p| p.at < time);
            let prior = &points[offset(q.previous)..offset(previous_end)];
            let active = &points[offset(q.from)..offset(q.to)];
            if prior.is_empty() && active.is_empty() {
                continue;
            }
            self.models.insert(model.clone());
            self.keys.entry(key.clone()).or_default();
            if q.model.as_ref().is_some_and(|m| m != model)
                || q.key.as_ref().is_some_and(|k| k != key)
            {
                continue;
            }
            if !prior.is_empty() {
                let bucket = self
                    .buckets
                    .entry((-1, model.clone(), key.clone()))
                    .or_default();
                for point in prior {
                    bucket.record(point)?;
                }
            }
            let index = |p: &history::Point| q.bucket(p.at);
            for group in active.chunk_by(|a, b| index(a) == index(b)) {
                let bucket = self
                    .buckets
                    .entry((index(&group[0]), model.clone(), key.clone()))
                    .or_default();
                for point in group {
                    bucket.record(point)?;
                }
            }
            if let (Some(id), Some(first), Some(last)) = (session, active.first(), active.last()) {
                if self.many_sessions {
                    continue;
                }
                if self.sessions.len() >= 16_384 {
                    self.sessions = HashMap::new();
                    self.many_sessions = true;
                    continue;
                }
                let s = self
                    .sessions
                    .entry((key.clone(), id.clone()))
                    .or_insert_with(|| Session {
                        first: first.at,
                        last: last.last,
                        calls: 0,
                        cost: 0,
                        models: BTreeMap::new(),
                    });
                s.first = s.first.min(first.at);
                s.last = s.last.max(last.last);
                let count = active.iter().map(|p| p.calls).sum::<u64>();
                s.calls += count;
                *s.models.entry(model.clone()).or_default() += count;
                for point in active {
                    for fee in point.fees {
                        s.cost = s.cost.checked_add(fee).ok_or("Session charge overflow")?;
                    }
                }
            }
        }
        Ok(())
    }
}

type SessionEntry = ((String, String), Session);

fn rank_sessions(ranked: &mut Vec<SessionEntry>) {
    let compare = |a: &SessionEntry, b: &SessionEntry| {
        b.1.cost
            .cmp(&a.1.cost)
            .then(b.1.last.cmp(&a.1.last))
            .then(a.0.cmp(&b.0))
    };
    if ranked.len() > 20 {
        ranked.select_nth_unstable_by(20, compare);
        ranked.truncate(20);
    }
    ranked.sort_unstable_by(compare);
}

impl UserStore {
    pub(crate) async fn warm_home_usage(&self) -> Result<(), String> {
        let now = Timestamp::now();
        let accounts = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                "SELECT user_id FROM sessions WHERE expires_at > $1 GROUP BY user_id ORDER BY MAX(created_at) DESC LIMIT 8",
                vec![crate::timestamps::rfc3339(now).into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let to = now.as_millisecond();
        let period = UsageQuery {
            from: to - 24 * history::HOUR,
            previous: to - 48 * history::HOUR,
            to,
            boundaries: vec![to - 24 * history::HOUR, to],
            model: None,
            key: None,
            filter: None,
            session: None,
            failed: false,
            page: 0,
        };
        for account in accounts {
            let user = col::<String>(&account, "user_id")?;
            self.db
                .usage
                .visit(&self.db, &user, &period, to, |_| Ok(()))
                .await?;
        }
        tracing::debug!("personal usage cache ready");
        Ok(())
    }

    // A high-cardinality account may have a distinct session for every call.
    // Stream ordered groups and retain only the best completed sessions.
    async fn rank_many_sessions(
        &self,
        user: &str,
        q: &UsageQuery,
    ) -> Result<Vec<SessionEntry>, String> {
        let (scope, args) = scoped(user, q.from, q.to, q.model.as_deref(), q.key.as_deref());
        let session = primary_session(self.db.is_sqlite());
        let sql = format!(
            "SELECT {KEY} AS key_id, {session} AS session_id, rl.model, COUNT(*) AS calls, \
             MIN(rl.created_at_unix_ms) AS first_ms, MAX(rl.created_at_unix_ms) AS last_ms, {} \
             {scope} AND ({session}) IS NOT NULL GROUP BY 1,2,3 ORDER BY 1,2",
            charge_aggregate_columns(self.db.is_postgres())
        );
        let mut rows = self
            .db
            .read()
            .stream_raw(self.db.stmt(&sql, args))
            .await
            .map_err(|e| e.to_string())?;
        let mut ranked: Vec<SessionEntry> = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(|e| e.to_string())? {
            let key = (col(&row, "key_id")?, col(&row, "session_id")?);
            let first = col(&row, "first_ms")?;
            let last = col(&row, "last_ms")?;
            if ranked.last().is_none_or(|(prev, _)| prev != &key) {
                if ranked.len() >= 40 {
                    rank_sessions(&mut ranked);
                }
                ranked.push((
                    key,
                    Session {
                        first,
                        last,
                        calls: 0,
                        cost: 0,
                        models: BTreeMap::new(),
                    },
                ));
            }
            let s = &mut ranked.last_mut().unwrap().1;
            s.first = s.first.min(first);
            s.last = s.last.max(last);
            let count = col::<i64>(&row, "calls")? as u64;
            s.calls += count;
            s.models.insert(col(&row, "model")?, count);
            let cost = decode_charge_aggregate(&row, self.db.is_postgres())?
                .parse::<i128>()
                .map_err(|_| "Session charge overflow")?;
            s.cost = s.cost.checked_add(cost).ok_or("Session charge overflow")?;
        }
        drop(rows);
        Ok(ranked)
    }

    pub(crate) async fn try_home_usage_cached(
        &self,
        user: &str,
        q: &UsageQuery,
    ) -> Result<Option<HomeUsage>, String> {
        let now = Timestamp::now().as_millisecond();
        let mut summary = Summary::default();
        if !self
            .db
            .usage
            .try_visit_cached(user, q, now, |hour| summary.add(hour, q, now))
            .await?
            || summary.many_sessions
        {
            return Ok(None);
        }
        self.finish_home_usage(user, q, summary).await.map(Some)
    }

    pub(crate) async fn home_usage(&self, user: &str, q: &UsageQuery) -> Result<HomeUsage, String> {
        let now = Timestamp::now().as_millisecond();
        let mut summary = Summary::default();
        self.db
            .usage
            .visit(&self.db, user, q, now, |hour| summary.add(hour, q, now))
            .await?;
        self.finish_home_usage(user, q, summary).await
    }

    async fn finish_home_usage(
        &self,
        user: &str,
        q: &UsageQuery,
        summary: Summary,
    ) -> Result<HomeUsage, String> {
        let Summary {
            buckets: totals,
            sessions,
            many_sessions,
            mut keys,
            models,
        } = summary;
        // Names can change independently of the ledger. Never cache a key's label with its usage.
        if !keys.is_empty() {
            let sql = "SELECT id, name FROM api_keys WHERE user_id=$1";
            for row in self
                .db
                .read()
                .query_all_raw(self.db.stmt(sql, vec![user.into()]))
                .await
                .map_err(|e| e.to_string())?
            {
                if let Some(name) = keys.get_mut(&col::<String>(&row, "id")?) {
                    *name = col(&row, "name")?;
                }
            }
        }
        let has_any_request = !models.is_empty() || self.user_has_request_logs(user).await?;
        let buckets = totals
            .into_iter()
            .map(|((bucket, model, key), totals)| Bucket {
                bucket,
                model,
                key,
                totals,
            })
            .collect();
        let mut ranked = if many_sessions {
            self.rank_many_sessions(user, q).await?
        } else {
            sessions.into_iter().collect()
        };
        rank_sessions(&mut ranked);
        let sessions = ranked
            .into_iter()
            .map(|((key, id), s)| RankedSession {
                id,
                key,
                model: s
                    .models
                    .into_iter()
                    .max_by_key(|(_, count)| *count)
                    .unwrap()
                    .0,
                first: s.first,
                last: s.last,
                calls: s.calls,
                cost: s.cost.to_string(),
            })
            .collect();
        Ok(HomeUsage {
            boundaries: q.boundaries.clone(),
            has_any_request,
            models,
            keys,
            buckets,
            sessions,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Sample {
    id: String,
    request_id: Option<String>,
    at: i64,
    model: String,
    key: String,
    session: Option<String>,
    status: String,
    input: Option<i64>,
    output: Option<i64>,
    read: Option<i64>,
    ttfb: Option<i64>,
    ttft: Option<i64>,
    duration: Option<i64>,
    effort: Option<String>,
    cost: Option<String>,
}

fn sample(row: &QueryResult) -> Result<Sample, String> {
    Ok(Sample {
        id: col(row, "id")?,
        request_id: col(row, "request_id")?,
        at: col(row, "created_at_unix_ms")?,
        model: col(row, "model")?,
        key: col(row, "key_id")?,
        session: col(row, "session_id")?,
        status: col(row, "status")?,
        input: row_optional_i64(row, "input_tokens")?,
        output: row_optional_i64(row, "output_tokens")?,
        read: row_optional_i64(row, "cache_read_tokens")?,
        ttfb: row_optional_i64(row, "ttfb_ms")?,
        ttft: row_optional_i64(row, "ttft_ms")?,
        duration: row_optional_i64(row, "duration_ms")?,
        effort: col(row, "reasoning_effort")?,
        cost: col(row, "charge_nano_usd")?,
    })
}

fn request_columns(sqlite: bool) -> String {
    format!(
        "SELECT rl.id,rl.request_id,rl.created_at_unix_ms,rl.model,{KEY} AS key_id,{} AS session_id,rl.status,rl.input_tokens,rl.output_tokens,rl.cache_read_tokens,rl.ttfb_ms,rl.ttft_ms,rl.duration_ms,rl.reasoning_effort,rl.charge_nano_usd",
        primary_session(sqlite)
    )
}

#[derive(Serialize)]
pub(crate) struct RequestPage {
    calls: i64,
    errors: i64,
    cost: String,
    rows: Vec<Sample>,
    series: Vec<SessionPoint>,
}

#[derive(Serialize)]
struct SessionPoint {
    ordinal: i64,
    at: i64,
    cumulative: String,
    input: Option<i64>,
    read: Option<i64>,
    ttfb: Option<i64>,
    ttft: Option<i64>,
}

impl UserStore {
    pub(crate) async fn home_recent(
        &self,
        user: &str,
        from: i64,
        to: i64,
        model: &str,
        key: Option<&str>,
    ) -> Result<Vec<Sample>, String> {
        let (scope, args) = scoped(user, from, to, Some(model), key);
        let sql = format!(
            "{} {scope} AND rl.is_stream=1 AND rl.status='success' ORDER BY rl.created_at_unix_ms DESC NULLS LAST, rl.id DESC LIMIT 200",
            request_columns(self.db.is_sqlite())
        );
        self.db
            .read()
            .query_all_raw(self.db.stmt(&sql, args))
            .await
            .map_err(|e| e.to_string())?
            .iter()
            .map(sample)
            .collect()
    }

    pub(crate) async fn home_requests(
        &self,
        user: &str,
        q: &UsageQuery,
    ) -> Result<RequestPage, String> {
        let sqlite = self.db.is_sqlite();
        let (mut scope, mut args) =
            scoped(user, q.from, q.to, q.model.as_deref(), q.key.as_deref());
        if let Some(session) = &q.session {
            args.push(session.as_str().into());
            let n = args.len();
            if sqlite {
                scope.push_str(&format!(
                    " AND rl.id IN (SELECT log_id FROM request_log_sessions WHERE session_id=${n})"
                ));
            } else {
                scope.push_str(&format!(" AND rl.session_ids_json IS NOT NULL AND rl.session_ids_json::jsonb @> jsonb_build_array(${n}::text)"));
            }
            scope.push_str(&format!(" AND ({})=${n}", primary_session(sqlite)));
        }
        if let Some(f) = &q.filter {
            let column = match f.field {
                Dimension::Model => "rl.model",
                Dimension::Key => KEY,
            };
            let op = if f.exclude { "NOT IN" } else { "IN" };
            let ids = f
                .ids
                .iter()
                .map(|v| {
                    args.push(v.as_str().into());
                    format!("${}", args.len())
                })
                .collect::<Vec<_>>()
                .join(",");
            scope.push_str(&format!(" AND {column} {op} ({ids})"));
        }
        if q.failed {
            scope.push_str(" AND rl.status<>'success'");
        }
        let summary = format!(
            "SELECT COUNT(*) AS calls,COUNT(CASE WHEN rl.status<>'success' THEN 1 END) AS errors,{} {scope}",
            charge_aggregate_columns(!sqlite)
        );
        let db = self.db.read_snapshot().await?;
        let info = db
            .query_one_raw(self.db.stmt(&summary, args.clone()))
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Missing request summary")?;
        let calls: i64 = col(&info, "calls")?;
        let errors = col(&info, "errors")?;
        let cost = decode_charge_aggregate(&info, !sqlite)?;
        let mut series = Vec::new();
        let offset = i64::from(q.page) * 12;
        if offset >= calls {
            db.commit().await.map_err(|e| e.to_string())?;
            return Ok(RequestPage {
                calls,
                errors,
                cost,
                rows: Vec::new(),
                series,
            });
        }
        if q.session.is_some() && q.page == 0 {
            let sql = format!(
                "SELECT rl.created_at_unix_ms,rl.input_tokens,rl.cache_read_tokens,rl.ttfb_ms,rl.ttft_ms,rl.charge_nano_usd {scope} ORDER BY rl.created_at_unix_ms,rl.id"
            );
            let mut rows = db
                .stream_raw(self.db.stmt(&sql, args.clone()))
                .await
                .map_err(|e| e.to_string())?;
            let mut cumulative = 0i128;
            let mut ordinal = 0i64;
            let stride = (calls + 119) / 120;
            while let Some(row) = rows.try_next().await.map_err(|e| e.to_string())? {
                ordinal += 1;
                cumulative = cumulative
                    .checked_add(charge(&row)?)
                    .ok_or("Session charge overflow")?;
                if ordinal == 1 || ordinal % stride == 0 || ordinal == calls {
                    series.push(SessionPoint {
                        ordinal,
                        at: col(&row, "created_at_unix_ms")?,
                        cumulative: cumulative.to_string(),
                        input: row_optional_i64(&row, "input_tokens")?,
                        read: row_optional_i64(&row, "cache_read_tokens")?,
                        ttfb: row_optional_i64(&row, "ttfb_ms")?,
                        ttft: row_optional_i64(&row, "ttft_ms")?,
                    });
                }
            }
        }
        args.push(offset.into());
        let sql = format!(
            "{} {scope} ORDER BY rl.created_at_unix_ms DESC NULLS LAST,rl.id DESC LIMIT 12 OFFSET ${}",
            request_columns(sqlite),
            args.len()
        );
        let rows = db
            .query_all_raw(self.db.stmt(&sql, args))
            .await
            .map_err(|e| e.to_string())?;
        db.commit().await.map_err(|e| e.to_string())?;
        let rows = rows.iter().map(sample).collect::<Result<_, _>>()?;
        Ok(RequestPage {
            calls,
            errors,
            cost,
            rows,
            series,
        })
    }
}
