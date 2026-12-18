use crate::transforms::{
    ApplyContext, Phase, Transform, TransformConfig, TransformEntry, TransformError,
    TransformScope, UrpData, parse_json_config,
};
use crate::urp::reasoning::{ReasoningBudgetTiers, effort_to_budget};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;

#[derive(Debug, Deserialize)]
struct Config {
    low: u64,
    med: u64,
    high: u64,
    #[serde(default)]
    xhigh: Option<u64>,
    #[serde(default)]
    max: Option<u64>,
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct ReasoningEffortToBudgetTransform;

#[async_trait]
impl Transform for ReasoningEffortToBudgetTransform {
    fn type_id(&self) -> &'static str {
        "reasoning_effort_to_budget"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Reasoning: effort to thinking budget"),
            ("zh", "推理：effort 转思考预算"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Maps the request reasoning effort level to a provider thinking-token budget.",
            ),
            ("zh", "将请求的推理力度等级映射为上游思考 token 预算。"),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    fn supported_scopes(&self) -> &'static [TransformScope] {
        &[TransformScope::Provider]
    }

    fn config_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "low": { "type": "integer", "minimum": 0 },
                "med": { "type": "integer", "minimum": 0 },
                "high": { "type": "integer", "minimum": 0 },
                "xhigh": { "type": "integer", "minimum": 0 },
                "max": { "type": "integer", "minimum": 0 }
            },
            "required": ["low", "med", "high"],
            "additionalProperties": false
        })
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_json_config::<Config>(raw)
    }

    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        let UrpData::Request(req) = data else {
            return Ok(());
        };
        let Some(reasoning) = req.reasoning.as_mut() else {
            return Ok(());
        };
        if let Some(effort) = &reasoning.effort {
            let cfg = ctx.config::<Config>()?;
            let xhigh = cfg.xhigh.unwrap_or(cfg.high);
            let tiers = ReasoningBudgetTiers {
                minimal: cfg.low,
                low: cfg.low,
                medium: cfg.med,
                high: cfg.high,
                xhigh,
                max: cfg.max.unwrap_or(xhigh),
            };
            if let Some(budget) = effort_to_budget(effort, &tiers) {
                reasoning.budget_tokens = Some(budget);
            }
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ReasoningEffortToBudgetTransform),
});
