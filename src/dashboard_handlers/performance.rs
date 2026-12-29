use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::get_current_user;
use crate::users::PerformanceCellRow;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use jiff::{SignedDuration, Timestamp};
use monoize_core::error::{AppError, AppResult};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

const BRICK_COUNT: i64 = 24;
const WINDOW_HOURS: i64 = 24;
const PERFORMANCE_CACHE_TTL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrickStatus {
    Empty,
    Up,
    Degraded,
    Down,
}

impl BrickStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Up => "up",
            Self::Degraded => "degraded",
            Self::Down => "down",
        }
    }
}

fn brick_status(finished_count: i64, success_count: i64) -> BrickStatus {
    if finished_count <= 0 {
        return BrickStatus::Empty;
    }
    let rate = (success_count as f64) / (finished_count as f64);
    if rate >= 0.99 {
        BrickStatus::Up
    } else if rate >= 0.95 {
        BrickStatus::Degraded
    } else {
        BrickStatus::Down
    }
}

struct TargetAcc {
    finished: Vec<i64>,
    success: Vec<i64>,
    ttft_sum_ms: f64,
    ttft_count: i64,
    tps_sum: f64,
    tps_count: i64,
}

impl TargetAcc {
    fn new(brick_count: usize) -> Self {
        Self {
            finished: vec![0; brick_count],
            success: vec![0; brick_count],
            ttft_sum_ms: 0.0,
            ttft_count: 0,
            tps_sum: 0.0,
            tps_count: 0,
        }
    }

    fn fold(&mut self, cell: &PerformanceCellRow) {
        let idx = (cell.hour_idx as usize).min(self.finished.len() - 1);
        self.finished[idx] = self.finished[idx].saturating_add(cell.finished_count);
        self.success[idx] = self.success[idx].saturating_add(cell.success_count);
        self.ttft_sum_ms += cell.ttft_sum_ms;
        self.ttft_count = self.ttft_count.saturating_add(cell.ttft_count);
        self.tps_sum += cell.tps_sum;
        self.tps_count = self.tps_count.saturating_add(cell.tps_count);
    }

    fn into_json(self, id: &str, name: Option<&str>) -> Value {
        let bricks: Vec<Value> = self
            .finished
            .iter()
            .zip(&self.success)
            .enumerate()
            .map(|(i, (&f, &s))| {
                json!({
                    "index": i,
                    "status": brick_status(f, s).as_str(),
                })
            })
            .collect();
        let avg_ttft_ms =
            (self.ttft_count > 0).then_some(self.ttft_sum_ms / self.ttft_count as f64);
        let avg_tps = (self.tps_count > 0).then_some(self.tps_sum / self.tps_count as f64);
        let mut obj = serde_json::Map::new();
        obj.insert("id".to_string(), Value::String(id.to_string()));
        if let Some(name) = name {
            obj.insert("name".to_string(), Value::String(name.to_string()));
        }
        obj.insert("bricks".to_string(), Value::Array(bricks));
        obj.insert(
            "avg_ttft_ms".to_string(),
            avg_ttft_ms.map(Value::from).unwrap_or(Value::Null),
        );
        obj.insert(
            "avg_tps".to_string(),
            avg_tps.map(Value::from).unwrap_or(Value::Null),
        );
        Value::Object(obj)
    }
}

fn assemble_performance_response(
    groups_cfg: &[(String, String, Vec<String>)],
    model_ids: &[String],
    cells: &[PerformanceCellRow],
    time_from_rfc3339: String,
    time_to_rfc3339: String,
) -> Value {
    let bricks = BRICK_COUNT as usize;
    let mut group_accs: Vec<TargetAcc> = (0..groups_cfg.len())
        .map(|_| TargetAcc::new(bricks))
        .collect();
    let mut provider_to_groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (gi, (_, _, pids)) in groups_cfg.iter().enumerate() {
        for pid in pids {
            provider_to_groups.entry(pid.as_str()).or_default().push(gi);
        }
    }

    let mut model_accs: Vec<TargetAcc> = (0..model_ids.len())
        .map(|_| TargetAcc::new(bricks))
        .collect();
    let mut model_to_indices: HashMap<&str, Vec<usize>> = HashMap::new();
    for (mi, model_id) in model_ids.iter().enumerate() {
        model_to_indices
            .entry(model_id.as_str())
            .or_default()
            .push(mi);
    }

    for cell in cells {
        if let Some(pid) = cell.provider_id.as_deref()
            && let Some(indices) = provider_to_groups.get(pid)
        {
            for &gi in indices {
                group_accs[gi].fold(cell);
            }
        }
        if let Some(indices) = model_to_indices.get(cell.model.as_str()) {
            for &mi in indices {
                model_accs[mi].fold(cell);
            }
        }
    }

    let groups_json: Vec<Value> = groups_cfg
        .iter()
        .zip(group_accs)
        .map(|((id, name, _), acc)| acc.into_json(id, Some(name.as_str())))
        .collect();
    let models_json: Vec<Value> = model_ids
        .iter()
        .zip(model_accs)
        .map(|(id, acc)| acc.into_json(id, None))
        .collect();

    json!({
        "groups": groups_json,
        "models": models_json,
        "brick_count": BRICK_COUNT,
        "window_hours": WINDOW_HOURS,
        "time_from": time_from_rfc3339,
        "time_to": time_to_rfc3339,
    })
}

pub async fn get_dashboard_performance(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let _user = get_current_user(&headers, &state).await?;
    let db = state.full_db();
    let settings = db
        .settings_store
        .get_all()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let configured_group_ids = settings.dashboard_performance_group_ids;
    let configured_model_ids = settings.dashboard_performance_model_ids;

    if configured_group_ids.is_empty() && configured_model_ids.is_empty() {
        let now = Timestamp::now();
        let time_from = now - SignedDuration::from_hours(WINDOW_HOURS);
        return Ok(Json(json!({
            "groups": [],
            "models": [],
            "brick_count": BRICK_COUNT,
            "window_hours": WINDOW_HOURS,
            "time_from": format!("{:.3}", time_from),
            "time_to": format!("{:.3}", now),
        })));
    }

    let (registry_groups, providers) = tokio::try_join!(
        db.user_store.list_groups(),
        state.monoize_store.list_providers(),
    )
    .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let group_name_by_id: HashMap<String, String> = registry_groups
        .into_iter()
        .map(|g| (g.id, g.name))
        .collect();

    let mut provider_ids_by_group: HashMap<String, Vec<String>> = HashMap::new();
    for provider in &providers {
        for group_id in &provider.group_ids {
            provider_ids_by_group
                .entry(group_id.clone())
                .or_default()
                .push(provider.id.clone());
        }
    }

    let mut groups_cfg: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut seen_groups = HashSet::new();
    for group_id in &configured_group_ids {
        if !seen_groups.insert(group_id.clone()) {
            continue;
        }
        let Some(name) = group_name_by_id.get(group_id) else {
            continue;
        };
        let mut pids = provider_ids_by_group
            .get(group_id)
            .cloned()
            .unwrap_or_default();
        pids.sort();
        pids.dedup();
        groups_cfg.push((group_id.clone(), name.clone(), pids));
    }

    let cache_key = (groups_cfg.clone(), configured_model_ids.clone());
    if let Some(cached) = db
        .db_pool
        .usage
        .performance
        .get(&cache_key, PERFORMANCE_CACHE_TTL)
    {
        return Ok(Json(cached));
    }

    let _report = super::report_slot().await?;
    let user_store = db.user_store.clone();
    let payload = db
        .db_pool
        .usage
        .performance
        .get_or_try_init(cache_key, PERFORMANCE_CACHE_TTL, async move {
            let now = Timestamp::now();
            let time_from = now - SignedDuration::from_hours(WINDOW_HOURS);
            let all_provider_ids: Vec<String> = groups_cfg
                .iter()
                .flat_map(|(_, _, pids)| pids.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let unique_models: Vec<String> = configured_model_ids
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let cells = user_store
                .get_performance_dashboard_cells(
                    time_from.as_millisecond(),
                    now.as_millisecond(),
                    BRICK_COUNT,
                    &all_provider_ids,
                    &unique_models,
                )
                .await?;
            Ok(assemble_performance_response(
                &groups_cfg,
                &configured_model_ids,
                &cells,
                format!("{:.3}", time_from),
                format!("{:.3}", now),
            ))
        })
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    Ok(Json(payload))
}
