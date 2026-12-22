use super::*;

#[cfg(test)]
mod tests;

/// All token billing modes share the same quantity splits, fallback rules,
/// rounding and charge arithmetic. Missing prices differ from explicit zero.
#[derive(Default)]
pub(super) struct TokenRates<'a> {
    input: Option<&'a str>,
    output: Option<&'a str>,
    reasoning: Option<&'a str>,
    read: Option<&'a str>,
    write: Option<&'a str>,
    write_1h: Option<&'a str>,
    write_30m: Option<&'a str>,
    write_12h: Option<&'a str>,
    modalities: Option<&'a Value>,
    geo: Multiplier,
}

impl<'a> TokenRates<'a> {
    pub(super) fn manual(row: &'a ModelPriceRecord) -> Self {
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

    pub(super) fn tier(tier: &'a Map<String, Value>, geo: Multiplier) -> Self {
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

    pub(super) fn catalog(rates: &'a Value, explicit: bool) -> Self {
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
            modalities: Some(rates),
            ..Default::default()
        }
    }

    pub(super) fn charge(&self, usage: &urp::Usage) -> Result<(Vec<Value>, i128), String> {
        let usage = usage.accounting();
        let mut rest = token_quantities(&usage);
        let input = self.input.ok_or("missing token input price")?;
        let output = self.output.unwrap_or(input);
        let write = self.write.unwrap_or(input);
        let mut lines = TokenLines::default();
        if let Some(rates) = self.modalities {
            self.charge_modalities(&usage, rates, &mut rest, &mut lines)?;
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

    // Usage totals include these subtotals. Debit each bucket before
    // billing the remaining tokens at text prices.
    fn charge_modalities(
        &self,
        usage: &urp::Usage,
        rates: &Value,
        rest: &mut TokenQuantities,
        lines: &mut TokenLines,
    ) -> Result<(), String> {
        let details = usage.input_details.as_ref();
        let outputs = usage
            .output_details
            .as_ref()
            .and_then(|d| d.modality_breakdown.as_ref());
        for name in ["image", "audio", "video"] {
            let part = &rates[name];
            if !part.is_object() {
                continue;
            }
            let read = modality_count(
                details.and_then(|d| d.cache_read_modality_breakdown.as_ref()),
                name,
            );
            let uncached =
                modality_count(details.and_then(|d| d.modality_breakdown.as_ref()), name)
                    .saturating_sub(read);
            let output = if self.output.is_none()
                && outputs.is_none()
                && part["output"]["price"].is_string()
            {
                rest.output_plain
            } else {
                modality_count(outputs, name)
            };
            let base = part["input"]["price"].as_str();
            let cached = part["input"]["cache"]["read"].as_str().or(base);
            for (class, qty, left, raw) in [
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
                let qty = qty.min(*left);
                if qty == 0 {
                    continue;
                }
                *left -= qty;

                lines.push(class, Some(name), qty, raw, Multiplier::ONE)?;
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
        modality: Option<&str>,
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
        let charge = token_line_charge_nano(quantity, &rate)?;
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
        if let Some(name) = modality {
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

fn modality_count(detail: Option<&urp::ModalityBreakdown>, name: &str) -> u64 {
    detail
        .and_then(|d| match name {
            "image" => d.image_tokens,
            "audio" => d.audio_tokens,
            "video" => d.video_tokens,
            _ => None,
        })
        .unwrap_or_default()
}

/// MP-C1/MP-C2 token quantities from normalized usage.
struct TokenQuantities {
    input_uncached: u64,
    cache_read: u64,
    /// `cache_w_5m` plus any unsplit aggregate remainder (MP-C2).
    cache_write: u64,
    cache_write_1h: u64,
    cache_write_30m: u64,
    cache_write_12h: u64,
    output_plain: u64,
    reasoning: u64,
}

fn token_quantities(usage: &urp::Usage) -> TokenQuantities {
    let details = usage.input_details.as_ref();
    let cache_read = details.map(|d| d.cache_read_tokens).unwrap_or(0);
    let cache_w_5m = details.map(|d| d.cache_creation_5m_tokens).unwrap_or(0);
    let cache_w_1h = details.map(|d| d.cache_creation_1h_tokens).unwrap_or(0);
    let cache_w_agg = details.map(|d| d.cache_creation_tokens).unwrap_or(0);
    let split = details.and_then(|d| d.cache_write_tokens_details.as_ref());
    let cache_write_30m = split.map_or(0, |s| s.ttl_30m_tokens);
    let cache_write_12h = split.map_or(0, |s| s.ttl_12h_tokens);
    let unsplit = cache_w_agg
        .saturating_sub(cache_w_5m)
        .saturating_sub(cache_w_1h)
        .saturating_sub(cache_write_30m)
        .saturating_sub(cache_write_12h);
    let input_uncached = usage
        .input_tokens
        .saturating_sub(cache_read)
        .saturating_sub(cache_w_agg);
    let reasoning = usage
        .output_details
        .as_ref()
        .map(|d| d.reasoning_tokens)
        .unwrap_or(0);
    let output_plain = usage.billable_output_tokens().saturating_sub(reasoning);
    TokenQuantities {
        input_uncached,
        cache_read,
        cache_write: cache_w_5m.saturating_add(unsplit),
        cache_write_1h: cache_w_1h,
        cache_write_30m,
        cache_write_12h,
        output_plain,
        reasoning,
    }
}

/// MP-C3: `trunc(quantity * usd_per_1m * 1000)` per line item.
fn token_line_charge_nano(quantity: u64, usd_per_1m: &Decimal) -> Result<i128, String> {
    Decimal::from(quantity)
        .checked_mul(*usd_per_1m)
        .and_then(|value| value.checked_mul(Decimal::from(1000u32)))
        .map(|value| value.trunc())
        .and_then(|value| value.to_i128())
        .ok_or_else(|| "token charge overflow".to_string())
}
