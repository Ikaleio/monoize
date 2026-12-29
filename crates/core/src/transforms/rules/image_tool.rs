//! Gives a Responses request the image generation tool.

use super::super::{Context, Definition, Outcome, Rule, ToolRenames, parse};
use crate::transforms::{Phase, TransformError, TransformScope};
use crate::urp::{
    BuiltinTool, ImageGenerationOptions, Native, Protocol, Reader, Request, Tool, ToolChoice,
    ToolRef, ToolSpec,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;

pub const ENABLE: Definition = Definition {
    id: "image_enable_openai_generation_tool",
    name: &[
        ("en", "Image: enable OpenAI generation tool"),
        ("zh", "图像：启用 OpenAI 生成工具"),
        ("zh-TW", "影像：啟用 OpenAI 影像生成工具"),
        ("ja", "画像：OpenAI 画像生成ツールの有効化"),
    ],
    description: &[
        (
            "en",
            "Ensures the OpenAI Responses image_generation tool descriptor exists on the request, optionally forcing streaming and tool choice.",
        ),
        (
            "zh",
            "确保请求携带 OpenAI Responses image_generation 工具描述，可选强制流式与 tool_choice。",
        ),
        (
            "zh-TW",
            "確保請求包含 OpenAI Responses 的 image_generation 工具定義。可選擇強制使用串流或指定 tool_choice。",
        ),
        (
            "ja",
            "OpenAI Responses の image_generation ツール定義がリクエストにない場合に追加します。ストリーミングや tool_choice の指定を強制することもできます。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: || {
        json!({
            "type": "object",
            "properties": {
                "output_format": {
                    "type": "string",
                    "enum": ["png", "webp", "jpeg", "svg", "gif"],
                    "default": "png"
                },
                "action": { "type": "string", "minLength": 1 },
                "force_stream": { "type": "boolean", "default": false },
                "force_tool_choice": { "type": "boolean", "default": false },
                "extra": { "type": "object", "default": {} }
            },
            "additionalProperties": false
        })
    },
    fits: |_| true,
    compile: |_, config| Ok(Arc::new(parse::<ImageTool>(config)?)),
};

/// How many previews a stream asks for, so that the client sees progress.
const PREVIEWS: u8 = 3;

#[derive(Deserialize)]
#[serde(default)]
struct ImageTool {
    output_format: String,
    action: Option<String>,
    force_stream: bool,
    force_tool_choice: bool,
    extra: Map<String, Value>,
}

impl Default for ImageTool {
    fn default() -> Self {
        Self {
            output_format: "png".to_owned(),
            action: None,
            force_stream: false,
            force_tool_choice: false,
            extra: Map::new(),
        }
    }
}

/// The provider does not stream these.
fn is_whole(format: Option<&str>) -> bool {
    matches!(format, Some("svg" | "gif"))
}

fn image_options(tool: &mut Tool) -> Option<&mut ImageGenerationOptions> {
    match &mut tool.spec {
        ToolSpec::Builtin {
            tool: BuiltinTool::ImageGeneration,
            image,
            ..
        } => Some(image.get_or_insert_default()),
        _ => None,
    }
}

impl Rule for ImageTool {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        let mut known: Vec<_> = request.tools.iter_mut().filter_map(image_options).collect();
        let is_known = !known.is_empty();
        let is_whole = match &request.image_generation {
            Some(ImageGenerationOptions {
                output_format: Some(format),
                ..
            }) => is_whole(Some(format)),
            _ if is_known => known
                .iter()
                .any(|options| is_whole(options.output_format.as_deref())),
            _ => is_whole(Some(&self.output_format)),
        };
        let streams = self.force_stream && !is_whole;
        if is_whole && request.image_generation.is_some() {
            request.stream = Some(false);
        } else if streams {
            request.stream = Some(true);
        }
        let asked = request.image_generation.as_ref();
        let previews = (streams && asked.is_none_or(|options| options.partial_images.is_none()))
            .then_some(PREVIEWS);
        for options in &mut known {
            options.partial_images = options.partial_images.or(previews);
        }
        if !is_known {
            request.tools.push(self.tool(previews)?);
        }
        if self.force_tool_choice {
            request.tool_choice = Some(ToolChoice::Tool {
                tool: ToolRef::Builtin {
                    tool: BuiltinTool::ImageGeneration,
                    server: None,
                    name: None,
                },
            });
        }
        Ok(())
    }
}

impl ImageTool {
    fn tool(&self, previews: Option<u8>) -> Outcome<Tool> {
        let mut extra = self.extra.clone();
        let mut known = Map::new();
        for key in ImageGenerationOptions::KEYS {
            known.extend(extra.shift_remove_entry(key));
        }
        let mut options: ImageGenerationOptions = serde_json::from_value(Value::Object(known))
            .map_err(|error| TransformError::Apply(format!("image tool: {error}")))?;
        options.output_format = Some(self.output_format.clone());
        options.partial_images = options.partial_images.or(previews);
        let model = extra.shift_remove("model");
        if let Some(action) = self.action.as_ref().filter(|action| !action.is_empty()) {
            extra.insert("action".to_owned(), Value::from(action.as_str()));
        }
        Ok(Tool {
            name: None,
            description: None,
            spec: ToolSpec::Builtin {
                tool: BuiltinTool::ImageGeneration,
                origin: Protocol::Responses,
                server: None,
                model: model.and_then(|model| model.as_str().map(str::to_owned)),
                search: None,
                image: Some(Box::new(options)),
                mask: None,
                client_search: None,
            },
            callers: Vec::new(),
            deferred: None,
            detached: None,
            cache: None,
            group: None,
            native: Some(Native::new(
                Protocol::Responses,
                Reader::new(extra).finish(),
            )),
        })
    }
}
