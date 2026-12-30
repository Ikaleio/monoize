//! USD settlement engine over [`price_sheet`](crate::price_sheet) (`model-pricing.spec.md` §4–§8).
//!
//! This module is pure: it converts prices, usage and multipliers into a nano-USD charge plus a
//! version-3 billing breakdown. Persistence and balance mutation stay in the request handlers and
//! the active-probe scheduler.

mod models;
mod pictures;
mod tokens;
mod tools;

pub use models::Models;
pub use pictures::PictureRequest;
pub use tools::requested_tools;

use crate::model_price_store::ModelPriceRecord;
use crate::price_sheet;
use models::Work;
use monoize_core::exact_decimal::Multiplier;
use monoize_core::urp::{BuiltinTool, Node, Tier, TokenCounts, Usage};
use pictures::Pictures;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokens::{Terms, TokenCharge};

/// How the settled usage was obtained (MP-F3, MP-B5).
#[derive(Debug, Clone, Copy)]
pub enum SettledUsage<'a> {
    Reported(&'a Usage),
    /// Pass-through stream byte estimate (breakdown `estimated = true`).
    Estimated(&'a Usage),
    /// Missing usage settled free under `allow_free_when_missing_usage`
    /// (`free_reason = "missing_usage"`, zero token quantities).
    MissingFree,
}

impl<'a> SettledUsage<'a> {
    /// What the provider reported, which can be nothing at all.
    pub fn reported(usage: Option<&'a Usage>) -> Self {
        usage
            .filter(|usage| usage.has_counts())
            .map_or(Self::MissingFree, Self::Reported)
    }

    pub fn usage(&self) -> Option<&'a Usage> {
        match self {
            Self::Reported(usage) | Self::Estimated(usage) => Some(usage),
            Self::MissingFree => None,
        }
    }
}

/// All inputs of one settlement (MP-R7: resolved at preflight, reused here).
pub struct SettlementInputs<'a> {
    pub priced_at: jiff::Timestamp,
    pub search_context_size: Option<&'a str>,
    pub explicit_cache: bool,
    pub pictures: &'a PictureRequest,
    pub usage: SettledUsage<'a>,
    /// The complete answer, for tool calls that the usage does not count and for authors of images.
    pub output: &'a [Node],
    pub models: Models<'a>,
    /// The price of [`Models::asked`]. `None` = unpriced settlement under
    /// `allow_free_when_unpriced` (MP-F2).
    pub price: Option<&'a ModelPriceRecord>,
    /// Normalized served upstream model key (MP-R1).
    pub pricing_model_key: &'a str,
    /// The `tool_prices` system setting object (MP-T1).
    pub tool_prices: &'a Value,
    /// See [`requested_tools`].
    pub requested_tools: &'a [&'static str],
    /// The tier to bill, which is not always the one that the provider reported.
    pub service_tier: Option<&'a Tier>,
    pub region: Option<&'a str>,
    /// MP-G1/MP-G3: `None` for system-originated internal traffic.
    pub billing_group_id: Option<&'a str>,
    pub group_billing_ratio: Multiplier,
}

pub struct SettlementOutcome {
    pub final_charge_nano: i128,
    /// `billing_breakdown_json` version 3 (MP-B1).
    pub breakdown: Value,
    /// Models that did a part of the work but have no price. Their tokens were billed at the price
    /// of the model that the gateway asked for.
    pub unpriced_models: Vec<String>,
}

/// Settles one answer into a nano-USD charge and a version-3 breakdown (MP-C11, MP-B1).
///
/// `price_of` finds the prices of [`Models::others`]. Errors indicate arithmetic overflow or a
/// corrupted persisted price and map to HTTP 500 at call sites.
pub fn settle<'p>(
    inputs: &SettlementInputs<'_>,
    price_of: &dyn Fn(&str) -> Option<&'p ModelPriceRecord>,
) -> Result<SettlementOutcome, String> {
    // A price per image or per request needs no report.
    let no_tokens = Usage::default();
    let sheet = inputs.price.and_then(ModelPriceRecord::sheet);
    let is_fixed = sheet.is_some_and(|sheet| !price_sheet::needs_usage(sheet));
    let usage = inputs.usage.usage().or(is_fixed.then_some(&no_tokens));
    let (works, unpriced) = inputs.models.work(usage, inputs.output, price_of);
    let mut charged = Vec::with_capacity(works.len());
    for work in works {
        charged.push((charge_work(&work, inputs)?, work));
    }
    // The breakdown names one price at its top, that of the requested model if it did anything.
    let asked = |(_, work): &(TokenCharge, Work<'_, '_>)| work.other.is_none() && !work.is_apart;
    let asked = charged.iter().position(asked);
    let first = (!charged.is_empty()).then(|| charged.remove(asked.unwrap_or(0)));
    let main = first.as_ref().map(|(charge, _)| charge);
    let main_model = first.as_ref().and_then(|(_, work)| work.other);

    let quote = main.and_then(|charge| charge.quote.as_ref());
    let price = main_model.map(|(_, price)| price).or(inputs.price);
    let search_price = quote.and_then(|quote| quote.rates["web_search"].get("price"));
    let is_first_party = quote.is_some() && price.is_some_and(ModelPriceRecord::is_first_party);
    let search_pricing = match search_price {
        None if !is_first_party => tools::SearchPricing::Global,
        price => tools::SearchPricing::Model(price),
    };
    let used = usage.map_or(&[][..], |usage| &usage.tools);
    // A price for searches in the sheet means that the model searches by itself.
    let mut requested = inputs.requested_tools.to_vec();
    if search_price.is_some()
        && !requested.contains(&tools::WEB_SEARCH)
        && used.iter().any(|used| used.tool == BuiltinTool::WebSearch)
    {
        requested.push(tools::WEB_SEARCH);
    }
    let tools = tools::settle(
        &requested,
        used,
        inputs.output,
        inputs.tool_prices,
        search_pricing,
    )?;

    let mut items = Vec::new();
    let mut base = tools.total;
    let mut others = Vec::new();
    for (charge, work) in first.iter().chain(&charged) {
        base = base.checked_add(charge.total).ok_or("charge overflow")?;
        items.extend(charge.items.iter().cloned().map(|mut item| {
            if let Some(model) = work.model() {
                item["model"] = json!(model);
            }
            item
        }));
    }
    for (charge, work) in &charged {
        if let Some((model, price)) = work.other {
            let mut facts = price_facts(Some(price), charge);
            facts.insert("model".into(), json!(model));
            facts.insert("charge_nano".into(), json!(charge.total.to_string()));
            others.push(Value::Object(facts));
        }
    }
    let total = inputs
        .group_billing_ratio
        .checked_scale_i128(base)
        .ok_or("charge overflow")?;

    let free_reason = match (price, usage) {
        (None, _) => Some("unpriced"),
        (Some(_), None) => Some("missing_usage"),
        (Some(_), Some(_)) => None,
    };
    let nothing = TokenCharge::default();
    let mut breakdown = price_facts(price, main.unwrap_or(&nothing));
    let rest = json!({
        "version": 3,
        "pricing_model_key": main_model.map_or(inputs.pricing_model_key, |(model, _)| model),
        "token_line_items": items,
        "tool_line_items": tools.items,
        "unpriced_tool_classes": tools.unpriced,
        "service_tier": inputs.service_tier,
        "inference_geo": inputs.region,
        "billing_group_id": inputs.billing_group_id,
        "group_billing_ratio": inputs.group_billing_ratio.canonical(),
        "base_charge_nano": base.to_string(),
        "final_charge_nano": total.to_string(),
        "free_reason": free_reason,
        "estimated": matches!(inputs.usage, SettledUsage::Estimated(_)),
    });
    if let Value::Object(rest) = rest {
        breakdown.extend(rest);
    }
    if quote.is_some() {
        breakdown.insert("priced_at".into(), json!(inputs.priced_at));
        breakdown.insert("explicit_cache".into(), json!(inputs.explicit_cache));
    }
    if !others.is_empty() {
        breakdown.insert("other_models".into(), Value::Array(others));
    }
    if !unpriced.is_empty() {
        breakdown.insert("unpriced_models".into(), json!(unpriced));
    }
    Ok(SettlementOutcome {
        final_charge_nano: total,
        breakdown: Value::Object(breakdown),
        unpriced_models: unpriced.into_iter().map(str::to_owned).collect(),
    })
}

fn charge_work(work: &Work<'_, '_>, inputs: &SettlementInputs<'_>) -> Result<TokenCharge, String> {
    let price = work.other.map(|(_, price)| price).or(inputs.price);
    let terms = match work.is_apart {
        true => Terms::standard(inputs.priced_at),
        false => Terms {
            at: inputs.priced_at,
            service_tier: inputs.service_tier,
            region: inputs.region,
            search_context_size: inputs.search_context_size,
            explicit_cache: inputs.explicit_cache,
            pictures: Pictures::made(inputs.pictures, inputs.output),
        },
    };
    price.and_then(ModelPriceRecord::sheet).map_or_else(
        || Ok(TokenCharge::default()),
        |sheet| tokens::charge(sheet, &work.counts, &terms),
    )
}

/// A request that nobody sent, to try a sheet on.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub sheet: Value,
    #[serde(default)]
    counts: TokenCounts,
    #[serde(default)]
    images: Images,
    at: Option<jiff::Timestamp>,
    service_tier: Option<Tier>,
    region: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Images {
    input: u64,
    output: u64,
    quality: Option<String>,
    resolution: Option<String>,
}

impl Trial {
    /// What the sheet charges, before tools and the ratio of a group.
    pub fn charge(&self) -> Result<Value, String> {
        let request = PictureRequest {
            inputs: self.images.input,
            quality: self.images.quality.clone(),
            size: self.images.resolution.clone(),
        };
        let terms = Terms {
            service_tier: self.service_tier.as_ref(),
            region: self.region.as_deref(),
            pictures: Pictures {
                outputs: self.images.output,
                ..Pictures::asked(&request)
            },
            ..Terms::standard(self.at.unwrap_or_else(jiff::Timestamp::now))
        };
        let charge = tokens::charge(&self.sheet, &self.counts, &terms)?;
        let quote = charge.quote.unwrap_or_default();
        Ok(json!({
            "charge_nano": charge.total.to_string(),
            "line_items": charge.items,
            "overrides": quote.overrides,
            "multipliers": quote.multipliers,
        }))
    }
}

/// Which price a charge came from, and which parts of it applied.
fn price_facts(price: Option<&ModelPriceRecord>, charge: &TokenCharge) -> Map<String, Value> {
    let mut facts = Map::from_iter([
        (
            "billing_mode".into(),
            json!(price.and_then(ModelPriceRecord::sheet).map(|sheet| {
                match price_sheet::per_request(sheet) {
                    Some(_) => "per_request",
                    None if !price_sheet::needs_usage(sheet) => "per_image",
                    None => "per_token",
                }
            })),
        ),
        (
            "custom_price".into(),
            json!(price.is_some_and(|price| price.custom.is_some())),
        ),
        (
            "price_row_model_id".into(),
            json!(price.map(|price| &price.model_id)),
        ),
        ("applied_service_tier".into(), json!(charge.service_tier)),
        (
            "applied_geo_multiplier".into(),
            json!(charge.geo_multiplier.canonical()),
        ),
    ]);
    if let Some(quote) = &charge.quote {
        facts.extend([
            (
                "catalog_origin".into(),
                json!(
                    price
                        .filter(|price| price.is_first_party())
                        .map(|price| &price.origin)
                ),
            ),
            ("applied_overrides".into(), json!(quote.overrides)),
            ("applied_multipliers".into(), json!(quote.multipliers)),
        ]);
    }
    facts
}
