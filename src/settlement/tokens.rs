//! The price of the tokens of one model.

use super::pictures::Pictures;
use crate::price_sheet::{self, Quote};
use jiff::Timestamp;
use monoize_core::exact_decimal::Multiplier;
use monoize_core::urp::{MediumCounts, Tier, TokenCounts};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};

/// What decides a price besides the number of tokens.
#[derive(Clone, Copy)]
pub(super) struct Terms<'a> {
    pub at: Timestamp,
    pub service_tier: Option<&'a Tier>,
    pub region: Option<&'a str>,
    pub search_context_size: Option<&'a str>,
    pub explicit_cache: bool,
    pub pictures: Pictures<'a>,
}

impl Terms<'_> {
    pub fn standard(at: Timestamp) -> Self {
        Self {
            at,
            service_tier: None,
            region: None,
            search_context_size: None,
            explicit_cache: false,
            pictures: Pictures::default(),
        }
    }
}

/// The charge, and how the sheet led to it.
#[derive(Default)]
pub(super) struct TokenCharge {
    pub items: Vec<Value>,
    pub total: i128,
    pub service_tier: Option<String>,
    pub geo_multiplier: Multiplier,
    /// Absent for a price per request.
    pub quote: Option<Quote>,
}

pub(super) fn charge(
    sheet: &Value,
    counts: &TokenCounts,
    terms: &Terms<'_>,
) -> Result<TokenCharge, String> {
    if let Some(price) = price_sheet::per_request(sheet) {
        return by_request(price);
    }
    let quote = price_sheet::quote(
        sheet,
        &price_sheet::Context {
            at: terms.at,
            tokens: counts.input.unwrap_or(0),
            service_tier: terms.service_tier.map(Tier::as_str),
            region: terms.region,
            search_context_size: terms.search_context_size,
            quality: terms.pictures.quality,
            resolution: terms.pictures.resolution,
        },
    )?;
    let mut charge = TokenCharge::default();
    let mut rules = quote.multipliers.iter().chain(&quote.overrides);
    if rules.any(|rule| rule["when"].get("service_tier").is_some()) {
        charge.service_tier = terms.service_tier.and_then(tier_name);
    }
    for rule in &quote.multipliers {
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
        TokenRates::of(&quote.rates, terms.explicit_cache).charge(counts, &terms.pictures)?;
    charge.quote = Some(quote);
    Ok(charge)
}

fn by_request(raw: &str) -> Result<TokenCharge, String> {
    let usd = Decimal::from_str_exact(raw)
        .map_err(|error| format!("the price per request is not exact: {error}"))?;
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

/// The tier that a breakdown names. `None` stands for the standard price.
fn tier_name(tier: &Tier) -> Option<String> {
    match tier {
        Tier::Auto | Tier::Standard => None,
        Tier::Priority => Some("fast".to_owned()),
        tier => Some(tier.as_str().trim().to_ascii_lowercase()).filter(|key| !key.is_empty()),
    }
}

/// The rates of one answer. A missing price differs from an explicit zero.
struct TokenRates<'a> {
    input: Option<&'a str>,
    output: Option<&'a str>,
    reasoning: Option<&'a str>,
    read: Option<&'a str>,
    write: Option<&'a str>,
    write_1h: Option<&'a str>,
    write_30m: Option<&'a str>,
    write_12h: Option<&'a str>,
    media: &'a Value,
}

impl<'a> TokenRates<'a> {
    fn of(rates: &'a Value, explicit: bool) -> Self {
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
            media: rates,
        }
    }

    fn charge(
        &self,
        counts: &TokenCounts,
        pictures: &Pictures<'_>,
    ) -> Result<(Vec<Value>, i128), String> {
        let mut rest = TokenQuantities::of(counts);
        let mut lines = TokenLines::default();
        self.charge_pictures(counts, pictures, &mut rest, &mut lines)?;
        if !price_sheet::needs_usage(self.media) {
            return Ok((lines.items, lines.total));
        }
        let input = self.input.ok_or("missing token input price")?;
        let output = self.output.unwrap_or(input);
        let write = self.write.unwrap_or(input);
        self.charge_media(counts, &mut rest, &mut lines)?;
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
            lines.push(class, None, quantity, rate)?;
        }
        Ok((lines.items, lines.total))
    }

    /// Images with a price per piece. The price covers the tokens that they consist of.
    fn charge_pictures(
        &self,
        counts: &TokenCounts,
        pictures: &Pictures<'_>,
        rest: &mut TokenQuantities,
        lines: &mut TokenLines,
    ) -> Result<(), String> {
        let image = |counts: &Option<MediumCounts>| counts.as_ref().and_then(|counts| counts.image);
        let read = image(&counts.cache_read_by_medium).unwrap_or(0);
        let written = match &counts.output_by_medium {
            Some(media) => media.image.unwrap_or(0),
            None => rest.output_plain,
        };
        let input = image(&counts.input_by_medium).unwrap_or(0);
        for (side, class, quantity, covered) in [
            (
                "input",
                "input_uncached",
                pictures.inputs,
                [
                    (&mut rest.input_uncached, input.saturating_sub(read)),
                    (&mut rest.cache_read, read),
                ],
            ),
            (
                "output",
                "output",
                pictures.outputs,
                [(&mut rest.output_plain, written), (&mut 0, 0)],
            ),
        ] {
            let rate = &self.media["image"][side];
            if !price_sheet::is_per_image(rate) {
                continue;
            }
            for (left, tokens) in covered {
                *left = left.saturating_sub(tokens);
            }
            lines.push_pictures(class, quantity, rate["price"].as_str().unwrap_or_default())?;
        }
        Ok(())
    }

    // The totals include these counts. Debit each one before
    // billing the remaining tokens at text prices.
    fn charge_media(
        &self,
        counts: &TokenCounts,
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
            let part = &self.media[name];
            if !part.is_object() {
                continue;
            }
            let count =
                |counts: &Option<MediumCounts>| counts.as_ref().and_then(field).unwrap_or(0);
            let read = count(&counts.cache_read_by_medium);
            let uncached = count(&counts.input_by_medium).saturating_sub(read);
            let price = |side: &str| {
                let rate = &part[side];
                rate["price"]
                    .as_str()
                    .filter(|_| !price_sheet::is_per_image(rate))
            };
            let output = if self.output.is_none()
                && counts.output_by_medium.is_none()
                && price("output").is_some()
            {
                rest.output_plain
            } else {
                count(&counts.output_by_medium)
            };
            let base = price("input");
            let cached = part["input"]["cache"]["read"].as_str().or(base);
            for (class, quantity, left, raw) in [
                ("input_uncached", uncached, &mut rest.input_uncached, base),
                ("cache_read", read, &mut rest.cache_read, cached),
                ("output", output, &mut rest.output_plain, price("output")),
            ] {
                let Some(raw) = raw else { continue };
                let quantity = quantity.min(*left);
                *left -= quantity;
                lines.push(class, Some(name), quantity, raw)?;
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
    ) -> Result<(), String> {
        if quantity == 0 {
            return Ok(());
        }
        let rate =
            Decimal::from_str_exact(raw).map_err(|e| format!("invalid {class} rate: {e}"))?;
        let charge = line_charge_nano(quantity, &rate)?;
        let mut item = json!({
            "usage_class": class,
            "quantity": quantity,
            "usd_per_1m": raw,
            "charge_nano": charge.to_string(),
        });
        if let Some(name) = medium {
            item["modality"] = json!(name);
        }
        self.add(item, charge)
    }

    fn push_pictures(&mut self, class: &str, quantity: u64, usd: &str) -> Result<(), String> {
        if quantity == 0 {
            return Ok(());
        }
        let charge = Decimal::from_str_exact(usd)
            .map_err(|error| format!("invalid price per image: {error}"))?
            .checked_mul(Decimal::from(1_000_000_000u64))
            .and_then(|price| price.checked_mul(Decimal::from(quantity)))
            .and_then(|charge| charge.trunc().to_i128())
            .ok_or("charge overflow")?;
        let item = json!({
            "usage_class": class,
            "modality": "image",
            "quantity": quantity,
            "usd": usd,
            "per": "image",
            "charge_nano": charge.to_string(),
        });
        self.add(item, charge)
    }

    fn add(&mut self, item: Value, charge: i128) -> Result<(), String> {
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
