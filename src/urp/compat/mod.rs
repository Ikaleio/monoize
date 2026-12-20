pub mod controls;
mod custom_tools;
pub mod extra_body;
pub(super) mod markdown_images;
mod normalize_request;
mod normalize_response;
pub(super) mod think_xml;
mod tool_aliases;
pub mod tools;

pub use normalize_request::normalize_request_for_capabilities;
pub use normalize_response::{CapabilityStreamNormalizer, normalize_response_for_capabilities};
pub use tools::{ProtocolToolRuleSet, ProtocolToolRules};

#[cfg(test)]
mod tests {
    use super::extra_body::filter_extra_body_for_provider;
    use super::tools::filter_tools_for_provider;
    use super::*;
    use crate::urp::capabilities::builtin_protocol_baseline;
    use crate::urp::capabilities::{CustomToolsLowering, ScopedCapabilityOverride, SystemRoleWire};
    use crate::urp::citations::{
        TextRange, chat_annotations_control, parse_chat_annotations_control,
    };
    use crate::urp::{
        CacheBreakpoint, Citation, ImageSource, Node, NodeDelta, NodeHeader, OrdinaryRole,
        TerminalNode, ToolCallType, ToolChoice, ToolSelector, UrpResponse, UrpStreamEvent,
    };
    use crate::urp::{ProviderProtocol, UrpRequest, decode, encode};
    use serde_json::json;

    #[test]
    fn scoped_overrides_compose_in_layer_order_and_respect_case() {
        let mut caps = builtin_protocol_baseline(ProviderProtocol::ChatCompletion, None);
        let mut req = UrpRequest::empty_with_model("Model-1".into(), Some(true));
        req.input.push(Node::text(OrdinaryRole::System, "rules"));
        normalize_request_for_capabilities(&mut req, &caps).unwrap();
        assert_eq!(req.stream, Some(true));
        assert_eq!(req.input[0].role(), Some(OrdinaryRole::System));
        assert!(!CapabilityStreamNormalizer::new(&caps).has_work());

        let global: Vec<ScopedCapabilityOverride> = serde_json::from_value(json!([
            {"merge_consecutive_roles":true, "system_role_wire":"developer", "sampling":{"allow_top_p":false}, "image_sizes":["1K"]},
            {"models":["Model-?"], "force_upstream_stream":true, "chat_think_xml_tag":"thought"}
        ])).unwrap();
        let provider: Vec<ScopedCapabilityOverride> = serde_json::from_value(json!([
            {"models":["Model-*"], "merge_consecutive_roles":false, "sampling":{"allow_top_k":true}},
            {"enabled":false, "system_role_wire":"system"},
            {"models":[], "image_sizes":[]},
            {"models":["model-*"], "system_role_wire":"system"}
        ]))
        .unwrap();
        for layer in [&global, &provider] {
            caps.apply_scoped_overrides(layer, &req.model);
        }
        caps.apply_patch(
            &serde_json::from_value(json!({
                "force_upstream_stream":false, "chat_think_xml_encode":true
            }))
            .unwrap(),
        );
        assert!(caps.chat_think_xml_encode);
        assert_eq!(caps.system_role_wire, Some(SystemRoleWire::Developer));
        assert!(!caps.merge_consecutive_roles);
        assert_eq!(caps.image_sizes, ["1K"]);
        assert_eq!(caps.sampling.allow_top_p, Some(false));
        assert_eq!(caps.sampling.allow_top_k, Some(true));
        assert_eq!(caps.chat_think_xml_tag.as_deref(), Some("thought"));
        normalize_request_for_capabilities(&mut req, &caps).unwrap();
        assert_eq!(req.stream, Some(false));
        assert_eq!(req.input[0].role(), Some(OrdinaryRole::Developer));
    }

    #[test]
    fn merging_roles_keeps_content_after_cache_markers_outside_the_prefix() {
        let mut caps = builtin_protocol_baseline(ProviderProtocol::Messages, None);
        caps.merge_consecutive_roles = true;
        let mut req = UrpRequest::empty_with_model("m".into(), None);
        req.input = ["one", "two", "three", "four"]
            .map(|s| Node::text(OrdinaryRole::User, s))
            .into();
        let marker = CacheBreakpoint::anthropic(Some("5m"));
        *req.input[1].cache_breakpoint_mut().unwrap() = Some(marker.clone());
        normalize_request_for_capabilities(&mut req, &caps).unwrap();
        assert_eq!(req.input.len(), 2);
        assert!(matches!(&req.input[0], Node::Text {content, ..} if content == "onetwo"));
        assert_eq!(req.input[0].cache_breakpoint(), Some(&marker));
        assert_eq!(req.input[1], Node::text(OrdinaryRole::User, "threefour"));
    }

    #[test]
    fn custom_tools_round_trip_aliases_wrappers_and_patch_hunks() {
        let mut caps = builtin_protocol_baseline(ProviderProtocol::ChatCompletion, None);
        caps.custom_tools_lowering = Some(CustomToolsLowering::default());
        caps.tool_name_aliases =
            Some([("apply_patch".to_owned(), "client_patch".to_owned())].into());
        let raw = "*** Begin Patch\n*** Update File: x\n@@\n-a\n+a\n@@\n-b\n+c\n*** Add File: y\nhello\n*** End Patch";
        let mut req: UrpRequest = serde_json::from_value(json!({
            "model":"m",
            "input":[{"type":"tool_call", "tool_type":"custom", "name":"apply_patch", "call_id":"c", "arguments":raw}],
            "tools":[{"type":"custom", "custom":{"name":"apply_patch", "description":"Edit files"}}],
            "tool_choice":{"type":"custom", "name":"apply_patch"}
        })).unwrap();
        normalize_request_for_capabilities(&mut req, &caps).unwrap();
        let tool = &req.tools.as_ref().unwrap()[0];
        let function = tool.function.as_ref().unwrap();
        assert_eq!(function.name, "client_patch");
        assert!(
            function
                .description
                .as_deref()
                .unwrap()
                .starts_with("Edit files\n\nExisting files:")
        );
        assert!(
            matches!(&req.tool_choice, Some(ToolChoice::Specific {selector: ToolSelector::Function {name,..}, ..}) if name == "client_patch")
        );
        let Node::ToolCall {
            tool_type: ToolCallType::Function,
            name,
            arguments,
            ..
        } = &req.input[0]
        else {
            panic!("missing lowered function call")
        };
        assert_eq!(name, "client_patch");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(arguments).unwrap(),
            json!({"input":raw})
        );

        let mut resp: UrpResponse =
            serde_json::from_value(json!({"id":"r", "model":"m", "output":req.input})).unwrap();
        normalize_response_for_capabilities(&mut resp, &caps);
        let Node::ToolCall {
            tool_type: ToolCallType::Custom,
            name,
            arguments,
            ..
        } = &resp.output[0]
        else {
            panic!("missing restored custom call")
        };
        assert_eq!(name, "apply_patch");
        assert_eq!(
            arguments,
            "*** Begin Patch\n*** Update File: x\n@@\n-b\n+c\n*** Add File: y\n+hello\n*** End Patch\n"
        );
    }

    #[test]
    fn custom_stream_drops_wrapper_syntax_but_emits_normalized_patch_lines() {
        let mut caps = builtin_protocol_baseline(ProviderProtocol::ChatCompletion, None);
        caps.custom_tools_lowering = Some(CustomToolsLowering::default());
        let mut stream = CapabilityStreamNormalizer::new(&caps);
        let start = serde_json::from_value(json!({"event":"node_start", "node_index":1,
            "header":{"type":"tool_call", "name":"apply_patch", "call_id":"c"}}))
        .unwrap();
        assert!(matches!(
            stream.normalize_event(start).as_slice(),
            [UrpStreamEvent::NodeStart {
                header: NodeHeader::ToolCall {
                    tool_type: ToolCallType::Custom,
                    ..
                },
                ..
            }]
        ));
        let fragment = |text: &str| UrpStreamEvent::NodeDelta {
            node_index: 1,
            delta: NodeDelta::ToolCallArguments {
                arguments: text.to_owned(),
            },
            usage: None,
            extra_body: Default::default(),
        };
        assert!(stream.normalize_event(fragment("{\"input\":\"")).is_empty());
        let events = stream.normalize_event(fragment(
            "*** Begin Patch\\n*** Add File: x\\nhello\\n*** End Patch\\n\"}",
        ));
        assert!(matches!(events.as_slice(), [UrpStreamEvent::NodeDelta {
            delta: NodeDelta::ToolCallArguments {arguments}, ..
        }] if arguments == "*** Begin Patch\n*** Add File: x\n+hello\n*** End Patch\n"));
    }

    #[test]
    fn empty_alias_map_renames_reserved_tools_and_ambiguous_aliases_fail() {
        let mut caps = builtin_protocol_baseline(ProviderProtocol::Responses, None);
        caps.tool_name_aliases = Some(Default::default());
        let mut req: UrpRequest = serde_json::from_value(json!({
            "model":"m", "input":[{"type":"tool_call", "name":"view_image", "call_id":"c", "arguments":"{}"}]
        })).unwrap();
        normalize_request_for_capabilities(&mut req, &caps).unwrap();
        assert!(matches!(&req.input[0], Node::ToolCall {name, ..} if name == "client_view_image"));
        for invalid in [
            json!({"a":"a"}),
            json!({"a":"b", "c":"b"}),
            json!({"a":"b", "b":"c"}),
            json!({"a":""}),
        ] {
            caps.tool_name_aliases = Some(serde_json::from_value(invalid).unwrap());
            assert!(normalize_request_for_capabilities(&mut req, &caps).is_err());
        }
    }

    #[test]
    fn think_xml_and_markdown_stream_split_tags_rebase_citations_and_reconcile_indices() {
        let mut caps = builtin_protocol_baseline(ProviderProtocol::ChatCompletion, None);
        caps.chat_think_xml_tag = Some("think".into());
        caps.extract_markdown_images = true;
        let mut stream = CapabilityStreamNormalizer::new(&caps);
        let start = serde_json::from_value(json!({"event":"node_start", "node_index":12,
            "header":{"type":"text", "role":"assistant"}}))
        .unwrap();
        assert!(stream.normalize_event(start).is_empty());
        let parts = ["α<thi", "nk>隐</th", "ink>前!", "[x](https://x)后"];
        let mut events = Vec::new();
        for part in parts {
            events.extend(stream.normalize_event(UrpStreamEvent::NodeDelta {
                node_index: 12,
                delta: NodeDelta::Text {
                    content: part.into(),
                    logprobs: None,
                    signature: None,
                    citations: vec![],
                },
                usage: None,
                extra_body: Default::default(),
            }));
        }
        let text = parts.concat();
        let end = text.chars().count() as u64;
        let citation: Citation = serde_json::from_value(json!({
            "source":{"kind":"url", "url":"https://source"}, "origin_protocol":"chat_completion",
            "answer_range":{"start":end-1, "end":end}
        }))
        .unwrap();
        let node = Node::assistant_text(text);
        events.extend(stream.normalize_event(UrpStreamEvent::NodeDone {
            node_index: 12,
            node: node.clone(),
            usage: None,
            extra_body: Default::default(),
        }));
        let done: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                UrpStreamEvent::NodeDone {
                    node_index, node, ..
                } => Some((*node_index, node)),
                _ => None,
            })
            .collect();
        assert!(matches!(done.as_slice(), [
            (0, Node::Text { content: prefix, .. }),
            (1, Node::Reasoning { content: Some(thought), .. }),
            (u32::MAX, Node::Image { source: ImageSource::Url { url, .. }, .. }),
            (2, Node::Text { content: suffix, .. }),
        ] if prefix == "α" && thought == "隐" && url == "https://x" && suffix == "前后"));

        let late = stream.normalize_event(chat_annotations_control(12, &[citation]));
        let UrpStreamEvent::ProviderControl {
            event_name, data, ..
        } = &late[0]
        else {
            panic!("missing late citation")
        };
        let (index, citations) = parse_chat_annotations_control(event_name, data).unwrap();
        assert_eq!(index, 2);
        assert_eq!(
            citations[0].answer_range,
            Some(TextRange { start: 1, end: 2 })
        );
        let terminal = stream.normalize_event(UrpStreamEvent::ResponseDone {
            output: vec![TerminalNode::streamed(12, node)],
            outcome: None,
            finish_reason: None,
            usage: None,
            extra_body: Default::default(),
        });
        let UrpStreamEvent::ResponseDone { output, .. } = &terminal[0] else {
            panic!("missing terminal event")
        };
        assert_eq!(
            output
                .iter()
                .map(|entry| entry.node_index)
                .collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2), Some(u32::MAX)]
        );
        assert!(
            matches!(&output[2].node, Node::Text { content, citations, .. }
            if content == "前后" && citations[0].answer_range == Some(TextRange { start:1, end:2 }))
        );
    }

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
