use super::*;
use listing::report_snapshot;
use sea_orm::DatabaseTransaction;

impl UserStore {
    pub async fn get_dashboard_analytics(
        &self,
        user_id: Option<&str>,
        time_from: &str,
        time_to: &str,
        today_start: &str,
        bucket_count: i64,
    ) -> Result<DashboardAnalyticsRaw, String> {
        let is_sqlite = self.db.is_sqlite();
        let time_from_unix_ms = crate::timestamps::parse(time_from)
            .map_err(|e| e.to_string())?
            .as_millisecond();
        let time_to_unix_ms = crate::timestamps::parse(time_to)
            .map_err(|e| e.to_string())?
            .as_millisecond();
        let range_ms = time_to_unix_ms
            .checked_sub(time_from_unix_ms)
            .ok_or_else(|| "analytics time range overflow".to_string())?;
        if range_ms <= 0 || bucket_count <= 0 {
            return Err("analytics time range and bucket count must be positive".to_string());
        }

        let snapshot = report_snapshot(&self.db).await?;
        let model_buckets = self
            .load_analytics_model_buckets(
                &snapshot,
                user_id,
                time_from_unix_ms,
                time_to_unix_ms,
                bucket_count,
                range_ms,
            )
            .await?;

        let provider_buckets = self
            .load_analytics_provider_buckets(
                &snapshot,
                user_id,
                time_from_unix_ms,
                time_to_unix_ms,
                bucket_count,
                range_ms,
            )
            .await?;

        let (total_cost_nano_usd, total_calls) = model_buckets.iter().try_fold(
            (0i128, 0i64),
            |(cost, calls), row| -> Result<(i128, i64), String> {
                Ok((
                    cost.checked_add(row.cost_nano)
                        .ok_or_else(|| "analytics cost aggregate overflow".to_string())?,
                    calls
                        .checked_add(row.call_count)
                        .ok_or_else(|| "analytics call count overflow".to_string())?,
                ))
            },
        )?;

        let mut today_sql = format!(
            "{}, COUNT(*) AS call_count FROM request_logs rl WHERE rl.created_at_unix_ms >= $1 AND rl.created_at_unix_ms IS NOT NULL",
            charge_aggregate_select(!is_sqlite)
        );
        let today_start_unix_ms = crate::timestamps::parse(today_start)
            .map_err(|e| e.to_string())?
            .as_millisecond();
        let mut today_values: Vec<SeaValue> = vec![today_start_unix_ms.into()];

        if let Some(uid) = user_id {
            today_sql.push_str(" AND rl.user_id = $2");
            today_values.push(uid.into());
        }
        let today_row = snapshot
            .query_one_raw(self.db.stmt(&today_sql, today_values))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "no today analytics aggregate row".to_string())?;
        snapshot.commit().await.map_err(|e| e.to_string())?;
        let today_calls: i64 = today_row
            .try_get("", "call_count")
            .map_err(|e| e.to_string())?;
        let today_cost_nano_usd = decode_charge_aggregate(&today_row, !is_sqlite)?
            .parse::<i128>()
            .map_err(|_| "request log charge is outside the signed i128 domain".to_string())?;

        Ok(DashboardAnalyticsRaw {
            model_buckets,
            provider_buckets,
            total_cost_nano_usd,
            total_calls,
            today_cost_nano_usd,
            today_calls,
        })
    }

    /// Whether any retained request log row belongs to this user (DH-10).
    pub async fn user_has_request_logs(&self, user_id: &str) -> Result<bool, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT 1 AS present FROM request_logs rl WHERE rl.user_id = $1 LIMIT 1",
                vec![user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.is_some())
    }

    /// Single-pass global 24h performance aggregates for all configured
    /// providers and models over `[time_from_unix_ms, time_to_unix_ms)`.
    pub async fn get_performance_dashboard_cells(
        &self,
        time_from_unix_ms: i64,
        time_to_unix_ms: i64,
        brick_count: i64,
        provider_ids: &[String],
        model_ids: &[String],
    ) -> Result<Vec<crate::users::PerformanceCellRow>, String> {
        if brick_count <= 0 || time_to_unix_ms <= time_from_unix_ms {
            return Err("performance window and brick count must be positive".to_string());
        }
        if provider_ids.is_empty() && model_ids.is_empty() {
            return Ok(Vec::new());
        }
        let range_ms = time_to_unix_ms
            .checked_sub(time_from_unix_ms)
            .ok_or_else(|| "performance time range overflow".to_string())?;
        let (sql, values) = build_performance_cells_query(
            self.db.is_sqlite(),
            time_from_unix_ms,
            time_to_unix_ms,
            brick_count,
            range_ms,
            provider_ids,
            model_ids,
        );

        let snapshot = report_snapshot(&self.db).await?;
        let rows = snapshot
            .query_all_raw(self.db.stmt(&sql, values))
            .await
            .map_err(|e| e.to_string())?;
        snapshot.commit().await.map_err(|e| e.to_string())?;

        rows.into_iter()
            .map(|row| decode_performance_cell_row(&row, brick_count))
            .collect()
    }

    async fn load_analytics_model_buckets(
        &self,
        snapshot: &DatabaseTransaction,
        user_id: Option<&str>,
        time_from_unix_ms: i64,
        time_to_unix_ms: i64,
        bucket_count: i64,
        range_ms: i64,
    ) -> Result<Vec<AnalyticsModelBucketRow>, String> {
        let is_sqlite = self.db.is_sqlite();
        let model_sql = analytics_model_bucket_sql(is_sqlite, user_id.is_some());
        let mut model_values: Vec<SeaValue> = vec![
            time_from_unix_ms.into(),
            bucket_count.into(),
            range_ms.into(),
            time_from_unix_ms.into(),
            time_to_unix_ms.into(),
        ];
        if let Some(uid) = user_id {
            model_values.push(uid.into());
        }

        let model_rows = snapshot
            .query_all_raw(self.db.stmt(&model_sql, model_values))
            .await
            .map_err(|e| e.to_string())?;

        let model_buckets = model_rows
            .into_iter()
            .map(|row| {
                let bucket_idx: i64 = row.try_get("", "bucket_idx").map_err(|e| e.to_string())?;
                let model = row.try_get("", "model").map_err(|e| e.to_string())?;
                let cost_nano = decode_charge_aggregate(&row, !is_sqlite)?
                    .parse::<i128>()
                    .map_err(|_| "request log charge aggregate overflow".to_string())?;
                let call_count = row.try_get("", "call_count").map_err(|e| e.to_string())?;
                let token_count: i64 = row
                    .try_get::<Option<i64>>("", "token_count")
                    .map_err(|e| e.to_string())?
                    .unwrap_or(0);
                let input_tokens: i64 = row
                    .try_get::<Option<i64>>("", "input_token_count")
                    .map_err(|e| e.to_string())?
                    .unwrap_or(0);
                let cache_read_tokens: i64 = row
                    .try_get::<Option<i64>>("", "cache_read_token_count")
                    .map_err(|e| e.to_string())?
                    .unwrap_or(0);
                Ok(AnalyticsModelBucketRow {
                    bucket_idx: bucket_idx.clamp(0, bucket_count - 1),
                    model,
                    cost_nano,
                    call_count,
                    token_count,
                    input_tokens,
                    cache_read_tokens,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;

        Ok(model_buckets)
    }

    async fn load_analytics_provider_buckets(
        &self,
        snapshot: &DatabaseTransaction,
        user_id: Option<&str>,
        time_from_unix_ms: i64,
        time_to_unix_ms: i64,
        bucket_count: i64,
        range_ms: i64,
    ) -> Result<Vec<AnalyticsProviderBucketRow>, String> {
        let bucket_expr = analytics_bucket_expr(self.db.is_sqlite());

        let mut prov_sql = format!(
            r#"SELECT
                 {bucket_expr} AS bucket_idx,
                 COALESCE(mp.name, rl.provider_id, 'unknown') AS provider_label,
                 COUNT(*) AS call_count
                FROM request_logs rl
                LEFT JOIN monoize_providers mp ON rl.provider_id = mp.id
               WHERE {time_col} >= $4 AND {time_col} < $5"#,
            time_col = "rl.created_at_unix_ms"
        );
        prov_sql.push_str(" AND rl.created_at_unix_ms IS NOT NULL");
        let mut prov_values: Vec<SeaValue> = vec![
            time_from_unix_ms.into(),
            bucket_count.into(),
            range_ms.into(),
            time_from_unix_ms.into(),
            time_to_unix_ms.into(),
        ];
        if let Some(uid) = user_id {
            prov_sql.push_str(" AND rl.user_id = $6");
            prov_values.push(uid.into());
        }
        prov_sql.push_str(" GROUP BY bucket_idx, provider_label");

        let prov_rows = snapshot
            .query_all_raw(self.db.stmt(&prov_sql, prov_values))
            .await
            .map_err(|e| e.to_string())?;

        let provider_buckets: Vec<AnalyticsProviderBucketRow> = prov_rows
            .into_iter()
            .map(|row| {
                let idx: i64 = row.try_get("", "bucket_idx").map_err(|e| e.to_string())?;
                Ok(AnalyticsProviderBucketRow {
                    bucket_idx: idx.clamp(0, bucket_count - 1),
                    provider_label: row
                        .try_get("", "provider_label")
                        .map_err(|e| e.to_string())?,
                    call_count: row.try_get("", "call_count").map_err(|e| e.to_string())?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;

        Ok(provider_buckets)
    }
}

fn build_performance_cells_query(
    is_sqlite: bool,
    time_from_unix_ms: i64,
    time_to_unix_ms: i64,
    brick_count: i64,
    range_ms: i64,
    provider_ids: &[String],
    model_ids: &[String],
) -> (String, Vec<SeaValue>) {
    let hour_expr = if is_sqlite {
        "CAST(((rl.created_at_unix_ms - $1) * $3) / $4 AS BIGINT)"
    } else {
        "FLOOR(((rl.created_at_unix_ms - $1)::NUMERIC * $3) / $4)::BIGINT"
    };
    let float_type = if is_sqlite {
        "REAL"
    } else {
        "DOUBLE PRECISION"
    };
    let eff_duration = "CASE \
        WHEN rl.is_stream = 1 \
             AND rl.duration_ms IS NOT NULL \
             AND rl.ttfb_ms IS NOT NULL \
             AND rl.duration_ms > rl.ttfb_ms \
          THEN rl.duration_ms - rl.ttfb_ms \
        ELSE rl.duration_ms \
      END";
    let tps_expr = format!(
        "CASE \
           WHEN COALESCE(rl.output_tokens, 0) > 0 AND ({eff_duration}) > 0 \
           THEN (CAST(COALESCE(rl.output_tokens, 0) AS {float_type}) * 1000.0) \
                / CAST(({eff_duration}) AS {float_type}) \
           ELSE NULL \
         END"
    );
    let mut sql = format!(
        "SELECT rl.provider_id, rl.model, {hour_expr} AS hour_idx, \
         COUNT(*) AS finished_count, \
         COALESCE(SUM(CASE WHEN rl.status IN ('success', 'client_gone') THEN 1 ELSE 0 END), 0) AS success_count, \
         COALESCE(SUM(CASE WHEN rl.ttfb_ms IS NOT NULL AND rl.ttfb_ms > 0 THEN CAST(rl.ttfb_ms AS {float_type}) ELSE NULL END), 0.0) AS ttft_sum_ms, \
         COUNT(CASE WHEN rl.ttfb_ms IS NOT NULL AND rl.ttfb_ms > 0 THEN 1 ELSE NULL END) AS ttft_count, \
         COALESCE(SUM({tps_expr}), 0.0) AS tps_sum, \
         COUNT({tps_expr}) AS tps_count \
         FROM request_logs rl \
         WHERE rl.created_at_unix_ms >= $1 AND rl.created_at_unix_ms < $2 \
           AND rl.status <> 'pending' AND ("
    );
    let mut values: Vec<SeaValue> = vec![
        time_from_unix_ms.into(),
        time_to_unix_ms.into(),
        brick_count.into(),
        range_ms.into(),
    ];
    let mut idx = 5usize;
    let mut append_in = |column: &str, items: &[String], prepend_or: bool| {
        if prepend_or {
            sql.push_str(" OR ");
        }
        sql.push_str(column);
        sql.push_str(" IN (");
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                sql.push_str(", ");
            }
            sql.push_str(&format!("${idx}"));
            values.push(item.clone().into());
            idx += 1;
        }
        sql.push(')');
    };
    if !provider_ids.is_empty() {
        append_in("rl.provider_id", provider_ids, false);
    }
    if !model_ids.is_empty() {
        append_in("rl.model", model_ids, !provider_ids.is_empty());
    }
    sql.push_str(") GROUP BY rl.provider_id, rl.model, hour_idx");
    (sql, values)
}

fn decode_performance_cell_row(
    row: &sea_orm::QueryResult,
    brick_count: i64,
) -> Result<crate::users::PerformanceCellRow, String> {
    let hour_idx: i64 = row.try_get("", "hour_idx").map_err(|e| e.to_string())?;
    Ok(crate::users::PerformanceCellRow {
        provider_id: row
            .try_get::<Option<String>>("", "provider_id")
            .map_err(|e| e.to_string())?,
        model: row.try_get("", "model").map_err(|e| e.to_string())?,
        hour_idx: hour_idx.clamp(0, brick_count - 1),
        finished_count: row
            .try_get("", "finished_count")
            .map_err(|e| e.to_string())?,
        success_count: row
            .try_get("", "success_count")
            .map_err(|e| e.to_string())?,
        ttft_sum_ms: row
            .try_get::<Option<f64>>("", "ttft_sum_ms")
            .map_err(|e| e.to_string())?
            .unwrap_or(0.0),
        ttft_count: row.try_get("", "ttft_count").map_err(|e| e.to_string())?,
        tps_sum: row
            .try_get::<Option<f64>>("", "tps_sum")
            .map_err(|e| e.to_string())?
            .unwrap_or(0.0),
        tps_count: row.try_get("", "tps_count").map_err(|e| e.to_string())?,
    })
}
