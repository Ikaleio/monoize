use super::*;
use crate::db::DbPool;
use crate::error::AppResult;
use sea_orm::DatabaseTransaction;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use tokio::sync::OnceCell;

/// Keep parallel workers available to foreground traffic. SET LOCAL must run
/// on the same transaction as the report, never on a pooled session directly.
pub(super) async fn report_snapshot(db: &DbPool) -> Result<DatabaseTransaction, String> {
    let postgres = db.is_postgres();
    let txn = db
        .read()
        .begin_with_config(
            postgres.then_some(IsolationLevel::RepeatableRead),
            postgres.then_some(AccessMode::ReadOnly),
        )
        .await
        .map_err(|e| e.to_string())?;
    if postgres {
        txn.execute_unprepared("SET LOCAL max_parallel_workers_per_gather = 0")
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(txn)
}

// Compare the normalized predicates and their actual typed binds, including
// the effective user scope. Pagination metadata is not part of the aggregate.
#[derive(PartialEq)]
struct Predicates {
    scope_user_id: Option<String>,
    from: String,
    values: Vec<SeaValue>,
    time: search::TimeBounds,
}

type SummaryResult = OnceCell<(Instant, AppResult<RequestLogTotals>)>;
pub(crate) struct SummaryFlight(Arc<SummaryResult>);

impl SummaryFlight {
    pub(crate) async fn run(
        self,
        limit: i64,
        load: impl Future<Output = AppResult<RequestLogList>>,
    ) -> AppResult<RequestLogList> {
        // Only the initializer takes a report permit. A dropped initializer
        // lets another waiter take over; a failure wakes all current waiters.
        let (_, result) = self
            .0
            .get_or_init(|| async {
                let totals = load
                    .await
                    .map(|logs| logs.totals.expect("summary includes totals"));
                (Instant::now(), totals)
            })
            .await;
        Ok(RequestLogList {
            data: Vec::new(),
            totals: Some(result.clone()?),
            limit,
            offset: 0,
            next_cursor: None,
        })
    }
}

#[derive(Default)]
pub(super) struct SummaryCache(Mutex<VecDeque<(Predicates, Arc<SummaryResult>)>>);

impl std::fmt::Debug for SummaryCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SummaryCache")
    }
}

impl SummaryCache {
    pub(super) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub(super) fn invalidate_users(&self, users: &std::collections::HashSet<&str>) {
        if users.is_empty() {
            return;
        }
        let mut entries = self.0.lock().unwrap();
        entries.retain(|(predicates, cell)| {
            if !cell.initialized() {
                return true;
            }
            predicates
                .scope_user_id
                .as_deref()
                .is_some_and(|scope| !users.contains(scope))
        });
    }

    fn flight(&self, key: Predicates) -> Option<SummaryFlight> {
        const CAPACITY: usize = 64;
        const TTL: StdDuration = StdDuration::from_secs(5);
        let mut entries = self.0.lock().unwrap();
        entries.retain(|(_, cell)| match cell.get() {
            Some((at, result)) => result.is_ok() && at.elapsed() < TTL,
            None => Arc::strong_count(cell) > 1,
        });
        if let Some((_, cell)) = entries.iter().find(|(k, _)| *k == key) {
            return Some(SummaryFlight(cell.clone()));
        }
        if entries.len() == CAPACITY {
            // Never evict a running scan and allow a duplicate to start.
            let oldest = entries.iter().position(|(_, cell)| cell.initialized())?;
            entries.remove(oldest);
        }
        let cell = Arc::new(OnceCell::new());
        entries.push_back((key, cell.clone()));
        Some(SummaryFlight(cell))
    }
}

// Keep the full signed i128 domain. SQLite SUM must see bounded base-1e9
// limbs, not a cast of the entire charge or a floating-point accumulator.
pub(super) fn charge_aggregate_columns(postgres: bool) -> String {
    let charge = "rl.charge_nano_usd";
    let digits = "(CASE WHEN SUBSTR(rl.charge_nano_usd, 1, 1) = '-' THEN SUBSTR(rl.charge_nano_usd, 2) ELSE rl.charge_nano_usd END)";
    let in_range = format!(
        "(LENGTH({digits}) < 39 OR (LENGTH({digits}) = 39 AND ((SUBSTR({charge}, 1, 1) = '-' AND {digits} <= '170141183460469231731687303715884105728') OR (SUBSTR({charge}, 1, 1) <> '-' AND {digits} <= '170141183460469231731687303715884105727'))))"
    );
    if postgres {
        let valid = "rl.charge_nano_usd ~ '^-?(0|[1-9][0-9]*)$'";
        // SUM(bigint) accumulates short positive values exactly without a
        // per-row regex or decimal parse. Keep the signed i128 path for long
        // and negative charges. Invalid/zero strings contribute nothing.
        return format!(
            "(COALESCE(SUM(CASE WHEN LTRIM({charge}, '0123456789') = '' THEN {charge}::bigint END) \
               FILTER (WHERE OCTET_LENGTH({charge}) <= 18 AND ASCII({charge}) BETWEEN 49 AND 57), 0) + \
              COALESCE(SUM(CASE WHEN {valid} AND (LENGTH({charge}) < 39 OR {in_range}) THEN {charge}::numeric END) \
               FILTER (WHERE OCTET_LENGTH({charge}) > 18 OR ASCII({charge}) = 45), 0))::TEXT AS total_charge_nano_usd, \
             COUNT(*) FILTER (WHERE LENGTH({charge}) >= 39 AND {valid} AND NOT {in_range}) AS out_of_range_count"
        );
    }

    // Most charges fit in one limb. Skip higher limbs entirely, and validate
    // short integers by round trip instead of padding and slicing each value.
    let valid =
        format!("(SUBSTR({digits}, 1, 1) BETWEEN '1' AND '9' AND {digits} NOT GLOB '*[^0-9]*')");
    let sign = "(CASE WHEN SUBSTR(rl.charge_nano_usd, 1, 1) = '-' THEN -1 ELSE 1 END)";
    let mut select = String::new();
    for limb in 0..5 {
        let offset = limb * 9;
        let start = -offset - 9;
        let short = if limb < 2 {
            let component = if limb == 0 {
                "CAST(rl.charge_nano_usd AS INTEGER) % 1000000000"
            } else {
                "CAST(rl.charge_nano_usd AS INTEGER) / 1000000000"
            };
            format!(
                "WHEN LENGTH({charge}) <= 18 THEN CASE WHEN CAST(CAST({charge} AS INTEGER) AS TEXT) = {charge} THEN {component} END "
            )
        } else {
            String::new()
        };
        select.push_str(&format!(
            "COALESCE(SUM(CASE {short}WHEN {valid} AND {in_range} THEN {sign} * CAST(SUBSTR('000000000000000000000000000000000000000000000' || {digits}, {start}, 9) AS INTEGER) END) \
             FILTER (WHERE LENGTH({charge}) > {offset}), 0) AS charge_limb_{limb}, "
        ));
    }
    select.push_str(&format!(
        "COUNT(*) FILTER (WHERE LENGTH({charge}) >= 39 AND {valid} AND NOT {in_range}) AS out_of_range_count"
    ));
    select
}

impl UserStore {
    pub(super) async fn load_routing_name_maps(
        &self,
    ) -> Result<(HashMap<String, String>, HashMap<String, String>), String> {
        let provider_rows = self
            .db
            .read()
            .query_all_raw(
                self.db
                    .stmt("SELECT id, name FROM monoize_providers", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
        let mut provider_names = HashMap::new();
        for row in provider_rows {
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            let name: String = row.try_get("", "name").map_err(|e| e.to_string())?;
            if !name.trim().is_empty() {
                provider_names.insert(id, name);
            }
        }
        let channel_rows = self
            .db
            .read()
            .query_all_raw(
                self.db
                    .stmt("SELECT id, name FROM monoize_channels", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
        let mut channel_names = HashMap::new();
        for row in channel_rows {
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            let name: String = row.try_get("", "name").map_err(|e| e.to_string())?;
            if !name.trim().is_empty() {
                channel_names.insert(id, name);
            }
        }
        Ok((provider_names, channel_names))
    }

    pub(super) async fn enrich_request_log_tried_provider_names(
        &self,
        logs: &mut [RequestLogRow],
    ) -> Result<(), String> {
        let needs_enrichment = logs
            .iter()
            .any(|log| tried_providers_need_name_enrichment(log.tried_providers.as_ref()));
        if !needs_enrichment {
            return Ok(());
        }
        let (provider_names, channel_names) = self.load_routing_name_maps().await?;
        for log in logs {
            enrich_tried_providers_names(&mut log.tried_providers, &provider_names, &channel_names);
        }
        Ok(())
    }

    fn request_log_predicates(
        &self,
        user_id: Option<&str>,
        filters: RequestLogFilters<'_>,
        view: RequestLogView,
    ) -> Result<Predicates, String> {
        let postgres = self.db.is_postgres();
        let mut from = String::from(" FROM request_logs rl WHERE ");
        let mut values = Vec::new();
        if let Some(user_id) = user_id {
            from.push_str("rl.user_id = $1");
            values.push(user_id.into());
        } else {
            from.push_str("1 = 1");
        }
        search::append_request_log_filters(&mut from, &mut values, postgres, view, filters)?;
        let time = search::TimeBounds::parse(filters)?;
        Ok(Predicates {
            scope_user_id: user_id.map(str::to_owned),
            from,
            values,
            time,
        })
    }

    pub(crate) fn summary_flight(
        &self,
        user_id: Option<&str>,
        filters: RequestLogFilters<'_>,
    ) -> Result<Option<SummaryFlight>, String> {
        let key = self.request_log_predicates(user_id, filters, RequestLogView::Summary)?;
        Ok(self.db.usage.summaries.flight(key))
    }

    async fn query_request_log_totals(
        &self,
        predicates: &Predicates,
        txn: Option<&sea_orm::DatabaseTransaction>,
    ) -> Result<(RequestLogTotals, Option<i64>), String> {
        let postgres = self.db.is_postgres();
        let mut sql = request_log_list_aggregates_select(postgres);
        let mut args = predicates.values.clone();
        if predicates.time.filtered() {
            // Keep each range sargable, including legacy text-only dates. The
            // two arms are disjoint, so the aggregate sees each row once.
            sql.push_str(", COUNT(rl.created_at_unix_ms) AS modern_count FROM (");
            sql.push_str("SELECT rl.charge_nano_usd, rl.created_at_unix_ms");
            sql.push_str(&predicates.from);
            predicates.time.append(&mut sql, &mut args, false);
            sql.push_str(" UNION ALL SELECT rl.charge_nano_usd, rl.created_at_unix_ms");
            sql.push_str(&predicates.from);
            predicates.time.append(&mut sql, &mut args, true);
            sql.push_str(") rl");
        } else {
            sql.push_str(&predicates.from);
        }
        let stmt = self.db.stmt(&sql, args);
        let row = match txn {
            Some(txn) => txn.query_one_raw(stmt).await,
            None => self.db.read().query_one_raw(stmt).await,
        }
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no request log aggregate row".to_string())?;
        let modern_count = predicates
            .time
            .filtered()
            .then(|| request_log_row_value::<i64>(&row, "modern_count"))
            .transpose()?;
        let totals = RequestLogTotals {
            total: row.try_get("", "cnt").map_err(|e| e.to_string())?,
            total_charge_nano_usd: decode_charge_aggregate(&row, postgres)?,
        };
        Ok((totals, modern_count))
    }

    fn build_request_log_page_stmt(
        &self,
        predicates: &Predicates,
        filters: RequestLogFilters<'_>,
        page: PageSlice<'_>,
    ) -> sea_orm::Statement {
        let postgres = self.db.is_postgres();
        let mut source = predicates.from.clone();
        let mut args = predicates.values.clone();
        predicates.time.append(&mut source, &mut args, page.legacy);
        if let Some(cursor) = page.cursor {
            let (predicate, params) = cursor.predicate(args.len() + 1);
            source.push_str(&predicate);
            args.extend(params);
        }
        let lookup = filters.exact.is_some_and(|f| {
            f.session_id.is_some() || f.trace_id.is_some() || f.request_id.is_some()
        });
        // OFFSET and selective lookups can inspect a large number of rows.
        // Sort/skip keys only, before fetching JSON and error details.
        let narrow = page.skip > 0
            || lookup
            || (!postgres && (filters.search.is_some() || filters.model.is_some()));
        let sql = if narrow {
            let ms = if postgres && lookup {
                "(rl.created_at_unix_ms + 0)"
            } else {
                "rl.created_at_unix_ms"
            };
            let n = args.len() + 1;
            args.extend([page.count.into(), page.skip.into()]);
            format!(
                "SELECT rl.* FROM request_logs rl WHERE rl.id IN (\
                 SELECT rl.id{source} ORDER BY {ms} DESC NULLS LAST, rl.created_at DESC, rl.id DESC \
                 LIMIT ${n} OFFSET ${})",
                n + 1
            )
        } else {
            format!("SELECT rl.*{source}")
        };
        let sql = enrich_request_log_page_sql(&sql, postgres, args.len() + 1, narrow);
        args.extend([page.count.into(), 0i64.into()]);
        self.db.stmt(&sql, args)
    }

    pub(crate) async fn list_request_logs(
        &self,
        user_id: Option<&str>,
        filters: RequestLogFilters<'_>,
        limit: i64,
        offset: i64,
        view: RequestLogView,
        cursor: Option<RequestLogCursor>,
    ) -> Result<RequestLogList, String> {
        let postgres = self.db.is_postgres();
        let predicates = self.request_log_predicates(user_id, filters, view)?;
        let txn = if view == RequestLogView::Full || (postgres && view == RequestLogView::Summary) {
            Some(report_snapshot(&self.db).await?)
        } else {
            None
        };
        let (totals, modern_count) = if view != RequestLogView::Page {
            let (totals, modern) = self
                .query_request_log_totals(&predicates, txn.as_ref())
                .await?;
            (Some(totals), modern)
        } else {
            (None, None)
        };

        let mut rows = Vec::new();
        if view != RequestLogView::Summary && totals.as_ref().is_none_or(|t| offset < t.total) {
            let fetch = limit + i64::from(view == RequestLogView::Page);
            let run_page = |stmt| async {
                match &txn {
                    Some(txn) => txn.query_all_raw(stmt).await,
                    None => self.db.read().query_all_raw(stmt).await,
                }
                .map_err(|e| e.to_string())
            };
            let legacy = cursor.as_ref().is_some_and(|c| c.ms.is_none())
                || modern_count.is_some_and(|n| offset >= n);
            let skip = if legacy {
                offset - modern_count.unwrap_or(0)
            } else {
                offset
            };
            let first = self.build_request_log_page_stmt(
                &predicates,
                filters,
                PageSlice {
                    legacy,
                    cursor: cursor.as_ref(),
                    count: fetch,
                    skip,
                },
            );
            rows = run_page(first).await?;

            // NULL timestamps sort last. An unfiltered first page already includes them.
            let remaining = fetch - rows.len() as i64;
            if remaining > 0
                && !legacy
                && (predicates.time.filtered() || cursor.is_some())
                && totals
                    .as_ref()
                    .is_none_or(|t| t.total - offset > rows.len() as i64)
            {
                let tail = self.build_request_log_page_stmt(
                    &predicates,
                    filters,
                    PageSlice {
                        legacy: true,
                        cursor: None,
                        count: remaining,
                        skip: 0,
                    },
                );
                rows.extend(run_page(tail).await?);
            }
        }
        if let Some(txn) = txn {
            txn.commit().await.map_err(|e| e.to_string())?;
        }
        let next_cursor = if rows.len() > limit as usize {
            rows.pop();
            rows.last().map(RequestLogCursor::encode).transpose()?
        } else {
            None
        };
        let mut data = rows
            .iter()
            .map(row_to_request_log)
            .collect::<Result<Vec<_>, _>>()?;
        self.enrich_request_log_tried_provider_names(&mut data)
            .await?;
        Ok(RequestLogList {
            data,
            totals,
            limit,
            offset,
            next_cursor,
        })
    }
}

struct PageSlice<'a> {
    legacy: bool,
    cursor: Option<&'a RequestLogCursor>,
    count: i64,
    skip: i64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestLogView {
    #[default]
    Full,
    Page,
    Summary,
}

#[derive(serde::Serialize)]
pub(crate) struct RequestLogList {
    pub data: Vec<RequestLogRow>,
    #[serde(flatten)]
    totals: Option<RequestLogTotals>,
    limit: i64,
    offset: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(Clone, serde::Serialize)]
struct RequestLogTotals {
    total: i64,
    total_charge_nano_usd: String,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct RequestLogCursor {
    ms: Option<i64>,
    created_at: String,
    id: String,
}

impl RequestLogCursor {
    fn encode(row: &sea_orm::QueryResult) -> Result<String, String> {
        let cursor = Self {
            ms: row_optional_i64(row, "created_at_unix_ms")?,
            created_at: request_log_row_value(row, "created_at")?,
            id: request_log_row_value(row, "id")?,
        };
        serde_json::to_string(&cursor).map_err(|e| e.to_string())
    }

    fn predicate(&self, idx: usize) -> (String, Vec<SeaValue>) {
        let created_at = self.created_at.clone().into();
        let id = self.id.clone().into();
        match self.ms {
            Some(ms) => (
                format!(
                    " AND (rl.created_at_unix_ms, rl.created_at, rl.id) < (${idx}, ${}, ${})",
                    idx + 1,
                    idx + 2
                ),
                vec![ms.into(), created_at, id],
            ),
            None => (
                format!(" AND (rl.created_at, rl.id) < (${idx}, ${})", idx + 1),
                vec![created_at, id],
            ),
        }
    }
}
