use crate::exact_decimal::Multiplier;
use crate::settings::validate_usd_decimal;

/// Price fields a `billing_expr` tier may set (MP-C6).
const TIER_PRICE_FIELDS: &[&str] = &[
    "input_usd_per_1m",
    "output_usd_per_1m",
    "cache_read_usd_per_1m",
    "cache_write_usd_per_1m",
    "cache_write_1h_usd_per_1m",
    "cache_write_30m_usd_per_1m",
    "cache_write_12h_usd_per_1m",
    "reasoning_usd_per_1m",
];

pub(crate) fn is_service_tier_key(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() || key.len() > 32 {
        return false;
    }
    chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
        && !matches!(key, "default" | "auto" | "standard" | "priority")
}

fn validate_tiers_array(tiers: &[serde_json::Value], path: &str) -> Result<(), String> {
    if tiers.is_empty() || tiers.len() > 8 {
        return Err(format!("{path} must contain 1 to 8 tiers"));
    }
    let mut previous_bound: Option<u64> = None;
    for (index, tier) in tiers.iter().enumerate() {
        let tier = tier
            .as_object()
            .ok_or_else(|| format!("{path}[{index}] must be an object"))?;
        let is_last = index == tiers.len() - 1;
        match tier.get("when_input_tokens_lte") {
            Some(bound) if !is_last => {
                let bound = bound.as_u64().filter(|value| *value >= 1).ok_or_else(|| {
                    format!("{path}[{index}].when_input_tokens_lte must be an integer >= 1")
                })?;
                if previous_bound.is_some_and(|previous| bound <= previous) {
                    return Err(format!("{path} tier bounds must be strictly increasing"));
                }
                previous_bound = Some(bound);
            }
            Some(serde_json::Value::Null) | None if is_last => {}
            Some(_) => {
                return Err(format!(
                    "the last {path} tier must omit when_input_tokens_lte"
                ));
            }
            None => {
                return Err(format!("{path}[{index}] must set when_input_tokens_lte"));
            }
        }
        let mut has_input_price = false;
        for (key, value) in tier {
            if key == "when_input_tokens_lte" {
                continue;
            }
            if !TIER_PRICE_FIELDS.contains(&key.as_str()) {
                return Err(format!("{path}[{index}]: unknown field `{key}`"));
            }
            match value {
                serde_json::Value::Null => {}
                serde_json::Value::String(raw) => {
                    validate_usd_decimal(raw)
                        .map_err(|message| format!("{path}[{index}].{key}: {message}"))?;
                    if key == "input_usd_per_1m" {
                        has_input_price = true;
                    }
                }
                _ => {
                    return Err(format!(
                        "{path}[{index}].{key} must be a decimal string or null"
                    ));
                }
            }
        }
        if !has_input_price {
            return Err(format!(
                "{path}[{index}] must set a non-null input_usd_per_1m"
            ));
        }
    }
    Ok(())
}

/// MP-C6/MP-C6a/MP-C7 write-time validation for `billing_expr`.
pub fn validate_billing_expr(expr: &serde_json::Value) -> Result<(), String> {
    let object = expr
        .as_object()
        .ok_or_else(|| "billing_expr must be a JSON object".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "tiers" | "service_tiers" | "geo_multipliers") {
            return Err(format!("billing_expr: unknown field `{key}`"));
        }
    }
    if let Some(multipliers) = object.get("geo_multipliers") {
        let multipliers = multipliers
            .as_object()
            .ok_or("billing_expr.geo_multipliers must be an object")?;
        for (geo, value) in multipliers {
            if geo.is_empty() || geo.trim() != geo {
                return Err(
                    "billing_expr.geo_multipliers keys must be non-empty and trimmed".into(),
                );
            }
            let raw = value.as_str().ok_or_else(|| {
                format!("billing_expr.geo_multipliers.{geo} must be a decimal string")
            })?;
            Multiplier::parse(raw)
                .map_err(|error| format!("billing_expr.geo_multipliers.{geo}: {error}"))?;
        }
    }
    let tiers = object
        .get("tiers")
        .and_then(|value| value.as_array())
        .ok_or_else(|| "billing_expr.tiers must be an array".to_string())?;
    validate_tiers_array(tiers, "billing_expr.tiers")?;
    match object.get("service_tiers") {
        None => Ok(()),
        Some(serde_json::Value::Object(service_tiers)) => {
            if service_tiers.is_empty() || service_tiers.len() > 8 {
                return Err("billing_expr.service_tiers must contain 1 to 8 keys".to_string());
            }
            for (name, table) in service_tiers {
                if !is_service_tier_key(name) {
                    return Err(format!("billing_expr.service_tiers: invalid key `{name}`"));
                }
                let table = table.as_object().ok_or_else(|| {
                    format!("billing_expr.service_tiers.{name} must be an object")
                })?;
                for key in table.keys() {
                    if key != "tiers" {
                        return Err(format!(
                            "billing_expr.service_tiers.{name}: unknown field `{key}`"
                        ));
                    }
                }
                let tiers = table
                    .get("tiers")
                    .and_then(|value| value.as_array())
                    .ok_or_else(|| {
                        format!("billing_expr.service_tiers.{name}.tiers must be an array")
                    })?;
                validate_tiers_array(tiers, &format!("billing_expr.service_tiers.{name}.tiers"))?;
            }
            Ok(())
        }
        Some(_) => Err("billing_expr.service_tiers must be an object".to_string()),
    }
}

pub fn billing_expr_has_service_tiers(expr: &Option<serde_json::Value>) -> bool {
    expr.as_ref()
        .and_then(|value| value.get("service_tiers"))
        .and_then(|value| value.as_object())
        .is_some_and(|object| !object.is_empty())
}
