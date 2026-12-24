use super::ProviderType;

pub(in crate::handlers) fn upstream_path(provider_type: ProviderType) -> &'static str {
    match provider_type {
        ProviderType::Urp => "/v1/urp",
        ProviderType::Responses => "/v1/responses",
        ProviderType::ChatCompletion => "/v1/chat/completions",
        ProviderType::Messages => "/v1/messages",
        ProviderType::Gemini => "/v1beta/models",
        ProviderType::OpenaiImage => "/v1/images/generations",
        ProviderType::OpenrouterImage => "/v1/images",
        ProviderType::Replicate => "/v1/predictions",
        ProviderType::SystemOne => crate::decision::DecisionFormat::SystemOne.upstream_path(),
        ProviderType::OpenaiDecisions | ProviderType::OpenrouterDecisions => {
            crate::decision::DecisionFormat::OpenaiDecisions.upstream_path()
        }
    }
}

pub(in crate::handlers) fn upstream_path_for_model(
    provider_type: ProviderType,
    model: &str,
    stream: bool,
) -> String {
    upstream_path_for_request(provider_type, model, stream, false)
}

pub(in crate::handlers) fn upstream_path_for_request(
    provider_type: ProviderType,
    model: &str,
    stream: bool,
    gemini_v1: bool,
) -> String {
    match provider_type {
        ProviderType::Gemini => {
            let model = gemini_upstream_model(model);
            if stream {
                gemini_model_path_with_version(model, "streamGenerateContent?alt=sse", gemini_v1)
            } else {
                gemini_model_path_with_version(model, "generateContent", gemini_v1)
            }
        }
        ProviderType::Replicate => {
            let model = model.trim();
            if let Some(stripped) = model.strip_prefix("deployment:") {
                format!("/v1/deployments/{stripped}/predictions")
            } else if model.contains(':') {
                "/v1/predictions".to_string()
            } else {
                format!("/v1/models/{model}/predictions")
            }
        }
        _ => upstream_path(provider_type).to_string(),
    }
}

pub(in crate::handlers) fn gemini_upstream_model(model: &str) -> &str {
    let model = model.trim();
    model.strip_prefix("models/").unwrap_or(model)
}

pub(in crate::handlers) fn gemini_model_path(model: &str, action: &str) -> String {
    gemini_model_path_with_version(model, action, false)
}

pub(in crate::handlers) fn gemini_model_path_with_version(
    model: &str,
    action: &str,
    v1: bool,
) -> String {
    const PATH_ESCAPES: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'%')
        .add(b'<')
        .add(b'>')
        .add(b'?')
        .add(b'\\')
        .add(b'`')
        .add(b'{')
        .add(b'}');
    let model = percent_encoding::utf8_percent_encode(model, PATH_ESCAPES);
    let version = if v1 { "v1" } else { "v1beta" };
    format!("/{version}/models/{model}:{action}")
}
