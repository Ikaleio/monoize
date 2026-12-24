use super::*;
use crate::model_price_store::FIRST_PARTY;

/// Whether the regular sync maintains the official sheet of a row. An import that an operator asked
/// for stays, and so do the prices of a new-api instance.
fn is_maintained(row: &ModelPriceRecord) -> bool {
    match row.source.as_deref() {
        Some("openrouter") => row.origin["manual_import"] != true,
        Some(source) => source == FIRST_PARTY,
        None => true,
    }
}

type Values = serde_json::Map<String, Value>;

impl SyncPlan {
    fn note(
        &mut self,
        kind: &'static str,
        row: &ModelPriceRecord,
        before: Option<Values>,
        after: Option<Values>,
    ) {
        let fields = after.iter().flat_map(|after| after.keys().cloned());
        self.changes.push(SyncChange {
            model_id: row.model_id.clone(),
            kind,
            fields: fields.collect(),
            before,
            after,
            customized: row.custom.is_some(),
        });
    }

    fn insert(&mut self, source: SyncSource, candidate: SyncCandidate, now: Timestamp) {
        let row = ModelPriceRecord {
            model_id: candidate.model_id,
            official: Some(candidate.sheet),
            source: Some(source.as_str().to_owned()),
            origin: candidate.origin,
            retired: false,
            custom: None,
            basis: None,
            enabled: true,
            updated_at: now,
        };
        let after = Values::from_iter([("official".into(), json!(row.official))]);
        self.inserted += 1;
        self.note("insert", &row, None, Some(after));
        self.writes.push(row);
    }

    fn update(
        &mut self,
        source: SyncSource,
        stored: &ModelPriceRecord,
        candidate: SyncCandidate,
        now: Timestamp,
    ) {
        let row = ModelPriceRecord {
            official: Some(candidate.sheet),
            source: Some(source.as_str().to_owned()),
            origin: candidate.origin,
            retired: false,
            updated_at: now,
            ..stored.clone()
        };
        let mut before = Values::new();
        let mut after = Values::new();
        for (field, old, new) in [
            ("source", json!(stored.source), json!(row.source)),
            ("official", json!(stored.official), json!(row.official)),
            ("retired", json!(stored.retired), json!(row.retired)),
        ] {
            if old != new {
                before.insert(field.to_owned(), old);
                after.insert(field.to_owned(), new);
            }
        }
        if after.is_empty() {
            self.skipped += 1;
            if stored.origin == row.origin {
                return;
            }
        } else {
            self.updated += 1;
            self.note("update", &row, Some(before), Some(after));
        }
        self.writes.push(row);
    }

    /// A later catalog may list the model again. Until then its last sheet charges nobody.
    fn retire(&mut self, stored: &ModelPriceRecord, now: Timestamp) {
        let row = ModelPriceRecord {
            retired: true,
            updated_at: now,
            ..stored.clone()
        };
        let retired = |is: bool| Some(Values::from_iter([("retired".into(), json!(is))]));
        self.updated += 1;
        self.note("update", &row, retired(false), retired(true));
        self.writes.push(row);
    }
}

pub fn compute_sync_plan(
    source: SyncSource,
    existing: &[ModelPriceRecord],
    candidates: Vec<SyncCandidate>,
) -> SyncPlan {
    let mut unlisted: BTreeMap<&str, &ModelPriceRecord> = existing
        .iter()
        .map(|row| (row.model_id.as_str(), row))
        .collect();
    let now = Timestamp::now();
    let mut plan = SyncPlan {
        inserted: 0,
        updated: 0,
        skipped: 0,
        deleted: 0,
        changes: Vec::new(),
        writes: Vec::new(),
    };
    for candidate in candidates {
        let Some(stored) = unlisted.remove(candidate.model_id.as_str()) else {
            plan.insert(source, candidate, now);
            continue;
        };
        let is_ours = match source {
            SyncSource::ModelsDev => is_maintained(stored),
            _ => stored.source.as_deref() == Some(source.as_str()),
        };
        if is_ours {
            plan.update(source, stored, candidate, now);
        } else {
            plan.skipped += 1;
            plan.note("skip", stored, None, None);
        }
    }
    if source == SyncSource::ModelsDev {
        for row in unlisted.into_values() {
            if row.source.is_some() && is_maintained(row) && !row.retired {
                plan.retire(row, now);
            }
        }
    }
    plan
}
