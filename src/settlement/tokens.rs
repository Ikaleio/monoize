//! The price of the tokens of one model.

use crate::catalog_pricing::{self, Quote};
use crate::exact_decimal::Multiplier;
use crate::model_price_store::ModelPriceRecord;
use crate::urp::{MediumCounts, Tier, TokenCounts};
use jiff::Timestamp;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Map, Value, json};

/// What decides a price besides the number of tokens.
#[derive(Clone, Copy)]
pub(super) struct Terms<'a> {
    pub at: Timestamp,
    pub service_tier: Option<&'a Tier>,
    pub region: Option<&'a str>,
    pub search_context_size: Option<&'a str>,
    pub explicit_cache: bool,
}

impl Terms<'_> {
    pub fn standard(at: Timestamp) -> Self {
        Self {
            at,
            service_tier: None,
            region: None,
            search_context_size: None,
            explicit_cache: false,
        }
    }
}

/// The charge, and how the price table led to it.
#[derive(Default)]
pub(super) struct TokenCharge {
    pub items: Vec<Value>,
    pub total: i128,
    pub tier_index: Option<usize>,
    pub service_tier: Option<String>,
    pub geo_multiplier: Multiplier,
    /// Present for a catalog price.
    pub quote: Option<Quote>,
}

pub(super) fn charge(
    price: &ModelPriceRecord,
    counts: &TokenCounts,
    terms: &Terms<'_>,
) -> Result<TokenCharge, String> {
    match price.billing_mode.as_str() {
        "catalog" => by_catalog(price, counts, terms),
        "per_token" => {
            let (items, total) = TokenRates::manual(price).charge(counts)?;
            Ok(TokenCharge {
                items,
                total,
                ..TokenCharge::default()
            })
        }
        "per_request" => by_request(price),
        "tiered_expr" => by_tiers(price, counts, terms),
        other => Err(format!("unknown billing_mode `{other}`")),
    }
}

fn by_catalog(
    price: &ModelPriceRecord,
    counts: &TokenCounts,
    terms: &Terms<'_>,
) -> Result<TokenCharge, String> {
    let cost = price.billing_expr.as_ref().ok_or("missing catalog price")?;
    let quote = catalog_pricing::quote(
        cost,
        &catalog_pricing::Context {
            at: terms.at,
            tokens: counts.input.unwrap_or(0),
            service_tier: terms.service_tier.map(Tier::as_str),
            region: terms.region,
            search_context_size: terms.search_context_size,
        },
    )?;
    let mut charge = TokenCharge::default();
    for rule in &quote.multipliers {
        if rule["when"].get("service_tier").is_some() {
            charge.service_tier = terms.service_tier.and_then(price_table_key);
        }
        if (rule["when"].get("region").is_some() || rule["when"]["not"].get("region").is_some())
            && let Some(factor) = rule["factor"]
                .as_str()
                .or_else(|| rule["factor"]["text"].as_str())
        {
            charge.geo_multiplier = charge
                .geo_multiplier
                .compose(Multiplier::parse(factor)?)
                .ok_or("regional multiplier overflow")?;
        }
    }
    (charge.items, charge.total) =
        TokenRates::catalog(&quote.rates, terms.explicit_cache).charge(counts)?;
    charge.quote = Some(quote);
    Ok(charge)
}

fn by_request(price: &ModelPriceRecord) -> Result<TokenCharge, String> {
    let raw = price
        .per_request_usd
        .as_deref()
        .ok_or("per_request row without per_request_usd")?;
    let usd = Decimal::from_str_exact(raw)
        .map_err(|error| format!("stored per_request_usd is not exact decimal: {error}"))?;
    let total = usd
        .checked_mul(Decimal::from(1_000_000_000u64))
        .and_then(|value| value.trunc().to_i128())
        .ok_or("per-request charge overflow")?;
    let items = vec![json!({
        "usage_class": "per_request",
        "quantity": 1,
        "usd": raw,
        "charge_nano": total.to_string(),
    })];
    Ok(TokenCharge {
        items,
        total,
        ..TokenCharge::default()
    })
}

fn by_tiers(
    price: &ModelPriceRecord,
    counts: &TokenCounts,
    terms: &Terms<'_>,
) -> Result<TokenCharge, String> {
    let expr = price
        .billing_expr
        .as_ref()
        .ok_or("tiered_expr row without billing_expr")?;
    let mut charge = TokenCharge::default();
    let mut tiers = tiers_of(expr, "billing_expr.tiers")?;
    if let Some(key) = terms.service_tier.and_then(price_table_key)
        && let Some(table) = expr
            .get("service_tiers")
            .and_then(|tables| tables.get(&key))
    {
        tiers = tiers_of(table, &format!("billing_expr.service_tiers.{key}.tiers"))?;
        charge.service_tier = Some(key);
    }
    let (index, tier) = select_tier(tiers, counts.input.unwrap_or(0))?;
    charge.tier_index = Some(index);
    if let Some(raw) = terms
        .region
        .and_then(|region| expr.get("geo_multipliers")?.get(region)?.as_str())
    {
        charge.geo_multiplier = Multiplier::parse(raw)?;
    }
    (charge.items, charge.total) = TokenRates::tier(tier, charge.geo_multiplier).charge(counts)?;
    Ok(charge)
}

/// The name of a tier in the stored price tables. `None` stands for the standard price.
fn price_table_key(tier: &Tier) -> Option<String> {
    match tier {
        Tier::Auto | Tier::Standard => None,
        Tier::Priority => Some("fast".to_owned()),
        tier => Some(tier.as_str().trim().to_ascii_lowercase()).filter(|key| !key.is_empty()),
    }
}

fn tiers_of<'a>(table: &'a Value, path: &str) -> Result<&'a [Value], String> {
    table
        .get("tiers")
        .and_then(Value::as_array)
        .filter(|tiers| !tiers.is_empty())
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{path} missing or empty"))
}

/// The first tier whose bound holds the input, or else the last one.
fn select_tier(tiers: &[Value], input: u64) -> Result<(usize, &Map<String, Value>), String> {
    let index = tiers
        .iter()
        .position(|tier| {
            let bound = tier.get("when_input_tokens_lte").and_then(Value::as_u64);
            bound.is_none_or(|bound| input <= bound)
        })
        .unwrap_or(tiers.len() - 1);
    let tier = tiers[index].as_object();
    Ok((
        index,
        tier.ok_or_else(|| format!("billing_expr.tiers[{index}] is not an object"))?,
    ))
}

/// All token billing modes share the same quantity splits, fallback rules,
/// rounding and charge arithmetic. Missing prices differ from explicit zero.
#[derive(Default)]
struct TokenRates<'a> {
    input: Option<&'a str>,
    output: Option<&'a str>,
    reasoning: Option<&'a str>,
    read: Option<&'a str>,
    write: Option<&'a str>,
    write_1h: Option<&'a str>,
    write_30m: Option<&'a str>,
    write_12h: Option<&'a str>,
    media: Option<&'a Value>,
    geo: Multiplier,
}

impl<'a> TokenRates<'a> {
    fn manual(row: &'a ModelPriceRecord) -> Self {
        Self {
            input: row.input_usd_per_1m.as_deref(),
            output: row.output_usd_per_1m.as_deref(),
            reasoning: row.reasoning_usd_per_1m.as_deref(),
            read: row.cache_read_usd_per_1m.as_deref(),
            write: row.cache_write_usd_per_1m.as_deref(),
            write_1h: row.cache_write_1h_usd_per_1m.as_deref(),
            write_30m: row.cache_write_30m_usd_per_1m.as_deref(),
            write_12h: row.cache_write_12h_usd_per_1m.as_deref(),
            ..Default::default()
        }
    }

    fn tier(tier: &'a Map<String, Value>, geo: Multiplier) -> Self {
        let get = |key: &str| tier.get(key).and_then(Value::as_str);
        Self {
            input: get("input_usd_per_1m"),
            output: get("output_usd_per_1m"),
            reasoning: get("reasoning_usd_per_1m"),
            read: get("cache_read_usd_per_1m"),
            write: get("cache_write_usd_per_1m"),
            write_1h: get("cache_write_1h_usd_per_1m"),
            write_30m: get("cache_write_30m_usd_per_1m"),
            write_12h: get("cache_write_12h_usd_per_1m"),
            geo,
            ..Default::default()
        }
    }

    fn catalog(rates: &'a Value, explicit: bool) -> Self {
        let text = &rates["text"];
        let cache = &text["input"]["cache"];
        let cache_rate = |key: &str| {
            let base = cache.get(key);
            let marked = cache["explicit"].get(key);
            if explicit {
                marked.or(base)
            } else {
                base.or(marked)
            }
        };
        let write = cache_rate("write").unwrap_or(&Value::Null);
        Self {
            input: text["input"]["price"].as_str(),
            output: text["output"]["price"].as_str(),
            reasoning: text["output"]["reasoning"].as_str(),
            read: cache_rate("read").and_then(Value::as_str),
            write: write
                .as_str()
                .or_else(|| write["5m"].as_str())
                .or_else(|| write["30m"].as_str()),
            write_1h: write["1h"].as_str(),
            write_30m: write["30m"].as_str(),
            write_12h: write["12h"].as_str(),
            media: Some(rates),
            ..Default::default()
        }
    }

    fn charge(&self, counts: &TokenCounts) -> Result<(Vec<Value>, i128), String> {
        let mut rest = TokenQuantities::of(counts);
        let input = self.input.ok_or("missing token input price")?;
        let output = self.output.unwrap_or(input);
        let write = self.write.unwrap_or(input);
        let mut lines = TokenLines::default();
        if let Some(rates) = self.media {
            self.charge_media(counts, rates, &mut rest, &mut lines)?;
        }
        for (class, quantity, rate) in [
            ("input_uncached", rest.input_uncached, input),
            ("cache_read", rest.cache_read, self.read.unwrap_or(input)),
            ("cache_write", rest.cache_write, write),
            (
                "cache_write_1h",
                rest.cache_write_1h,
                self.write_1h.unwrap_or(write),
            ),
            (
                "cache_write_30m",
                rest.cache_write_30m,
                self.write_30m.unwrap_or(write),
            ),
            (
                "cache_write_12h",
                rest.cache_write_12h,
                self.write_12h.unwrap_or(write),
            ),
            ("output", rest.output_plain, output),
            (
                "reasoning_output",
                rest.reasoning,
                self.reasoning.unwrap_or(output),
            ),
        ] {
            lines.push(class, None, quantity, rate, self.geo)?;
        }
        Ok((lines.items, lines.total))
    }

    // The totals include these counts. Debit each one before
    // billing the remaining tokens at text prices.
    fn charge_media(
        &self,
        counts: &TokenCounts,
        rates: &Value,
        rest: &mut TokenQuantities,
        lines: &mut TokenLines,
    ) -> Result<(), String> {
        type Field = fn(&MediumCounts) -> Option<u64>;
        let media: [(&str, Field); 3] = [
            ("image", |counts| counts.image),
            ("audio", |counts| counts.audio),
            ("video", |counts| counts.video),
        ];
        for (name, field) in media {
            let part = &rates[name];
            if !part.is_object() {
                continue;
            }
            let count =
                |counts: &Option<MediumCounts>| counts.as_ref().and_then(field).unwrap_or(0);
            let read = count(&counts.cache_read_by_medium);
            let uncached = count(&counts.input_by_medium).saturating_sub(read);
            let output = if self.output.is_none()
                && counts.output_by_medium.is_none()
                && part["output"]["price"].is_string()
            {
                rest.output_plain
            } else {
                count(&counts.output_by_medium)
            };
            let base = part["input"]["price"].as_str();
            let cached = part["input"]["cache"]["read"].as_str().or(base);
            for (class, quantity, left, raw) in [
                ("input_uncached", uncached, &mut rest.input_uncached, base),
                ("cache_read", read, &mut rest.cache_read, cached),
                (
                    "output",
                    output,
                    &mut rest.output_plain,
                    part["output"]["price"].as_str(),
                ),
            ] {
                let Some(raw) = raw else { continue };
                let quantity = quantity.min(*left);
                *left -= quantity;
                lines.push(class, Some(name), quantity, raw, Multiplier::ONE)?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct TokenLines {
    items: Vec<Value>,
    total: i128,
}

impl TokenLines {
    fn push(
        &mut self,
        class: &str,
        medium: Option<&str>,
        quantity: u64,
        raw: &str,
        geo: Multiplier,
    ) -> Result<(), String> {
        if quantity == 0 {
            return Ok(());
        }
        let rate =
            Decimal::from_str_exact(raw).map_err(|e| format!("invalid {class} rate: {e}"))?;
        let rate = geo
            .checked_scale_decimal(rate)
            .ok_or("adjusted rate overflow")?;
        let charge = line_charge_nano(quantity, &rate)?;
        let exact_rate = if geo == Multiplier::ONE {
            raw.to_owned()
        } else {
            rate.normalize().to_string()
        };
        let mut item = json!({
            "usage_class": class,
            "quantity": quantity,
            "usd_per_1m": exact_rate,
            "charge_nano": charge.to_string(),
        });
        if let Some(name) = medium {
            item["modality"] = json!(name);
        }
        self.items.push(item);
        self.total = self
            .total
            .checked_add(charge)
            .ok_or("token charge overflow")?;
        Ok(())
    }
}

/// The counts split into parts with a price of their own (MP-C1, MP-C2).
struct TokenQuantities {
    input_uncached: u64,
    cache_read: u64,
    /// Writes for five minutes, and those whose lifetime nobody reported.
    cache_write: u64,
    cache_write_1h: u64,
    cache_write_30m: u64,
    cache_write_12h: u64,
    output_plain: u64,
    reasoning: u64,
}

impl TokenQuantities {
    fn of(counts: &TokenCounts) -> Self {
        let count = |count: Option<u64>| count.unwrap_or(0);
        let cache_read = count(counts.cache_read);
        let cache_write_1h = count(counts.cache_write_1h);
        let cache_write_30m = count(counts.cache_write_30m);
        let cache_write_12h = count(counts.cache_write_12h);
        let longer = cache_write_1h
            .saturating_add(cache_write_30m)
            .saturating_add(cache_write_12h);
        // A provider can report the lifetimes without their sum.
        let written =
            count(counts.cache_write).max(longer.saturating_add(count(counts.cache_write_5m)));
        let reasoning = count(counts.reasoning);
        Self {
            input_uncached: count(counts.input)
                .saturating_sub(cache_read)
                .saturating_sub(written),
            cache_read,
            cache_write: written - longer,
            cache_write_1h,
            cache_write_30m,
            cache_write_12h,
            output_plain: count(counts.output).saturating_sub(reasoning),
            reasoning,
        }
    }
}

/// MP-C3: `trunc(quantity * usd_per_1m * 1000)` per line item.
fn line_charge_nano(quantity: u64, usd_per_1m: &Decimal) -> Result<i128, String> {
    Decimal::from(quantity)
        .checked_mul(*usd_per_1m)
        .and_then(|value| value.checked_mul(Decimal::from(1000u32)))
        .and_then(|value| value.trunc().to_i128())
        .ok_or_else(|| "token charge overflow".to_string())
}
