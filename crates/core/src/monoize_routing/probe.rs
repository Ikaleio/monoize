use super::types::*;
use crate::urp::ChatDialect;

pub fn apply_provider_api_key(
    request: reqwest::RequestBuilder,
    provider_type: MonoizeProviderType,
    api_key: &str,
) -> reqwest::RequestBuilder {
    match provider_type {
        MonoizeProviderType::Gemini => request.header("x-goog-api-key", api_key),
        MonoizeProviderType::Messages => request.header("x-api-key", api_key).bearer_auth(api_key),
        _ => request.bearer_auth(api_key),
    }
}

pub fn select_channel_probe_model<'a>(
    provider: &MonoizeProvider,
    channel: &'a MonoizeChannel,
    global_probe_model: Option<&str>,
) -> Option<&'a str> {
    let probeable =
        |model: &&String| channel.effective_api_type(model).0 != MonoizeProviderType::Replicate;
    channel
        .active_probe_model_override
        .as_deref()
        .or(provider.active_probe_model_override.as_deref())
        .or(global_probe_model)
        .and_then(|model| channel.models.get_key_value(model))
        .map(|(key, _)| key)
        .filter(probeable)
        .or_else(|| channel.models.keys().filter(probeable).min())
        .map(String::as_str)
}

#[derive(Clone, Copy)]
pub struct ChannelProbe<'a> {
    pub logical_model: &'a str,
    pub upstream_model: &'a str,
    pub provider_type: MonoizeProviderType,
    pub chat_dialect: ChatDialect,
}

impl<'a> ChannelProbe<'a> {
    pub fn is_completion(self) -> bool {
        matches!(
            self.provider_type,
            MonoizeProviderType::Urp
                | MonoizeProviderType::Responses
                | MonoizeProviderType::ChatCompletion
                | MonoizeProviderType::Messages
                | MonoizeProviderType::Gemini
        )
    }

    pub fn for_model(channel: &'a MonoizeChannel, logical_model: &'a str) -> Option<Self> {
        let entry = channel.resolve_model_entry(logical_model)?;
        let (provider_type, chat_dialect, _) = channel.effective_api_type(logical_model);
        Some(Self {
            logical_model,
            upstream_model: entry
                .redirect
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .unwrap_or(logical_model),
            provider_type,
            chat_dialect: chat_dialect.unwrap_or(ChatDialect::Generic),
        })
    }
}
