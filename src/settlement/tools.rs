//! Provider tools that are billed apart from tokens (MP-T1 to MP-T9).

use crate::urp::{
    BuiltinCall, BuiltinTool, Executor, Kind, Node, Protocol, Request, Tool, ToolChange, ToolEntry,
    ToolSpec, ToolUsage,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};

pub(super) const WEB_SEARCH: &str = "web_search";
const FILE_SEARCH: &str = "file_search_tool_call";
const X_SEARCH: &str = "x_search";
const CODE_INTERPRETER: &str = "code_interpreter_duration";
const CODE_EXECUTION: &str = "code_execution_duration";

/// The keys of the `tool_prices` setting that a request can need, in the order of its tools.
pub fn requested_tools(request: &Request) -> Vec<&'static str> {
    let mut keys = Vec::new();
    let mut find = |tool: &Tool| {
        if let ToolSpec::Builtin { tool, origin, .. } = &tool.spec
            && let Some(key) = price_key(tool, *origin)
            && !keys.contains(&key)
        {
            keys.push(key);
        }
    };
    request.tools.iter().for_each(&mut find);
    for node in &request.input.nodes {
        if let Kind::ConfigUpdate(update) = &node.kind
            && let Some(
                ToolChange::Replace { tools: entries } | ToolChange::Edit { add: entries, .. },
            ) = &update.tools
        {
            for entry in entries {
                if let ToolEntry::Define(tool) = entry {
                    find(tool);
                }
            }
        }
    }
    keys
}

fn price_key(tool: &BuiltinTool, origin: Protocol) -> Option<&'static str> {
    Some(match tool.as_str() {
        "web_search" => WEB_SEARCH,
        // Google bills the tokens of its file search, and not the calls. The last two are names
        // of xAI.
        "file_search" | "collections_search" | "attachment_search"
            if origin != Protocol::Gemini =>
        {
            FILE_SEARCH
        }
        "x_search" => X_SEARCH,
        "code_execution" => match origin {
            Protocol::Messages | Protocol::Gemini => CODE_EXECUTION,
            _ => CODE_INTERPRETER,
        },
        _ => return None,
    })
}

/// The tool behind a key of the setting.
fn tool_of(key: &str) -> Option<BuiltinTool> {
    Some(match key {
        WEB_SEARCH => BuiltinTool::WebSearch,
        FILE_SEARCH => BuiltinTool::FileSearch,
        X_SEARCH => BuiltinTool::XSearch,
        CODE_INTERPRETER | CODE_EXECUTION => BuiltinTool::CodeExecution,
        _ => return None,
    })
}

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

/// Reads one entry of the setting. A malformed entry counts as a missing one.
fn parse_price(entry: &Value) -> Option<ToolPrice> {
    let (usd, per, minimum_units) = match entry {
        Value::Object(fields) => {
            let per = match fields.get("per")?.as_str()? {
                "1k_calls" => ToolUnit::KCalls,
                "minute" => ToolUnit::Minute,
                "session" => ToolUnit::Session,
                _ => return None,
            };
            let minimum = fields.get("minimum_units").and_then(Value::as_u64);
            (fields.get("usd")?, per, minimum)
        }
        price => (price, ToolUnit::KCalls, None),
    };
    let usd_raw = match usd {
        Value::Number(number) => number.to_string(),
        Value::String(raw) => raw.clone(),
        _ => return None,
    };
    let usd = Decimal::from_str_exact(&usd_raw).ok()?;
    (!usd.is_sign_negative()).then_some(ToolPrice {
        usd,
        usd_raw,
        per,
        minimum_units,
    })
}

impl ToolPrice {
    fn charge_nano(&self, quantity: u64) -> Result<i128, String> {
        let scale = match self.per {
            ToolUnit::KCalls => Decimal::from(1_000_000u64),
            ToolUnit::Minute | ToolUnit::Session => Decimal::from(1_000_000_000u64),
        };
        Decimal::from(quantity)
            .checked_mul(self.usd)
            .and_then(|value| value.checked_mul(scale))
            .and_then(|value| value.trunc().to_i128())
            .ok_or_else(|| "tool charge overflow".to_string())
    }
}

/// The calls in the output that the provider ran.
fn count_calls(output: &[Node], tool: &BuiltinTool) -> u64 {
    let is_call = |node: &&Node| {
        matches!(
            &node.kind,
            Kind::BuiltinCall(BuiltinCall { tool: called, executor: Executor::Provider, .. })
                if called == tool
        )
    };
    output.iter().filter(is_call).count() as u64
}

#[derive(Default)]
pub(super) struct ToolCharges {
    pub items: Vec<Value>,
    /// The keys of used tools without a price, or without the quantity that their price needs.
    pub unpriced: Vec<&'static str>,
    pub total: i128,
}

/// How `web_search` tool calls are priced for this settlement.
///
/// Catalog rows from models.dev are authoritative for per-model search pricing: a catalog model
/// without `cost.web_search` does not fall back to the global `tool_prices["web_search"]` default.
/// Manual pricing modes have no per-model search field and use `tool_prices`.
#[derive(Clone, Copy)]
pub(super) enum SearchPricing<'a> {
    Catalog(Option<&'a Value>),
    Global,
}

/// Charges the used ones of the requested tools.
pub(super) fn settle(
    requested: &[&'static str],
    used: &[ToolUsage],
    output: &[Node],
    prices: &Value,
    search_pricing: SearchPricing<'_>,
) -> Result<ToolCharges, String> {
    let mut charges = ToolCharges::default();
    for &key in requested {
        let Some(tool) = tool_of(key) else { continue };
        let reported = used.iter().find(|used| used.tool == tool);
        let calls = reported.and_then(|used| used.calls);
        let calls = calls.unwrap_or_else(|| count_calls(output, &tool));
        let minutes = reported.and_then(|used| used.minutes).unwrap_or(0);
        let sessions = reported.and_then(|used| used.sessions).unwrap_or(0);
        if calls == 0 && minutes == 0 && sessions == 0 {
            continue;
        }
        let price = if key == WEB_SEARCH {
            match search_pricing {
                SearchPricing::Catalog(Some(price)) => parse_price(price),
                SearchPricing::Catalog(None) => continue,
                SearchPricing::Global => prices.get(key).and_then(parse_price),
            }
        } else {
            prices.get(key).and_then(parse_price)
        };
        let quantity = price.as_ref().map(|price| match price.per {
            ToolUnit::KCalls => calls,
            ToolUnit::Minute => minutes,
            ToolUnit::Session => sessions,
        });
        let (Some(price), Some(quantity @ 1..)) = (price, quantity) else {
            charges.unpriced.push(key);
            continue;
        };
        let quantity = quantity.max(price.minimum_units.unwrap_or(0));
        let charge = price.charge_nano(quantity)?;
        charges.items.push(json!({
            "usage_class": key,
            "quantity": quantity,
            "per": price.per.as_str(),
            "usd": price.usd_raw,
            "charge_nano": charge.to_string(),
        }));
        charges.total = charges
            .total
            .checked_add(charge)
            .ok_or("tool charge overflow")?;
    }
    Ok(charges)
}
