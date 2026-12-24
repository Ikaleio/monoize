use super::*;
use crate::price_sheet::{self, Flat};

/// Import a complete native sheet. Unsupported units stay in metadata only.
pub fn map_models_dev(root: &Value) -> Result<Vec<SyncCandidate>, String> {
    let mut candidates = Vec::new();
    for (model_id, variants) in group_models_dev_variants(root)? {
        let Some(official) = official_variant(&variants) else {
            continue;
        };
        let cost = &official.raw["cost"];
        if !cost.is_object() {
            continue;
        }
        let is_positive = |rate: &Value| decimal_is_positive(rate["price"].as_str());
        let is_paid = match price_sheet::needs_usage(cost) {
            true => is_positive(&cost["text"]["input"]),
            false => is_positive(&cost["image"]["output"]),
        };
        // Only for these can the gateway count the images that go in.
        let is_countable = official.raw["type"] == "image"
            || !["input", "output"]
                .map(|side| &cost["image"][side])
                .into_iter()
                .any(price_sheet::is_per_image);
        let checked = price_sheet::validate(cost).and_then(|()| match (is_paid, is_countable) {
            (true, true) => Ok(()),
            (false, _) => Err("no positive price".into()),
            (_, false) => Err("a price per image for another kind of model".into()),
        });
        if let Err(error) = checked {
            tracing::debug!(model_id, error, "skipping unbillable catalog model");
            continue;
        }
        let origin = json!({
            "provider": official.provider_id,
            "id": official.raw["id"],
            "canonical_id": official.raw["canonical_id"],
        });
        candidates.push(SyncCandidate {
            model_id,
            sheet: cost.clone(),
            origin,
        });
    }
    if candidates.is_empty() {
        return Err("parse_failed: no billable v2 models".into());
    }
    Ok(candidates)
}

fn per_token_to_per_1m(value: &Value) -> Option<String> {
    let raw = match value {
        Value::Number(number) => number.to_string(),
        Value::String(value) => value.clone(),
        _ => return None,
    };
    if raw.contains(['e', 'E']) || raw.starts_with('+') {
        return None;
    }
    let per_token = Decimal::from_str_exact(&raw).ok()?;
    if per_token.is_sign_negative() {
        return None;
    }
    let per_1m = per_token.checked_mul(Decimal::from(1_000_000u32))?;
    Some(
        per_1m
            .round_dp_with_strategy(9, rust_decimal::RoundingStrategy::ToZero)
            .normalize()
            .to_string(),
    )
}

fn decimal_is_positive(raw: Option<&str>) -> bool {
    raw.and_then(|value| Decimal::from_str(value).ok())
        .is_some_and(|value| value.is_sign_positive() && !value.is_zero())
}

/// MP-Y11: OpenRouter per-token USD strings scale to USD per 1M exactly.
/// A model with non-positive prompt and completion prices is skipped. When
/// two entries normalize to the same canonical id, the higher prompt price
/// wins (same resale-loss rationale as MP-Y7).
pub fn map_openrouter(root: &Value) -> Result<Vec<SyncCandidate>, String> {
    let data = root
        .get("data")
        .and_then(|data| data.as_array())
        .ok_or_else(|| "parse_failed: data must be an array".to_string())?;
    let mut by_model: BTreeMap<String, SyncCandidate> = BTreeMap::new();
    for entry in data {
        let Some(id) = entry.get("id").and_then(|id| id.as_str()) else {
            continue;
        };
        let vendor = id.split('/').next().filter(|vendor| *vendor != id);
        let model_id = normalize_model_id(id, vendor);
        let pricing = entry.get("pricing").and_then(|pricing| pricing.as_object());
        let input = pricing
            .and_then(|pricing| pricing.get("prompt"))
            .and_then(per_token_to_per_1m);
        let output = pricing
            .and_then(|pricing| pricing.get("completion"))
            .and_then(per_token_to_per_1m);
        if !decimal_is_positive(input.as_deref()) && !decimal_is_positive(output.as_deref()) {
            continue;
        }
        let Some(input) = input else { continue };
        let price = |key: &str| {
            pricing
                .and_then(|p| p.get(key))
                .and_then(per_token_to_per_1m)
        };
        let flat = Flat {
            input,
            output,
            cache_read: price("input_cache_read"),
            cache_write: price("input_cache_write"),
            cache_write_30m: price("input_cache_write_30m"),
            cache_write_12h: price("input_cache_write_12h"),
            ..Flat::default()
        };
        let candidate = SyncCandidate {
            model_id: model_id.clone(),
            sheet: flat.sheet(),
            origin: json!({"manual_import": true, "model": entry}),
        };
        match by_model.entry(model_id) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(candidate);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let input = |candidate: &SyncCandidate| {
                    let price = candidate.sheet["text"]["input"]["price"].as_str();
                    price.and_then(|price| Decimal::from_str(price).ok())
                };
                if input(&candidate) > input(slot.get()) {
                    slot.insert(candidate);
                }
            }
        }
    }
    Ok(by_model.into_values().collect())
}

fn json_decimal(value: Option<&Value>) -> Option<Decimal> {
    let raw = match value? {
        Value::Number(number) => number.to_string(),
        Value::String(value) => value.clone(),
        _ => return None,
    };
    if raw.contains(['e', 'E']) || raw.starts_with('+') {
        return None;
    }
    Decimal::from_str_exact(&raw).ok()
}

fn trunc9(value: Decimal) -> String {
    value
        .round_dp_with_strategy(9, rust_decimal::RoundingStrategy::ToZero)
        .normalize()
        .to_string()
}

/// MP-Y12/MP-Y12a: new-api `/api/pricing` mapping with untrusted-placeholder
/// skip. Ratio `1` equals USD 2 per 1M tokens; all arithmetic is exact
/// decimal truncated to 9 fractional digits.
pub fn map_new_api(root: &Value) -> Result<Vec<SyncCandidate>, String> {
    let data = root
        .get("data")
        .and_then(|data| data.as_array())
        .or_else(|| root.as_array())
        .ok_or_else(|| "parse_failed: data must be an array".to_string())?;
    let mut by_model: BTreeMap<String, SyncCandidate> = BTreeMap::new();
    for entry in data {
        let Some(model_id) = entry
            .get("model_name")
            .and_then(|name| name.as_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let quota_type = entry.get("quota_type").and_then(|value| value.as_i64());
        let sheet = match quota_type {
            Some(0) => {
                let Some(model_ratio) = json_decimal(entry.get("model_ratio")) else {
                    continue;
                };
                let completion_ratio =
                    json_decimal(entry.get("completion_ratio")).unwrap_or(Decimal::ONE);
                if model_ratio.is_sign_negative() || completion_ratio.is_sign_negative() {
                    continue;
                }
                // MP-Y12a: new-api reports unknown models with the default
                // placeholder ratio 37.5 (75 USD/1M) and completion ratio 1;
                // these prices are untrusted and skipped.
                if model_ratio == Decimal::new(375, 1) && completion_ratio == Decimal::ONE {
                    continue;
                }
                let input = model_ratio * Decimal::TWO;
                let output = input * completion_ratio;
                Flat {
                    input: trunc9(input),
                    output: Some(trunc9(output)),
                    ..Flat::default()
                }
                .sheet()
            }
            Some(1) => {
                let Some(price) = json_decimal(entry.get("model_price")) else {
                    continue;
                };
                if price.is_sign_negative() {
                    continue;
                }
                json!({ price_sheet::PER_REQUEST: trunc9(price) })
            }
            _ => continue,
        };
        let candidate = SyncCandidate {
            model_id: model_id.to_owned(),
            sheet,
            origin: entry.clone(),
        };
        by_model.insert(candidate.model_id.clone(), candidate);
    }
    Ok(by_model.into_values().collect())
}
