//! Native models.dev v2 prices. A price sheet stays intact until the
//! dispatch time, reported tier, region and usage are all known.
use chrono::{DateTime, Datelike, Timelike, Utc};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::cmp::Ordering;

pub(crate) const MODALITIES: [&str; 4] = ["text", "image", "audio", "video"];

/// Convert monetary literals to exact decimal strings without rewriting
/// numeric conditions such as context thresholds.
pub(crate) fn stringify_prices(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, child) in fields {
                if key != "when" {
                    stringify_prices(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(stringify_prices),
        Value::Number(n) => {
            let price = n.to_string();
            *value = Value::String(
                Decimal::from_scientific(&price)
                    .map(|d| d.normalize().to_string())
                    .unwrap_or(price),
            );
        }
        _ => {}
    }
}

fn decimal(value: &Value) -> Result<Decimal, String> {
    let raw = value.as_str().ok_or("expected a decimal price")?;
    Decimal::from_str_exact(raw)
        .ok()
        .filter(|n| !n.is_sign_negative())
        .ok_or_else(|| format!("invalid catalog rate: {raw}"))
}

fn validate_when(when: &Value) -> Result<(), String> {
    let fields = when
        .as_object()
        .filter(|m| !m.is_empty())
        .ok_or("invalid catalog condition")?;
    for (key, term) in fields {
        match key.as_str() {
            "all" | "any" => {
                for child in term
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .ok_or("invalid condition list")?
                {
                    validate_when(child)?;
                }
            }
            "not" => validate_when(term)?,
            "context"
            | "utc_days"
            | "utc_hours"
            | "holiday"
            | "service_tier"
            | "region"
            | "date"
            | "batch"
            | "search_context_size" => {
                let (operator, operand) = term
                    .as_object()
                    .filter(|m| m.len() == 1)
                    .and_then(|m| m.iter().next())
                    .ok_or("invalid catalog comparison")?;
                let values = match operator.as_str() {
                    "in" => term["in"]
                        .as_array()
                        .filter(|a| !a.is_empty())
                        .ok_or("invalid set")?
                        .as_slice(),
                    "equals" | "gt" | "gte" | "lt" | "lte" => std::slice::from_ref(operand),
                    _ => return Err(format!("unsupported operator: {operator}")),
                };
                for val in values {
                    let valid = match key.as_str() {
                        "context" => val.is_u64(),
                        "batch" => val.is_boolean(),
                        "holiday" => val == "CN",
                        "utc_hours" => val.as_str().is_some_and(|s| {
                            s == "24:00"
                                || s.len() == 5
                                    && chrono::NaiveTime::parse_from_str(s, "%H:%M").is_ok()
                        }),
                        "utc_days" => matches!(
                            val.as_str(),
                            Some("mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun")
                        ),
                        "date" => val.as_str().is_some_and(|s| {
                            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
                        }),
                        _ => val.is_string(),
                    };
                    if !valid {
                        return Err(format!("invalid {key} condition"));
                    }
                }
            }
            _ => return Err(format!("unsupported catalog condition: {key}")),
        }
    }
    Ok(())
}

fn validate_rates(node: &Value) -> Result<(), String> {
    if let Some(fields) = node.as_object() {
        for (key, child) in fields {
            match key.as_str() {
                "overrides" | "multipliers" => {
                    for rule in child.as_array().ok_or("expected catalog rules")? {
                        validate_when(&rule["when"])?;
                        if key == "multipliers" && rule.get("factor").is_none() {
                            return Err("missing multiplier factor".into());
                        }
                        validate_rates(rule)?;
                    }
                }
                "when" => {}
                "unit" => return Err(format!("unsupported pricing unit: {child}")),
                "write" if child.is_object() => {
                    for (ttl, price) in child.as_object().ok_or("invalid cache write price")? {
                        if !matches!(ttl.as_str(), "5m" | "1h" | "30m" | "12h") {
                            return Err(format!("unsupported cache TTL: {ttl}"));
                        }
                        decimal(price)?;
                    }
                }
                "text" | "audio" | "image" | "video" | "web_search" | "input" | "output"
                | "price" | "cache" | "read" | "write" | "storage" | "explicit" | "reasoning"
                | "factor" => validate_rates(child)?,
                _ => return Err(format!("unknown catalog key: {key}")),
            }
        }
    } else {
        decimal(node)?;
    }
    Ok(())
}

/// Refuse unsupported pricing dimensions instead of treating a character,
/// image, or minute as one million tokens.
pub(crate) fn validate(cost: &Value) -> Result<(), String> {
    for name in MODALITIES {
        if let Some(part) = cost.get(name) {
            for (direction, rate) in part.as_object().ok_or("expected modality rates")? {
                if !matches!(direction.as_str(), "input" | "output") {
                    return Err(format!("unknown rate: {direction}"));
                }
                decimal(&rate["price"])?;
            }
        }
    }
    if let Some(search) = cost.get("web_search") {
        decimal(&search["price"])?;
    }
    if decimal(&cost["text"]["input"]["price"])?.is_zero() {
        return Err("no positive text input price".into());
    }
    for key in cost.as_object().ok_or("missing catalog price")?.keys() {
        if !MODALITIES.contains(&key.as_str())
            && !matches!(key.as_str(), "web_search" | "multipliers")
        {
            return Err(format!("unknown catalog price dimension: {key}"));
        }
    }
    validate_rates(cost)
}

pub(crate) struct Context<'a> {
    pub at: DateTime<Utc>,
    pub tokens: u64,
    pub service_tier: Option<&'a str>,
    pub region: Option<&'a str>,
    pub search_context_size: Option<&'a str>,
}

// State Council holiday notices 2025 No. 7 and 2026 No. 10. Make-up
// Saturdays and Sundays still fail the separate weekday condition.
fn cn_holiday(at: DateTime<Utc>) -> Option<bool> {
    let day = at.with_timezone(&chrono_tz::Asia::Shanghai);
    let md = day.month() * 100 + day.day();
    match day.year() {
        2026 => Some(
            matches!(md, 101..=103 | 215..=223 | 404..=406 | 501..=505 | 619..=621 | 925..=927 | 1001..=1007),
        ),
        2027 => Some(
            matches!(md, 101..=103 | 205..=213 | 403..=405 | 501..=505 | 609 | 915 | 1001..=1007),
        ),
        _ => None,
    }
}

/// Check the calendar before dispatch, even outside a peak window. An
/// expired calendar must not turn a holiday into a billable weekday.
pub(crate) fn calendar_available(cost: &Value, at: DateTime<Utc>) -> bool {
    fn depends_on_holidays(node: &Value) -> bool {
        match node {
            Value::Object(map) => {
                map.contains_key("holiday") || map.values().any(depends_on_holidays)
            }
            Value::Array(items) => items.iter().any(depends_on_holidays),
            _ => false,
        }
    }
    cn_holiday(at).is_some() || !depends_on_holidays(cost)
}

fn matches_term(actual: &Value, term: &Value) -> bool {
    let Some((op, expected)) = term.as_object().and_then(|o| o.iter().next()) else {
        return false;
    };
    let cmp = match (actual.as_u64(), expected.as_u64()) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        _ => actual
            .as_str()
            .zip(expected.as_str())
            .map(|(a, b)| a.cmp(b)),
    };
    match op.as_str() {
        "equals" => actual == expected,
        "in" => expected.as_array().is_some_and(|v| v.contains(actual)),
        "gt" => cmp == Some(Ordering::Greater),
        "gte" => cmp.is_some_and(|o| o.is_ge()),
        "lt" => cmp == Some(Ordering::Less),
        "lte" => cmp.is_some_and(|o| o.is_le()),
        _ => false,
    }
}

impl Context<'_> {
    fn matches(&self, when: &Value) -> Result<bool, String> {
        for (key, term) in when.as_object().ok_or("invalid condition")? {
            let passes = match key.as_str() {
                "not" => !self.matches(term)?,
                "all" | "any" => {
                    let all = key == "all";
                    let mut result = all;
                    for child in term.as_array().ok_or("invalid condition list")? {
                        if self.matches(child)? != all {
                            result = !all;
                            break;
                        }
                    }
                    result
                }
                "context" => matches_term(&json!(self.tokens), term),
                "service_tier" => {
                    let tier = self
                        .service_tier
                        .unwrap_or("standard")
                        .trim()
                        .to_ascii_lowercase();
                    matches_term(&json!(tier), term)
                        || match tier.as_str() {
                            "fast" => matches_term(&json!("priority"), term),
                            "priority" => matches_term(&json!("fast"), term),
                            _ => false,
                        }
                }
                "region" => matches_term(&json!(self.region.unwrap_or("global")), term),
                "utc_days" => {
                    matches_term(&json!(self.at.weekday().to_string().to_lowercase()), term)
                }
                "utc_hours" => matches_term(
                    &json!(format!("{:02}:{:02}", self.at.hour(), self.at.minute())),
                    term,
                ),
                "date" => matches_term(&json!(self.at.date_naive().to_string()), term),
                "holiday" => {
                    cn_holiday(self.at).ok_or("CN holiday calendar out of range")?
                        && matches_term(&json!("CN"), term)
                }
                "batch" => matches_term(&json!(false), term),
                "search_context_size" => matches_term(&json!(self.search_context_size), term),
                _ => return Err(format!("unsupported condition: {key}")),
            };
            if !passes {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn overlay(target: &mut Value, patch: &Value) {
    if let (Some(a), Some(b)) = (target.as_object_mut(), patch.as_object()) {
        for (key, value) in b {
            if key != "when" {
                overlay(a.entry(key).or_insert(Value::Null), value);
            }
        }
    } else {
        *target = patch.clone();
    }
}

/// A scalar covers the subtree. An object covers only the named leaves.
/// Conditions and factors themselves must never be scaled.
pub(crate) fn scale(target: &mut Value, factor: &Value) -> Result<(), String> {
    if let Some(obj) = target.as_object_mut() {
        for (key, child) in obj {
            if matches!(key.as_str(), "when" | "multipliers" | "unit") {
                continue;
            }
            if !factor.is_object() || key == "overrides" {
                scale(child, factor)?;
            } else if let Some(f) = factor.get(key) {
                scale(child, f)?;
            }
        }
    } else if let Some(list) = target.as_array_mut() {
        for child in list {
            scale(child, factor)?;
        }
    } else {
        let amount = decimal(target)?
            .checked_mul(decimal(factor)?)
            .ok_or("catalog price overflow")?;
        *target = Value::String(amount.normalize().to_string());
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Quote {
    pub rates: Value,
    pub overrides: Vec<Value>,
    pub multipliers: Vec<Value>,
}

pub(crate) fn quote(cost: &Value, context: &Context<'_>) -> Result<Quote, String> {
    let mut q = Quote {
        rates: cost.clone(),
        ..Default::default()
    };
    let root = q.rates.as_object_mut().ok_or("invalid catalog price")?;
    let rules = root.remove("multipliers").unwrap_or_default();
    for (modality, part) in root {
        let sides: &[_] = if modality == "web_search" {
            &[""]
        } else {
            &["input", "output"]
        };
        for &side in sides {
            let node = if side.is_empty() {
                &mut *part
            } else if let Some(node) = part.get_mut(side) {
                node
            } else {
                continue;
            };
            let Some(Value::Array(overrides)) =
                node.as_object_mut().and_then(|o| o.remove("overrides"))
            else {
                continue;
            };
            for item in overrides {
                if context.matches(&item["when"])? {
                    overlay(node, &item);
                    q.overrides
                        .push(json!({"modality":modality,"side":side,"when":item["when"]}));
                }
            }
        }
    }
    if let Value::Array(rules) = rules {
        for rule in rules {
            if context.matches(&rule["when"])? {
                scale(&mut q.rates, &rule["factor"])?;
                q.multipliers.push(rule);
            }
        }
    }
    Ok(q)
}
