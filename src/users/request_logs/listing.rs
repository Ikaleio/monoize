use super::*;

impl UserStore {
    pub(super) async fn load_routing_name_maps(
        &self,
    ) -> Result<(HashMap<String, String>, HashMap<String, String>), String> {
        let provider_rows = self
            .db
            .read()
            .query_all(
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
            .query_all(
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
        let mut from = String::from(" FROM request_logs rl WHERE ");
        let mut values = Vec::new();
        if let Some(user_id) = user_id {
            from.push_str("rl.user_id = $1");
            values.push(user_id.into());
        } else {
            from.push_str("1 = 1");
        }
        let mut idx = values.len() + 1;
        append_request_log_filters(&mut from, &mut values, &mut idx, postgres, view, filters)?;

        // Only the combined response needs a common snapshot for rows and totals.
        let txn = if view == RequestLogView::Full {
            Some(
                self.db
                    .read()
                    .begin_with_config(
                        postgres.then_some(IsolationLevel::RepeatableRead),
                        postgres.then_some(AccessMode::ReadOnly),
                    )
                    .await
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let totals = if view != RequestLogView::Page {
            let sql = request_log_list_aggregates_select(postgres) + &from;
            let stmt = self.db.stmt(&sql, values.clone());
            let row = match &txn {
                Some(txn) => txn.query_one(stmt).await,
                None => self.db.read().query_one(stmt).await,
            }
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "no request log aggregate row".to_string())?;
            Some(RequestLogTotals {
                total: row.try_get("", "cnt").map_err(|e| e.to_string())?,
                total_charge_nano_usd: decode_charge_aggregate(&row, postgres)?,
            })
        } else {
            None
        };

        let mut rows = Vec::new();
        if view != RequestLogView::Summary {
            let fetch = limit + i64::from(view == RequestLogView::Page);
            let page_stmt = |predicate: &str, params: Vec<SeaValue>, count: i64| {
                let sql = format!("SELECT rl.*{from}{predicate}");
                let mut args = values.clone();
                args.extend(params);
                let lookup = filters.exact.is_some_and(|f| {
                    f.session_id.is_some() || f.trace_id.is_some() || f.request_id.is_some()
                });
                let sql = enrich_request_log_page_sql(&sql, postgres, args.len() + 1, lookup);
                args.extend([count.into(), offset.into()]);
                self.db.stmt(&sql, args)
            };
            let stmt = match &cursor {
                Some(cursor) => {
                    let (predicate, params) = cursor.predicate(idx);
                    page_stmt(&predicate, params, fetch)
                }
                None => page_stmt("", vec![], fetch),
            };
            rows = match &txn {
                Some(txn) => txn.query_all(stmt).await,
                None => self.db.read().query_all(stmt).await,
            }
            .map_err(|e| e.to_string())?;

            // NULL timestamps sort last. An OR here would make deep pages scan from
            // the start of the index. Only cross into legacy rows at the boundary.
            let remaining = fetch - rows.len() as i64;
            if remaining > 0 && cursor.is_some_and(|c| c.ms.is_some()) {
                let stmt = page_stmt(" AND rl.created_at_unix_ms IS NULL", vec![], remaining);
                rows.extend(
                    self.db
                        .read()
                        .query_all(stmt)
                        .await
                        .map_err(|e| e.to_string())?,
                );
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

#[derive(serde::Serialize)]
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
                format!(
                    " AND rl.created_at_unix_ms IS NULL AND (rl.created_at, rl.id) < (${idx}, ${})",
                    idx + 1
                ),
                vec![created_at, id],
            ),
        }
    }
}
