//! The one form of a price, which is that of models.dev v2: a price per medium and side, the
//! `overrides` that replace it under a condition, and the `multipliers` of the whole. A sheet stays
//! intact until the dispatch time, reported tier, region and usage are all known.
use crate::settings::validate_usd_decimal;
use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::Offset,
};
use rust_decimal::Decimal;
use serde_json::{Map, Value, json};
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
            | "search_context_size"
            | "quality"
            | "resolution" => {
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
                            s == "24:00" || s.len() == 5 && Time::strptime("%H:%M", s).is_ok()
                        }),
                        "utc_days" => matches!(
                            val.as_str(),
                            Some("mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun")
                        ),
                        "date" => val
                            .as_str()
                            .is_some_and(|s| Date::strptime("%Y-%m-%d", s).is_ok()),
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
                "unit" if child == PER_IMAGE => {}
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
    if let Some(price) = cost.get(PER_REQUEST) {
        decimal(price)?;
        return match cost.as_object().map(Map::len) {
            Some(1) => Ok(()),
            _ => Err("a price per request excludes every other price".into()),
        };
    }
    for name in MODALITIES {
        if let Some(part) = cost.get(name) {
            for (direction, rate) in part.as_object().ok_or("expected modality rates")? {
                if !matches!(direction.as_str(), "input" | "output") {
                    return Err(format!("unknown rate: {direction}"));
                }
                if name != "image" && rate.get("unit").is_some() {
                    return Err(format!(
                        "only images can have a price per image, not {name}"
                    ));
                }
                decimal(&rate["price"])?;
            }
        }
    }
    if let Some(search) = cost.get("web_search") {
        decimal(&search["price"])?;
        if search.get("unit").is_some() {
            return Err("searches have a price per 1K".into());
        }
    }
    let has_images = |side: &str| is_per_image(&cost["image"][side]);
    if needs_usage(cost) || !(has_images("input") || has_images("output")) {
        decimal(&cost["text"]["input"]["price"])?;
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
    pub at: Timestamp,
    pub tokens: u64,
    pub service_tier: Option<&'a str>,
    pub region: Option<&'a str>,
    pub search_context_size: Option<&'a str>,
    /// Of the images that the answer holds.
    pub quality: Option<&'a str>,
    pub resolution: Option<&'a str>,
}

// State Council holiday notices 2025 No. 7 and 2026 No. 10. Make-up
// Saturdays and Sundays still fail the separate weekday condition.
fn cn_holiday(at: Timestamp) -> Option<bool> {
    let day = at.in_tz("Asia/Shanghai").ok()?;
    let md = i16::from(day.month()) * 100 + i16::from(day.day());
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
pub(crate) fn calendar_available(cost: &Value, at: Timestamp) -> bool {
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

/// Price lists write `2K` as well as `2k`.
fn matches_name(actual: Option<&str>, term: &Value) -> bool {
    let is_same = |name: &Value| {
        let names = name.as_str().zip(actual);
        names.is_some_and(|(name, actual)| name.eq_ignore_ascii_case(actual))
    };
    match &term["in"] {
        Value::Array(names) => names.iter().any(is_same),
        _ => is_same(&term["equals"]),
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
                "utc_days" => matches_term(
                    &json!(self.at.strftime("%a").to_string().to_ascii_lowercase()),
                    term,
                ),
                "utc_hours" => matches_term(&json!(self.at.strftime("%H:%M").to_string()), term),
                "date" => matches_term(
                    &json!(Offset::UTC.to_datetime(self.at).date().to_string()),
                    term,
                ),
                "holiday" => {
                    cn_holiday(self.at).ok_or("CN holiday calendar out of range")?
                        && matches_term(&json!("CN"), term)
                }
                "batch" => matches_term(&json!(false), term),
                "search_context_size" => matches_term(&json!(self.search_context_size), term),
                "quality" => matches_name(self.quality, term),
                "resolution" => matches_name(self.resolution, term),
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

/// Also refuses numbers that no operator means.
pub(crate) fn validate_input(sheet: &Value) -> Result<(), String> {
    const MAX_FACTOR: Decimal = Decimal::ONE_THOUSAND;
    fn check(node: &Value, is_factor: bool) -> Result<(), String> {
        match node {
            Value::Object(members) => members
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "when" | "unit"))
                .try_for_each(|(key, child)| check(child, is_factor || key == "factor")),
            Value::Array(items) => items.iter().try_for_each(|item| check(item, is_factor)),
            // Official factors can have more digits than a price.
            Value::String(_) if is_factor => match decimal(node)? <= MAX_FACTOR {
                true => Ok(()),
                false => Err(format!("a multiplier must be at most {MAX_FACTOR}")),
            },
            Value::String(price) => validate_usd_decimal(price),
            _ => Ok(()),
        }
    }
    validate(sheet)?;
    check(sheet, false)
}

/// The only member of a sheet that charges for the request and not for its tokens.
pub(crate) const PER_REQUEST: &str = "per_request";

pub(crate) fn per_request(sheet: &Value) -> Option<&str> {
    sheet.get(PER_REQUEST)?.as_str()
}

/// The unit of a rate for images. Any other rate counts 1M tokens.
const PER_IMAGE: &str = "image";

pub(crate) fn is_per_image(rate: &Value) -> bool {
    rate["unit"] == PER_IMAGE
}

/// Whether a charge depends on the tokens that a provider reports.
pub(crate) fn needs_usage(sheet: &Value) -> bool {
    let has_tokens = |name: &str| {
        let sides = sheet[name].as_object().into_iter().flatten();
        sides.into_iter().any(|(_, rate)| !is_per_image(rate))
    };
    MODALITIES.into_iter().any(has_tokens)
}

/// Text prices without rules, as other gateways and older versions store them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Flat {
    pub input: String,
    pub output: Option<String>,
    pub reasoning: Option<String>,
    pub cache_read: Option<String>,
    pub cache_write: Option<String>,
    pub cache_write_30m: Option<String>,
    pub cache_write_1h: Option<String>,
    pub cache_write_12h: Option<String>,
}

impl Flat {
    /// Spells out what a missing price stands for. An override inherits a missing price from the
    /// base, while a tier of its own never did.
    pub fn filled(mut self) -> Self {
        let write = self.cache_write.get_or_insert_with(|| self.input.clone());
        for longer in [
            &mut self.cache_write_30m,
            &mut self.cache_write_1h,
            &mut self.cache_write_12h,
        ] {
            longer.get_or_insert_with(|| write.clone());
        }
        self.cache_read.get_or_insert_with(|| self.input.clone());
        let output = self.output.get_or_insert_with(|| self.input.clone());
        self.reasoning.get_or_insert_with(|| output.clone());
        self
    }

    /// The input and the output side of the text prices.
    pub fn sides(mut self) -> (Value, Value) {
        let has_longer = self.cache_write_30m.is_some()
            || self.cache_write_1h.is_some()
            || self.cache_write_12h.is_some();
        // Otherwise the price of a longer lifetime would stand in for the shortest one.
        if has_longer && self.cache_write.is_none() {
            self.cache_write = Some(self.input.clone());
        }
        let object = |members: Vec<(&str, Option<Value>)>| {
            let present = members.into_iter();
            let present = present.filter_map(|(key, value)| Some((key.to_owned(), value?)));
            Value::Object(present.collect())
        };
        let filled = |value: Value| {
            value
                .as_object()
                .is_some_and(|o| !o.is_empty())
                .then_some(value)
        };
        let write = object(vec![
            ("5m", self.cache_write.map(Value::String)),
            ("30m", self.cache_write_30m.map(Value::String)),
            ("1h", self.cache_write_1h.map(Value::String)),
            ("12h", self.cache_write_12h.map(Value::String)),
        ]);
        let cache = object(vec![
            ("read", self.cache_read.map(Value::String)),
            ("write", filled(write)),
        ]);
        let input = object(vec![
            ("price", Some(Value::String(self.input))),
            ("cache", filled(cache)),
        ]);
        let output = object(vec![
            ("price", self.output.map(Value::String)),
            ("reasoning", self.reasoning.map(Value::String)),
        ]);
        (input, output)
    }

    pub fn sheet(self) -> Value {
        let (input, output) = self.sides();
        let mut sheet = json!({ "text": { "input": input } });
        if output.get("price").is_some() {
            sheet["text"]["output"] = output;
        }
        sheet
    }
}
