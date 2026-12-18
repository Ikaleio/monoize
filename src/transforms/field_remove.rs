use crate::transforms::{
    ApplyContext, Phase, Transform, TransformConfig, TransformEntry, TransformError,
    TransformScope, UrpData, parse_json_config, remove_extra_path,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;

#[derive(Debug, Deserialize)]
struct Config {
    path: String,
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct FieldRemoveTransform;

#[async_trait]
impl Transform for FieldRemoveTransform {
    fn type_id(&self) -> &'static str {
        "field_remove"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[("en", "Field: remove"), ("zh", "字段：删除")]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Removes the JSON value at the configured extra-body path from the request or response.",
            ),
            (
                "zh",
                "从请求或响应的 extra_body 中删除配置路径上的 JSON 值。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request, Phase::Response]
    }

    fn supported_scopes(&self) -> &'static [TransformScope] {
        &[TransformScope::Provider]
    }

    fn config_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "path": { "type": "string", "minLength": 1 } },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_json_config::<Config>(raw)
    }

    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        let cfg = ctx.config::<Config>()?;
        match data {
            UrpData::Request(req) => {
                if let Some(path) = cfg.path.strip_prefix("reasoning.") {
                    if path.starts_with("experimental.") {
                        // The required deadline is the switch for persistent mode.
                        let path = match path {
                            "experimental.persistent.deadline" => "experimental.persistent",
                            other => other,
                        };
                        return super::edit_experimental_reasoning(req, |fields| {
                            remove_extra_path(fields, path);
                        });
                    }
                    if let Some(reasoning) = req.reasoning.as_mut()
                        && !reasoning
                            .set_control(path, None)
                            .map_err(TransformError::Apply)?
                    {
                        remove_extra_path(&mut reasoning.extra_body, path);
                    }
                } else {
                    remove_extra_path(&mut req.extra_body, &cfg.path);
                }
            }
            UrpData::Response(resp) => remove_extra_path(&mut resp.extra_body, &cfg.path),
            UrpData::Stream(event) => match event {
                crate::urp::UrpStreamEvent::ResponseStart { extra_body, .. }
                | crate::urp::UrpStreamEvent::ResponseDone { extra_body, .. }
                | crate::urp::UrpStreamEvent::NodeStart { extra_body, .. }
                | crate::urp::UrpStreamEvent::NodeDelta { extra_body, .. }
                | crate::urp::UrpStreamEvent::NodeDone { extra_body, .. }
                | crate::urp::UrpStreamEvent::ProviderControl { extra_body, .. }
                | crate::urp::UrpStreamEvent::Error { extra_body, .. } => {
                    remove_extra_path(extra_body, &cfg.path);
                }
            },
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(FieldRemoveTransform),
});
