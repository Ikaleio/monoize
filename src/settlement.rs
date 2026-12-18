//! USD settlement engine over `model_prices` (`model-pricing.spec.md` §4–§8).
//!
//! This module is pure: it converts a resolved price snapshot, normalized
//! usage, tool prices, and multipliers into a nano-USD charge plus a
//! version-3 billing breakdown. Persistence and balance mutation stay in the
//! request handlers and the active-probe scheduler.

mod tokens;
use crate::catalog_pricing;
use crate::exact_decimal::Multiplier;
use crate::model_price_store::ModelPriceRecord;
use crate::urp;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Map, Value, json};
use tokens::TokenRates;

/// How the settled usage was obtained (MP-F3, MP-B5).
#[derive(Debug, Clone, Copy)]
pub enum SettledUsage<'a> {
    /// Normalized upstream usage was present.
    Reported(&'a urp::Usage),
    /// Pass-through stream byte estimate (breakdown `estimated = true`).
    Estimated(&'a urp::Usage),
    /// Missing usage settled free under `allow_free_when_missing_usage`
    /// (`free_reason = "missing_usage"`, zero token quantities).
    MissingFree,
}

impl<'a> SettledUsage<'a> {
    pub fn usage(&self) -> Option<&'a urp::Usage> {
        match self {
            Self::Reported(usage) | Self::Estimated(usage) => Some(usage),
            Self::MissingFree => None,
        }
    }
}

/// All inputs of one settlement (MP-R7: resolved at preflight, reused here).
pub struct SettlementInputs<'a> {
    pub priced_at: chrono::DateTime<chrono::Utc>,
    pub search_context_size: Option<&'a str>,
    pub explicit_cache: bool,
    pub usage: SettledUsage<'a>,
    /// Decoded terminal output for provider-native tool item counting (MP-T4).
    pub output: Option<&'a [urp::Node]>,
    /// `None` = unpriced settlement under `allow_free_when_unpriced` (MP-F2).
    pub price: Option<&'a ModelPriceRecord>,
    /// Normalized served upstream model key (MP-R1).
    pub pricing_model_key: &'a str,
    /// The `tool_prices` system setting object (MP-T1).
    pub tool_prices: &'a Value,
    /// Requested server-tool usage classes in request descriptor order.
    pub requested_tool_classes: &'a [String],
    pub service_tier: Option<&'a str>,
    pub inference_geo: Option<&'a str>,
    /// MP-G1/MP-G3: `None` for system-originated internal traffic.
    pub billing_group_id: Option<&'a str>,
    pub group_billing_ratio: Multiplier,
    pub channel_multiplier: Multiplier,
}

pub struct SettlementOutcome {
    pub final_charge_nano: i128,
    /// `billing_breakdown_json` version 3 (MP-B1).
    pub breakdown: Value,
}

fn canonical_service_tier_key(raw: &str) -> Option<String> {
    let key = raw.trim().to_ascii_lowercase();
    match key.as_str() {
        "" | "default" | "auto" | "standard" => None,
        "priority" | "fast" => Some("fast".to_string()),
        _ => Some(key),
    }
}

fn expr_tiers_array<'a>(expr: &'a Value, path: &str) -> Result<&'a Vec<Value>, String> {
    expr.get("tiers")
        .and_then(Value::as_array)
        .filter(|tiers| !tiers.is_empty())
        .ok_or_else(|| format!("{path} missing or empty"))
}

/// MP-R6: select `service_tiers[key].tiers` when present, else the standard table.
fn select_applied_tiers<'a>(
    expr: &'a Value,
    raw_service_tier: Option<&str>,
) -> Result<(Option<String>, &'a Vec<Value>), String> {
    let standard = expr_tiers_array(expr, "billing_expr.tiers")?;
    let Some(raw) = raw_service_tier else {
        return Ok((None, standard));
    };
    let Some(key) = canonical_service_tier_key(raw) else {
        return Ok((None, standard));
    };
    match expr
        .get("service_tiers")
        .and_then(Value::as_object)
        .and_then(|tables| tables.get(&key))
    {
        Some(table) => {
            let tiers =
                expr_tiers_array(table, &format!("billing_expr.service_tiers.{key}.tiers"))?;
            Ok((Some(key), tiers))
        }
        None => Ok((None, standard)),
    }
}

/// MP-C8: the applied tier is the first tier whose bound is `>= input_tokens`,
/// else the last tier.
fn select_tier(tiers: &[Value], input_tokens: u64) -> Result<(usize, &Map<String, Value>), String> {
    for (index, tier) in tiers.iter().enumerate() {
        let tier = tier
            .as_object()
            .ok_or_else(|| format!("billing_expr.tiers[{index}] is not an object"))?;
        match tier.get("when_input_tokens_lte").and_then(Value::as_u64) {
            Some(bound) if bound >= input_tokens => return Ok((index, tier)),
            Some(_) => continue,
            None => return Ok((index, tier)),
        }
    }
    let last = tiers.len() - 1;
    let tier = tiers[last]
        .as_object()
        .ok_or_else(|| format!("billing_expr.tiers[{last}] is not an object"))?;
    Ok((last, tier))
}

/// MP-C5: `trunc(per_request_usd * 1_000_000_000)`.
fn per_request_charge_nano(per_request_usd: &str) -> Result<i128, String> {
    let usd = Decimal::from_str_exact(per_request_usd)
        .map_err(|error| format!("stored per_request_usd is not exact decimal: {error}"))?;
    usd.checked_mul(Decimal::from(1_000_000_000u64))
        .map(|value| value.trunc())
        .and_then(|value| value.to_i128())
        .ok_or_else(|| "per-request charge overflow".to_string())
}

// ---------------------------------------------------------------------------
// Tool billing (§6)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolUnit {
    KCalls,
    Minute,
    Session,
}

impl ToolUnit {
    fn as_str(self) -> &'static str {
        match self {
            Self::KCalls => "1k_calls",
            Self::Minute => "minute",
            Self::Session => "session",
        }
    }
}

struct ToolPrice {
    usd: Decimal,
    usd_raw: String,
    per: ToolUnit,
    minimum_units: Option<u64>,
}

/// MP-T1..MP-T3: decode one `tool_prices` entry. A malformed persisted entry
/// behaves like a missing entry (fail-open, MP-T8).
fn parse_tool_price(entry: &Value) -> Option<ToolPrice> {
    match entry {
        Value::Number(number) => {
            let raw = number.to_string();
            let usd = Decimal::from_str_exact(&raw).ok()?;
            (!usd.is_sign_negative()).then_some(ToolPrice {
                usd,
                usd_raw: raw,
                per: ToolUnit::KCalls,
                minimum_units: None,
            })
        }
        Value::String(raw) => {
            let usd = Decimal::from_str_exact(raw).ok()?;
            (!usd.is_sign_negative()).then_some(ToolPrice {
                usd,
                usd_raw: raw.clone(),
                per: ToolUnit::KCalls,
                minimum_units: None,
            })
        }
        Value::Object(fields) => {
            let usd_raw = match fields.get("usd")? {
                Value::Number(number) => number.to_string(),
                Value::String(raw) => raw.clone(),
                _ => return None,
            };
            let usd = Decimal::from_str_exact(&usd_raw).ok()?;
            if usd.is_sign_negative() {
                return None;
            }
            let per = match fields.get("per").and_then(Value::as_str)? {
                "1k_calls" => ToolUnit::KCalls,
                "minute" => ToolUnit::Minute,
                "session" => ToolUnit::Session,
                _ => return None,
            };
            let minimum_units = fields.get("minimum_units").and_then(Value::as_u64);
            Some(ToolPrice {
                usd,
                usd_raw,
                per,
                minimum_units,
            })
        }
        _ => None,
    }
}

fn parse_u64_value(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|v| u64::try_from(v).ok()))
        .or_else(|| value.as_str().and_then(|s| s.parse::<u64>().ok()))
}

/// MP-T5: authoritative quantity for one usage class from normalized upstream
/// usage `extra_body`. Direct keys first, then provider-shaped containers.
fn authoritative_tool_quantity(usage: &urp::Usage, usage_class: &str) -> Option<u64> {
    let direct_keys = [
        usage_class.to_string(),
        format!("{usage_class}_requests"),
        format!("{usage_class}_calls"),
        format!("{usage_class}_billed_minutes"),
        format!("{usage_class}_minutes"),
        format!("{usage_class}_sessions"),
    ];
    for key in &direct_keys {
        if let Some(value) = usage.extra_body.get(key).and_then(parse_u64_value) {
            return Some(value);
        }
    }
    if let Some(obj) = usage
        .extra_body
        .get("server_tool_use")
        .and_then(Value::as_object)
    {
        if usage_class == "web_search" {
            let search = obj.get("web_search_requests").and_then(parse_u64_value);
            let fetch = obj.get("web_fetch_requests").and_then(parse_u64_value);
            if search.is_some() || fetch.is_some() {
                return Some(search.unwrap_or(0).saturating_add(fetch.unwrap_or(0)));
            }
        }
        let key = match usage_class {
            "web_search" => "web_search_requests",
            "code_execution_duration" => "code_execution_billed_minutes",
            "code_execution" => "code_execution_requests",
            _ => usage_class,
        };
        if let Some(value) = obj.get(key).and_then(parse_u64_value) {
            return Some(value);
        }
    }
    if let Some(obj) = usage
        .extra_body
        .get("server_side_tool_usage")
        .and_then(Value::as_object)
    {
        for key in [
            usage_class,
            &format!("{usage_class}_calls"),
            &format!("{usage_class}_requests"),
        ] {
            if let Some(value) = obj.get(key).and_then(parse_u64_value) {
                return Some(value);
            }
        }
    }
    None
}

/// MP-T4/MP-T5: count matching provider-native tool items in decoded output.
fn decoded_provider_item_count(output: Option<&[urp::Node]>, usage_class: &str) -> u64 {
    let Some(output) = output else {
        return 0;
    };
    output
        .iter()
        .filter(|node| match node {
            urp::Node::ProviderItem {
                item_type, body, ..
            } => {
                let server_tool_name = (item_type == "server_tool_use")
                    .then(|| body.get("name").and_then(Value::as_str))
                    .flatten();
                match usage_class {
                    "web_search" => {
                        item_type.contains("web_search")
                            || matches!(server_tool_name, Some("web_search" | "web_fetch"))
                    }
                    "file_search_tool_call" => item_type.contains("file_search"),
                    "x_search" => item_type.contains("x_search"),
                    "code_execution"
                    | "code_execution_duration"
                    | "code_interpreter_duration"
                    | "code_interpreter_session" => {
                        item_type.contains("code")
                            || item_type == "executableCode"
                            || matches!(
                                server_tool_name,
                                Some(
                                    "code_execution"
                                        | "bash_code_execution"
                                        | "text_editor_code_execution"
                                )
                            )
                    }
                    _ => false,
                }
            }
            _ => false,
        })
        .count() as u64
}

/// MP-T7 charge for one class.
fn tool_charge_nano(price: &ToolPrice, quantity: u64) -> Result<i128, String> {
    let scale = match price.per {
        // usd per 1000 calls: trunc(count * usd * 1e9 / 1000)
        ToolUnit::KCalls => Decimal::from(1_000_000u64),
        ToolUnit::Minute | ToolUnit::Session => Decimal::from(1_000_000_000u64),
    };
    Decimal::from(quantity)
        .checked_mul(price.usd)
        .and_then(|value| value.checked_mul(scale))
        .map(|value| value.trunc())
        .and_then(|value| value.to_i128())
        .ok_or_else(|| "tool charge overflow".to_string())
}

struct ToolSettlement {
    line_items: Vec<Value>,
    unpriced_tool_classes: Vec<String>,
    total: i128,
}

/// MP-T4..MP-T8: settle every actually used class; missing prices and missing
/// authoritative quantities fail open into `unpriced_tool_classes`.
fn settle_tools(
    usage: Option<&urp::Usage>,
    output: Option<&[urp::Node]>,
    tool_prices: &Value,
    requested_tool_classes: &[String],
) -> Result<ToolSettlement, String> {
    let mut line_items = Vec::new();
    let mut unpriced_tool_classes = Vec::new();
    let mut total = 0i128;
    let empty = Map::new();
    let prices = tool_prices.as_object().unwrap_or(&empty);
    for usage_class in requested_tool_classes {
        let authoritative = usage.and_then(|usage| authoritative_tool_quantity(usage, usage_class));
        let decoded_count = decoded_provider_item_count(output, usage_class);
        let actually_used = authoritative.is_some_and(|quantity| quantity > 0) || decoded_count > 0;
        if !actually_used {
            continue;
        }
        let Some(price) = prices.get(usage_class).and_then(parse_tool_price) else {
            unpriced_tool_classes.push(usage_class.clone());
            continue;
        };
        let quantity = match price.per {
            ToolUnit::KCalls => authoritative.unwrap_or(decoded_count),
            ToolUnit::Minute | ToolUnit::Session => match authoritative {
                Some(quantity) if quantity > 0 => quantity,
                // MP-T8: unit kinds requiring an authoritative quantity fail
                // open when upstream usage does not provide one.
                _ => {
                    unpriced_tool_classes.push(usage_class.clone());
                    continue;
                }
            },
        };
        if quantity == 0 {
            continue;
        }
        let billed_quantity = match (price.per, price.minimum_units) {
            (ToolUnit::Minute | ToolUnit::Session, Some(minimum)) => quantity.max(minimum),
            _ => quantity,
        };
        let charge = tool_charge_nano(&price, billed_quantity)?;
        line_items.push(json!({
            "usage_class": usage_class,
            "quantity": billed_quantity,
            "per": price.per.as_str(),
            "usd": price.usd_raw,
            "charge_nano": charge.to_string(),
        }));
        total = total
            .checked_add(charge)
            .ok_or_else(|| "tool charge overflow".to_string())?;
    }
    Ok(ToolSettlement {
        line_items,
        unpriced_tool_classes,
        total,
    })
}

// ---------------------------------------------------------------------------
// Settlement entry point
// ---------------------------------------------------------------------------

/// Settle one attempt into a nano-USD charge and a version-3 breakdown
/// (MP-C11, MP-B1). Errors indicate arithmetic overflow or a corrupted
/// persisted price and map to HTTP 500 at call sites.
pub fn settle(inputs: &SettlementInputs<'_>) -> Result<SettlementOutcome, String> {
    settle_with_svg_authors(inputs, &[])
}

pub fn settle_with_svg_authors(
    inputs: &SettlementInputs<'_>,
    authors: &[(&urp::SvgUsage, Option<&ModelPriceRecord>)],
) -> Result<SettlementOutcome, String> {
    let usage = inputs.usage.usage();
    let estimated = matches!(inputs.usage, SettledUsage::Estimated(_));

    let mut free_reason: Option<&str> = None;
    let mut billing_mode: Option<&str> = None;
    let mut price_row_model_id: Option<String> = None;
    let mut applied_tier_index: Option<usize> = None;
    let mut applied_service_tier: Option<String> = None;
    let mut applied_geo_multiplier = Multiplier::ONE;
    let mut token_line_items: Vec<Value> = Vec::new();
    let mut token_charge_nano = 0i128;
    let mut quote = None;

    match inputs.price {
        // MP-F2/MP-F5: unpriced free settlement takes precedence.
        None => {
            free_reason = Some("unpriced");
        }
        Some(price) => {
            billing_mode = Some(price.billing_mode.as_str());
            price_row_model_id = Some(price.model_id.clone());
            match usage {
                None => {
                    // MP-F3: missing usage settled free; zero token quantities.
                    free_reason = Some("missing_usage");
                }
                Some(usage) => match price.billing_mode.as_str() {
                    "catalog" => {
                        let cost = price.billing_expr.as_ref().ok_or("missing catalog price")?;
                        let context = catalog_pricing::Context {
                            at: inputs.priced_at,
                            tokens: usage.accounting().input_tokens,
                            service_tier: inputs.service_tier,
                            region: inputs.inference_geo,
                            search_context_size: inputs.search_context_size,
                        };
                        let resolved = catalog_pricing::quote(cost, &context)?;
                        for rule in &resolved.multipliers {
                            if rule["when"].get("service_tier").is_some() {
                                applied_service_tier =
                                    inputs.service_tier.and_then(canonical_service_tier_key);
                            }
                            if (rule["when"].get("region").is_some()
                                || rule["when"]["not"].get("region").is_some())
                                && let Some(factor) = rule["factor"]
                                    .as_str()
                                    .or_else(|| rule["factor"]["text"].as_str())
                            {
                                applied_geo_multiplier = applied_geo_multiplier
                                    .compose(Multiplier::parse(factor)?)
                                    .ok_or("regional multiplier overflow")?;
                            }
                        }
                        (token_line_items, token_charge_nano) =
                            TokenRates::catalog(&resolved.rates, inputs.explicit_cache)
                                .charge(usage)?;
                        quote = Some(resolved);
                    }
                    "per_token" => {
                        (token_line_items, token_charge_nano) =
                            TokenRates::manual(price).charge(usage)?;
                    }
                    "per_request" => {
                        let per_request_usd = price
                            .per_request_usd
                            .as_deref()
                            .ok_or_else(|| "per_request row without per_request_usd".to_string())?;
                        let charge = per_request_charge_nano(per_request_usd)?;
                        token_line_items.push(json!({
                            "usage_class": "per_request",
                            "quantity": 1,
                            "usd": per_request_usd,
                            "charge_nano": charge.to_string(),
                        }));
                        token_charge_nano = charge;
                    }
                    "tiered_expr" => {
                        let expr = price
                            .billing_expr
                            .as_ref()
                            .ok_or_else(|| "tiered_expr row without billing_expr".to_string())?;
                        let (service_key, tiers) = select_applied_tiers(expr, inputs.service_tier)?;
                        applied_service_tier = service_key;
                        let (index, tier) = select_tier(tiers, usage.accounting().input_tokens)?;
                        applied_tier_index = Some(index);
                        if let Some(raw) = inputs
                            .inference_geo
                            .and_then(|geo| expr.get("geo_multipliers")?.get(geo))
                            .and_then(Value::as_str)
                        {
                            applied_geo_multiplier = Multiplier::parse(raw)?;
                        }
                        (token_line_items, token_charge_nano) =
                            TokenRates::tier(tier, applied_geo_multiplier).charge(usage)?;
                    }
                    other => return Err(format!("unknown billing_mode `{other}`")),
                },
            }
        }
    }

    // MP-T9: tool charges apply in every billing mode and in free settlements.
    let mut catalog_tools;
    let mut requested_classes;
    let mut tool_prices = inputs.tool_prices;
    let mut classes = inputs.requested_tool_classes;
    if let Some(price) = quote
        .as_ref()
        .and_then(|q| q.rates["web_search"]["price"].as_str())
    {
        catalog_tools = inputs.tool_prices.clone();
        catalog_tools["web_search"] = json!(price);
        tool_prices = &catalog_tools;
        if !classes.iter().any(|c| c == "web_search")
            && usage
                .and_then(|u| authoritative_tool_quantity(u, "web_search"))
                .is_some()
        {
            requested_classes = classes.to_vec();
            requested_classes.push("web_search".into());
            classes = &requested_classes;
        }
    }
    let tools = settle_tools(usage, inputs.output, tool_prices, classes)?;

    let mut author_items = Vec::new();
    for &(author, price) in authors {
        let usage = urp::Usage {
            input_tokens: author.input_tokens,
            output_tokens: author.output_tokens,
            output_details: Some(urp::OutputDetails {
                reasoning_tokens: author.reasoning_tokens,
                ..Default::default()
            }),
            ..Default::default()
        };
        // Price the author independently. Apply the route multipliers once to the combined base charge.
        let author_inputs = SettlementInputs {
            usage: SettledUsage::Reported(&usage),
            output: None,
            price,
            pricing_model_key: &author.model,
            explicit_cache: false,
            search_context_size: None,
            requested_tool_classes: &[],
            service_tier: None,
            inference_geo: None,
            channel_multiplier: Multiplier::ONE,
            group_billing_ratio: Multiplier::ONE,
            ..*inputs
        };
        let charge = settle(&author_inputs)?;
        token_charge_nano = token_charge_nano
            .checked_add(charge.final_charge_nano)
            .ok_or("charge overflow")?;
        author_items.push(json!({"usage": author, "charge_nano": charge.final_charge_nano.to_string(), "token_line_items": charge.breakdown["token_line_items"], "free_reason": charge.breakdown["free_reason"]}));
    }

    let base_charge_nano = token_charge_nano
        .checked_add(tools.total)
        .ok_or_else(|| "charge overflow".to_string())?;
    // MP-C11: one exact composition, one final truncation toward zero.
    let composed = inputs
        .channel_multiplier
        .compose(inputs.group_billing_ratio)
        .ok_or_else(|| "multiplier composition overflow".to_string())?;
    let final_charge_nano = composed
        .checked_scale_i128(base_charge_nano)
        .ok_or_else(|| "charge overflow".to_string())?;

    let mut breakdown = json!({
        "version": 3,
        "billing_mode": billing_mode,
        "pricing_model_key": inputs.pricing_model_key,
        "price_row_model_id": price_row_model_id,
        "applied_tier_index": applied_tier_index,
        "applied_service_tier": applied_service_tier,
        "token_line_items": token_line_items,
        "tool_line_items": tools.line_items,
        "unpriced_tool_classes": tools.unpriced_tool_classes,
        "service_tier": inputs.service_tier,
        "inference_geo": inputs.inference_geo,
        "applied_geo_multiplier": applied_geo_multiplier.canonical(),
        "billing_group_id": inputs.billing_group_id,
        "group_billing_ratio": inputs.group_billing_ratio.canonical(),
        "channel_multiplier": inputs.channel_multiplier.canonical(),
        "base_charge_nano": base_charge_nano.to_string(),
        "final_charge_nano": final_charge_nano.to_string(),
        "free_reason": free_reason,
        "estimated": estimated,
    });

    if let Some(quoted) = quote {
        breakdown["priced_at"] = json!(inputs.priced_at);
        breakdown["explicit_cache"] = json!(inputs.explicit_cache);
        breakdown["catalog_origin"] = json!(inputs.price.map(|p| &p.raw_json));
        breakdown["applied_overrides"] = json!(quoted.overrides);
        breakdown["applied_multipliers"] = json!(quoted.multipliers);
    }
    if !author_items.is_empty() {
        breakdown["svg_authors"] = Value::Array(author_items);
    }
    Ok(SettlementOutcome {
        final_charge_nano,
        breakdown,
    })
}
