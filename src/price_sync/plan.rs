use super::*;

impl SyncPlan {
    fn insert_candidate(
        &mut self,
        source: SyncSource,
        candidate: SyncCandidate,
        now: chrono::DateTime<Utc>,
    ) {
        let after = row_price_values(
            &candidate.billing_mode,
            [
                ("input_usd_per_1m", &candidate.input_usd_per_1m),
                ("output_usd_per_1m", &candidate.output_usd_per_1m),
                ("cache_read_usd_per_1m", &candidate.cache_read_usd_per_1m),
                ("cache_write_usd_per_1m", &candidate.cache_write_usd_per_1m),
                (
                    "cache_write_30m_usd_per_1m",
                    &candidate.cache_write_30m_usd_per_1m,
                ),
                (
                    "cache_write_12h_usd_per_1m",
                    &candidate.cache_write_12h_usd_per_1m,
                ),
                ("reasoning_usd_per_1m", &candidate.reasoning_usd_per_1m),
                ("per_request_usd", &candidate.per_request_usd),
            ],
            &candidate.billing_expr,
        );
        self.inserted += 1;
        self.changes.push(SyncChange {
            model_id: candidate.model_id.clone(),
            kind: "insert",
            fields: after.keys().cloned().collect(),
            before: None,
            after: Some(after),
        });
        self.writes.push(ModelPriceRecord {
            model_id: candidate.model_id,
            billing_mode: candidate.billing_mode,
            input_usd_per_1m: candidate.input_usd_per_1m,
            output_usd_per_1m: candidate.output_usd_per_1m,
            cache_read_usd_per_1m: candidate.cache_read_usd_per_1m,
            cache_write_usd_per_1m: candidate.cache_write_usd_per_1m,
            cache_write_1h_usd_per_1m: None,
            cache_write_30m_usd_per_1m: candidate.cache_write_30m_usd_per_1m,
            cache_write_12h_usd_per_1m: candidate.cache_write_12h_usd_per_1m,
            reasoning_usd_per_1m: candidate.reasoning_usd_per_1m,
            per_request_usd: candidate.per_request_usd,
            billing_expr: candidate.billing_expr,
            source: source.as_str().to_string(),
            locked_fields: Vec::new(),
            raw_json: candidate.raw_json,
            enabled: true,
            updated_at: now,
        });
    }

    fn update_candidate(
        &mut self,
        source: SyncSource,
        stored: &ModelPriceRecord,
        candidate: SyncCandidate,
        now: chrono::DateTime<Utc>,
    ) {
        let locked = &stored.locked_fields;
        let mut changed = FieldDiff::default();
        if stored.source != source.as_str() {
            changed.push("source", &stored.source, &source.as_str().to_string());
        }
        let enabled = stored.enabled || stored.raw_json["retired_by_catalog"] == true;
        if enabled != stored.enabled {
            changed.push("enabled", &stored.enabled, &enabled);
        }
        let billing_mode = if locked.iter().any(|lock| lock == "billing_mode") {
            stored.billing_mode.clone()
        } else {
            if stored.billing_mode != candidate.billing_mode {
                changed.push(
                    "billing_mode",
                    &stored.billing_mode,
                    &candidate.billing_mode,
                );
            }
            candidate.billing_mode.clone()
        };
        let merged = ModelPriceRecord {
            model_id: candidate.model_id.clone(),
            billing_mode,
            input_usd_per_1m: merge_field(
                "input_usd_per_1m",
                locked,
                &stored.input_usd_per_1m,
                &candidate.input_usd_per_1m,
                &mut changed,
            ),
            output_usd_per_1m: merge_field(
                "output_usd_per_1m",
                locked,
                &stored.output_usd_per_1m,
                &candidate.output_usd_per_1m,
                &mut changed,
            ),
            cache_read_usd_per_1m: merge_field(
                "cache_read_usd_per_1m",
                locked,
                &stored.cache_read_usd_per_1m,
                &candidate.cache_read_usd_per_1m,
                &mut changed,
            ),
            cache_write_usd_per_1m: merge_field(
                "cache_write_usd_per_1m",
                locked,
                &stored.cache_write_usd_per_1m,
                &candidate.cache_write_usd_per_1m,
                &mut changed,
            ),
            cache_write_30m_usd_per_1m: merge_field(
                "cache_write_30m_usd_per_1m",
                locked,
                &stored.cache_write_30m_usd_per_1m,
                &candidate.cache_write_30m_usd_per_1m,
                &mut changed,
            ),
            cache_write_12h_usd_per_1m: merge_field(
                "cache_write_12h_usd_per_1m",
                locked,
                &stored.cache_write_12h_usd_per_1m,
                &candidate.cache_write_12h_usd_per_1m,
                &mut changed,
            ),
            cache_write_1h_usd_per_1m: if source == SyncSource::ModelsDev {
                merge_field(
                    "cache_write_1h_usd_per_1m",
                    locked,
                    &stored.cache_write_1h_usd_per_1m,
                    &None,
                    &mut changed,
                )
            } else {
                stored.cache_write_1h_usd_per_1m.clone()
            },
            reasoning_usd_per_1m: merge_field(
                "reasoning_usd_per_1m",
                locked,
                &stored.reasoning_usd_per_1m,
                &candidate.reasoning_usd_per_1m,
                &mut changed,
            ),
            per_request_usd: merge_field(
                "per_request_usd",
                locked,
                &stored.per_request_usd,
                &candidate.per_request_usd,
                &mut changed,
            ),
            billing_expr: merge_field(
                "billing_expr",
                locked,
                &stored.billing_expr,
                &candidate.billing_expr,
                &mut changed,
            ),
            source: source.as_str().to_string(),
            locked_fields: stored.locked_fields.clone(),
            raw_json: candidate.raw_json,
            enabled,
            updated_at: now,
        };
        if changed.fields.is_empty() {
            // MP-Y14: raw_json and updated_at still refresh, but an
            // unchanged row is not counted as an update.
            self.skipped += 1;
        } else {
            self.updated += 1;
            self.changes.push(SyncChange {
                model_id: candidate.model_id.clone(),
                kind: "update",
                fields: changed.fields,
                before: Some(changed.before),
                after: Some(changed.after),
            });
        }
        self.writes.push(merged);
    }
}

/// Changed field names plus their stored and incoming values (MP-A6).
#[derive(Default)]
struct FieldDiff {
    fields: Vec<String>,
    before: serde_json::Map<String, Value>,
    after: serde_json::Map<String, Value>,
}

impl FieldDiff {
    fn push<T: Serialize>(&mut self, field: &str, before: &T, after: &T) {
        self.fields.push(field.to_string());
        self.before.insert(field.to_string(), json!(before));
        self.after.insert(field.to_string(), json!(after));
    }
}

fn merge_field<T: Clone + PartialEq + Serialize>(
    field: &str,
    locked: &[String],
    stored: &Option<T>,
    incoming: &Option<T>,
    diff: &mut FieldDiff,
) -> Option<T> {
    if locked.iter().any(|lock| lock == field) {
        return stored.clone();
    }
    if stored != incoming {
        diff.push(field, stored, incoming);
    }
    incoming.clone()
}

/// Price columns shown for an inserted or deleted row in the MP-A6 preview.
fn row_price_values(
    billing_mode: &str,
    prices: [(&str, &Option<String>); 8],
    billing_expr: &Option<Value>,
) -> serde_json::Map<String, Value> {
    let mut values = serde_json::Map::new();
    values.insert("billing_mode".to_string(), json!(billing_mode));
    for (name, value) in prices {
        if let Some(value) = value {
            values.insert(name.to_string(), json!(value));
        }
    }
    if let Some(expr) = billing_expr {
        values.insert("billing_expr".to_string(), expr.clone());
    }
    values
}

// V1 stored automatic and explicit OpenRouter imports alike. New, explicit
// imports carry a marker. Locked rows must not change pricing semantics.
fn catalog_managed(row: &ModelPriceRecord) -> bool {
    (row.source == "models_dev"
        || (row.source == "openrouter" && row.raw_json["manual_import"] != true))
        && row.locked_fields.iter().all(|f| f == "enabled")
}

/// The complete v2 sheet is one lockable field. An old column lock pins
/// the old sheet until the operator releases it.
pub fn compute_sync_plan(
    source: SyncSource,
    existing: &[ModelPriceRecord],
    candidates: Vec<SyncCandidate>,
) -> SyncPlan {
    let existing_by_id: HashMap<&str, &ModelPriceRecord> = existing
        .iter()
        .map(|row| (row.model_id.as_str(), row))
        .collect();
    let now = Utc::now();
    let mut plan = SyncPlan {
        inserted: 0,
        updated: 0,
        skipped: 0,
        deleted: 0,
        changes: Vec::new(),
        writes: Vec::new(),
    };

    let mut candidate_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for candidate in candidates {
        candidate_ids.insert(candidate.model_id.clone());
        match existing_by_id.get(candidate.model_id.as_str()) {
            None => plan.insert_candidate(source, candidate, now),
            Some(stored)
                if match source {
                    SyncSource::ModelsDev => !catalog_managed(stored),
                    _ => stored.source != source.as_str(),
                } =>
            {
                plan.skipped += 1;
                plan.changes.push(SyncChange {
                    model_id: candidate.model_id.clone(),
                    kind: "skip",
                    fields: Vec::new(),
                    before: None,
                    after: None,
                });
            }
            Some(stored) => plan.update_candidate(source, stored, candidate, now),
        }
    }

    if source == SyncSource::ModelsDev {
        for row in existing {
            if catalog_managed(row) && row.enabled && !candidate_ids.contains(&row.model_id) {
                // A later catalog may restore the model. Keep the old sheet
                // for review, but never charge a stale reseller price.
                let mut retired = row.clone();
                retired.enabled = false;
                retired.raw_json["retired_by_catalog"] = json!(true);
                retired.updated_at = now;
                plan.updated += 1;
                plan.changes.push(SyncChange {
                    model_id: row.model_id.clone(),
                    kind: "update",
                    fields: vec!["enabled".into()],
                    before: Some(serde_json::Map::from_iter([(
                        "enabled".into(),
                        json!(true),
                    )])),
                    after: Some(serde_json::Map::from_iter([(
                        "enabled".into(),
                        json!(false),
                    )])),
                });
                plan.writes.push(retired);
            }
        }
    }
    plan
}
