pub mod controls;
pub mod extra_body;
pub mod tools;

pub use tools::{ProtocolToolRuleSet, ProtocolToolRules};

#[cfg(test)]
mod tests {
    use super::extra_body::filter_extra_body_for_provider;
    use super::tools::filter_tools_for_provider;
    use super::*;
    use crate::urp::capabilities::builtin_protocol_baseline;
    use crate::urp::{ProviderProtocol, UrpRequest, decode, encode};
    use serde_json::json;

    #[test]
    fn compat_whitelist_and_tool_isolation() {
        let base: UrpRequest = serde_json::from_value(json!({"model":"m", "input":[],
            "service_tier":"flex", "speed":"fast", "inference_geo":"us", "unlisted":true,
        }))
        .unwrap();
        for (entries, same_family, expected) in [
            (&[][..], false, &["inference_geo", "service_tier"][..]),
            (&[], true, &["inference_geo", "service_tier", "speed"]),
            (
                &["*", "!service_tier", "!speed", "!inference_geo"],
                true,
                &["unlisted"],
            ),
            (
                &["*", "!service_tier", "service_tier", "!speed"],
                true,
                &["inference_geo", "service_tier", "unlisted"],
            ),
            (&["*", "!*", "speed", "!speed"], true, &[]),
        ] {
            let mut req = base.clone();
            let entries: Vec<String> = entries.iter().map(|e| (*e).to_owned()).collect();
            filter_extra_body_for_provider(
                &mut req,
                ProviderProtocol::Messages,
                same_family,
                &entries,
            );
            let mut kept: Vec<&str> = req.extra_body.keys().map(String::as_str).collect();
            kept.sort_unstable();
            assert_eq!(&kept, expected, "entries: {entries:?}");
        }

        let mut request =
            decode::openai_chat::decode_request(&json!({"model":"m", "messages":[], "tools":[
                {"type":"vendor:search", "vendor_only":true},
                {"type":"vendor:search", "messages_only":true}
            ]}))
            .unwrap();
        request.tools.as_mut().unwrap()[1].origin_protocol = Some(ProviderProtocol::Messages);
        let mut rules = ProtocolToolRules::default();
        let mut unconfigured = request.clone();
        filter_tools_for_provider(
            &mut unconfigured,
            ProviderProtocol::ChatCompletion,
            true,
            &rules,
        );
        assert!(unconfigured.tools.is_none());
        rules.chat_completion.prefixes.push("vendor:".into());
        rules.messages.prefixes.push("vendor:".into());
        filter_tools_for_provider(&mut request, ProviderProtocol::ChatCompletion, true, &rules);
        let dialect = encode::openai_chat::ChatDialect::Generic;
        let capabilities =
            builtin_protocol_baseline(ProviderProtocol::ChatCompletion, Some(dialect));
        let encoded = encode::openai_chat::encode_request_with_context(
            &request,
            "m",
            dialect,
            &encode::EncodeContext {
                capabilities: &capabilities,
                same_family: true,
                budget_tiers: &Default::default(),
                tool_rules: &rules,
            },
        )
        .unwrap();
        assert_eq!(
            encoded["tools"],
            json!([{"type":"vendor:search", "vendor_only":true}])
        );
    }
}
