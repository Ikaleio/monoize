//! Rules that set or remove one member, see [`fields`](super::super::fields) for the paths.

use super::super::output::OutputRule;
use super::super::{Context, Definition, Outcome, Rule, ToolRenames, fields, invalid, parse};
use crate::transforms::{Phase, TransformError, TransformScope};
use crate::urp::{Head, Native, Request};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub const SET: Definition = Definition {
    id: "field_set",
    name: &[
        ("en", "Field: set"),
        ("zh", "字段：设置"),
        ("zh-TW", "欄位：設定"),
        ("ja", "フィールド：設定"),
    ],
    description: &[
        (
            "en",
            "Sets a request control such as reasoning.effort, or adds a member to the native body with extra.<name>. With when_equals, only when the current value is equal.",
        ),
        (
            "zh",
            "设置请求参数，例如 reasoning.effort；用 extra.<名称> 可以向原生请求体或响应体添加字段。配置 when_equals 时，仅当当前值与其相等才写入。",
        ),
        (
            "zh-TW",
            "設定請求參數，例如 reasoning.effort；以 extra.<名稱> 可在原生請求或回應中加入欄位。若有設定 when_equals，則僅在目前值與其相等時寫入。",
        ),
        (
            "ja",
            "reasoning.effort などのリクエスト項目を設定します。extra.<名前> でネイティブのボディに項目を追加できます。when_equals を指定した場合は、現在の値が一致するときだけ書き込みます。",
        ),
    ],
    phases: &[Phase::Request, Phase::Response],
    scopes: &[TransformScope::Provider],
    schema: set_schema,
    fits: |_| true,
    compile: |phase, config| {
        let rule: Set = parse(config)?;
        match phase {
            // A wrong path or value shows up here, and not in the first request.
            Phase::Request => fields::set(&mut Request::default(), &rule.path, rule.value.clone()),
            Phase::Response => extra_path(&rule.path).map(drop),
        }
        .map_err(invalid)?;
        Ok(Arc::new(rule))
    },
};

pub const REMOVE: Definition = Definition {
    id: "field_remove",
    name: &[
        ("en", "Field: remove"),
        ("zh", "字段：删除"),
        ("zh-TW", "欄位：刪除"),
        ("ja", "フィールド：削除"),
    ],
    description: &[
        (
            "en",
            "Removes a request control such as reasoning.effort, a member that the client sent and the gateway does not know with native.<name>, or an added one with extra.<name>.",
        ),
        (
            "zh",
            "删除请求参数，例如 reasoning.effort；用 native.<名称> 删除网关不认识的原生字段，用 extra.<名称> 删除之前规则添加的字段。",
        ),
        (
            "zh-TW",
            "刪除請求參數，例如 reasoning.effort；以 native.<名稱> 刪除閘道不認識的原生欄位，以 extra.<名稱> 刪除先前規則加入的欄位。",
        ),
        (
            "ja",
            "reasoning.effort などのリクエスト項目を削除します。ゲートウェイが知らないネイティブ項目は native.<名前>、前のルールが追加した項目は extra.<名前> で削除します。",
        ),
    ],
    phases: &[Phase::Request, Phase::Response],
    scopes: &[TransformScope::Provider],
    schema: || {
        json!({
            "type": "object",
            "properties": { "path": { "type": "string", "minLength": 1 } },
            "required": ["path"],
            "additionalProperties": false
        })
    },
    fits: |_| true,
    compile: |phase, config| {
        let rule: Remove = parse(config)?;
        match phase {
            Phase::Request => fields::check(&rule.path),
            Phase::Response if rule.path.starts_with(NATIVE) => Ok(()),
            Phase::Response => extra_path(&rule.path).map(drop),
        }
        .map_err(invalid)?;
        Ok(Arc::new(rule))
    },
};

pub const MAX_TOKENS: Definition = Definition {
    id: "field_override_max_tokens",
    name: &[
        ("en", "Field: override max tokens"),
        ("zh", "字段：覆盖最大输出 token"),
        ("zh-TW", "欄位：覆寫輸出 token 上限"),
        ("ja", "フィールド：最大出力トークン数の上書き"),
    ],
    description: &[
        (
            "en",
            "Sets the request max output token limit to the configured value.",
        ),
        ("zh", "将请求的最大输出 token 上限设置为配置值。"),
        ("zh-TW", "將請求的輸出 token 上限改為指定值。"),
        (
            "ja",
            "リクエストの最大出力トークン数を指定した値に変更します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider],
    schema: || {
        json!({
            "type": "object",
            "properties": { "value": { "type": "integer", "minimum": 1 } },
            "required": ["value"],
            "additionalProperties": false
        })
    },
    fits: |_| true,
    compile: |_, config| Ok(Arc::new(parse::<MaxTokens>(config)?)),
};

const NATIVE: &str = "native.";

fn extra_path(path: &str) -> Result<&str, String> {
    path.strip_prefix("extra.")
        .filter(|rest| !rest.split('.').any(str::is_empty))
        .ok_or_else(|| format!("a response has no member `{path}` to change, use `extra.`"))
}

fn set_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1 },
            "value": {
                "description": "JSON value written at path. Example: \"normal\".",
                "x-localized-description": {
                    "en": "JSON value written at path. Example: \"normal\".",
                    "zh": "写入 path 的 JSON 值。示例：\"normal\"。",
                    "zh-TW": "寫入 path 的 JSON 值。範例：\"normal\"。",
                    "ja": "path に書き込む JSON 値。例：\"normal\"。"
                }
            },
            "when_equals": {
                "description": "Optional. When set, write only if the current value equals this JSON value. Leave empty to always write.",
                "x-localized-description": {
                    "en": "Optional. When set, write only if the current value equals this JSON value. Leave empty to always write.",
                    "zh": "可选。设置后，仅当当前值等于此 JSON 值时才写入。不设置则始终写入。",
                    "zh-TW": "選填。設定後，僅當目前值等於此 JSON 值時才寫入。不設定則一律寫入。",
                    "ja": "任意。設定すると、現在の値がこの JSON 値と等しい場合のみ書き込みます。未設定なら常に書き込みます。"
                }
            }
        },
        "required": ["path", "value"],
        "additionalProperties": false
    })
}

#[derive(Clone, Deserialize)]
struct Set {
    path: String,
    value: Value,
    #[serde(default)]
    when_equals: Option<Value>,
}

impl Rule for Set {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        if self.when_equals.is_some()
            && fields::get(request, &self.path).map_err(TransformError::Apply)? != self.when_equals
        {
            return Ok(());
        }
        fields::set(request, &self.path, self.value.clone()).map_err(TransformError::Apply)
    }

    fn output(&self, _: &Context) -> Option<Box<dyn OutputRule>> {
        Some(Box::new(self.clone()))
    }
}

impl OutputRule for Set {
    fn head(&mut self, head: &mut Head) {
        let Ok(path) = extra_path(&self.path) else {
            return;
        };
        let expected = self.when_equals.as_ref();
        if expected.is_none_or(|value| fields::find(&head.extra, path) == Some(value)) {
            fields::insert(&mut head.extra, path, self.value.clone());
        }
    }
}

#[derive(Clone, Deserialize)]
struct Remove {
    path: String,
}

impl Rule for Remove {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        fields::remove(request, &self.path).map_err(TransformError::Apply)
    }

    fn output(&self, _: &Context) -> Option<Box<dyn OutputRule>> {
        Some(Box::new(self.clone()))
    }
}

impl OutputRule for Remove {
    fn head(&mut self, head: &mut Head) {
        if let Ok(path) = extra_path(&self.path) {
            fields::take(&mut head.extra, path);
        }
    }

    fn layout(&mut self, native: &mut Native) {
        if let Some(path) = self.path.strip_prefix(NATIVE) {
            native.remove_unknown(path);
        }
    }
}

#[derive(Deserialize)]
struct MaxTokens {
    value: u64,
}

impl Rule for MaxTokens {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        request.max_output_tokens = Some(self.value);
        Ok(())
    }
}
