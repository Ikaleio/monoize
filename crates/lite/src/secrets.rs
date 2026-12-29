use crate::config::{expand, proxy_url};
use axum::Json;
use monoize_core::{
    error::AppResult,
    monoize_routing::{MonoizeChannel, validate_channel_extra_headers},
};
use serde_json::Value;

/// Literal credentials and substituted secret fragments. Non-secret header values
/// (especially short flags) must never be treated as arbitrary substrings.
#[derive(Default)]
pub(crate) struct Secrets(Vec<String>);

impl Secrets {
    pub fn add(&mut self, key: &str) {
        if !key.is_empty() {
            self.0.push(key.to_owned());
        }
    }
    pub fn resolve(&mut self, channel: &mut MonoizeChannel) -> Result<(), String> {
        channel.base_url = expand(std::mem::take(&mut channel.base_url), self)?;
        let url =
            reqwest::Url::parse(&channel.base_url).map_err(|e| format!("invalid base_url: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err("base_url must be an absolute http(s) URL".into());
        }
        channel.api_key = expand(std::mem::take(&mut channel.api_key), self)?;
        self.add(&channel.api_key);
        channel.proxy_url = proxy_url(channel.proxy_url.take(), self)?;
        if let Some(headers) = &mut channel.extra_headers {
            for (key, value) in headers.iter_mut() {
                *value = expand(std::mem::take(value), self)?;
                if monoize_core::upstream::is_auth_header(key.trim())
                    || key.trim().eq_ignore_ascii_case("cookie")
                {
                    self.add(value);
                    if let Some((_, secret)) = value.split_once(' ') {
                        self.add(secret.trim());
                    }
                }
            }
            validate_channel_extra_headers(&channel.name, headers)?;
        }
        Ok(())
    }

    pub fn finish(&mut self) {
        self.0
            .sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        self.0.dedup();
    }

    pub fn redact(&self, text: &mut String, extra: Option<&str>) {
        let mut extra = extra.filter(|s| !s.is_empty());
        let replace = |s: &mut String, key: &str| {
            if s.contains(key) {
                *s = s.replace(key, "***");
            }
        };
        for key in &self.0 {
            if let Some(v) = extra
                && v.len() > key.len()
            {
                replace(text, v);
                extra = None;
            }
            replace(text, key);
        }
        if let Some(v) = extra {
            replace(text, v);
        }
    }

    pub fn scrub(&self, value: &mut Value, extra: Option<&str>) {
        match value {
            Value::String(text) => self.redact(text, extra),
            Value::Array(a) => a.iter_mut().for_each(|v| self.scrub(v, extra)),
            Value::Object(o) => o.values_mut().for_each(|v| self.scrub(v, extra)),
            _ => {}
        }
    }

    pub fn reply(mut self, mut result: AppResult<Json<Value>>) -> AppResult<Json<Value>> {
        self.finish();
        match &mut result {
            Ok(Json(value)) => self.scrub(value, None),
            Err(e) => self.redact(&mut e.message, None),
        }
        result
    }
}
