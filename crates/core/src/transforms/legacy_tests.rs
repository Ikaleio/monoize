use super::*;
use serde_json::json;

fn lower(input: Value) -> Value {
    let mut rules = serde_json::from_value(input).unwrap();
    let mut media = MediaPolicy::default();
    let mut wire = DownstreamWireOptions::default();
    let mut caps = Vec::new();
    assert!(lower_legacy_transform_rules(&mut rules, &mut media, &mut wire, &mut caps).unwrap());
    assert!(!lower_legacy_transform_rules(&mut rules, &mut media, &mut wire, &mut caps).unwrap());
    json!({"transforms":rules,"media":media,"wire":wire,"caps":caps})
}

#[test]
fn media_preserves_formats_scopes_and_both_url_directions() {
    let value = lower(json!([
        {"transform":"image_compress_input","phase":"request","enabled":false,"config":{"output_format":"jpg","jpeg_quality":83}},
        {"transform":"image_compress_output","phase":"response","models":["vision-*"],"config":{"max_edge_px":768}},
        {"transform":"image_resolve_urls","phase":"request","config":{"timeout_seconds":11,"roles":["user"]}},
        {"transform":"image_resolve_urls","phase":"response","config":{"max_bytes":4096}},
        {"transform":"image_compress_input","phase":"request","config":{"default_format":"png"}},
        {"transform":"image_resolve_urls","phase":"response","models":["m"],"enabled":false,"config":{"timeout_seconds":2}}
    ]));
    assert_eq!(value["transforms"], json!([]));
    let media = &value["media"];
    assert_eq!(media["compress_input"]["enabled"], false);
    assert_eq!(media["compress_input"]["default_format"], "jpg");
    assert_eq!(media["compress_input"]["alpha_format"], "skip");
    assert_eq!(media["compress_input"]["jpeg_quality"], 83);
    assert_eq!(media["resolve_input_urls"]["timeout_seconds"], 11);
    assert_eq!(media["resolve_input_urls"]["roles"], json!(["user"]));
    assert_eq!(media["resolve_output_urls"]["max_bytes"], 4096);
    let overrides = &media["model_overrides"];
    assert_eq!(overrides[0]["models"], json!(["vision-*"]));
    assert_eq!(overrides[0]["compress_output"]["max_edge_px"], 768);
    assert_eq!(overrides[1]["models"], json!(["*"]));
    assert_eq!(overrides[1]["compress_input"]["default_format"], "png");
    assert_eq!(overrides[2]["enabled"], false);
    assert_eq!(overrides[2]["resolve_output_urls"]["timeout_seconds"], 2);
}

#[test]
fn downstream_rules_keep_independent_and_competing_slots() {
    let value = lower(json!([
        {"transform":"stream_split_sse_frames","phase":"response","config":{"max_frame_length":2048}},
        {"transform":"reasoning_strip_encrypted","phase":"response"},
        {"transform":"reasoning_to_think_xml","phase":"response","config":{"tag":"analysis"}},
        {"transform":"reasoning_inject_content_field","phase":"response","models":["chat-*"]},
        {"transform":"reasoning_summary_to_raw_cot","phase":"response"},
        {"transform":"reasoning_content_to_summary","phase":"response"},
        {"transform":"image_output_to_markdown","phase":"response","config":{"template":"[img]({url})"}},
        {"transform":"reasoning_to_think_xml","phase":"response","models":["off"],"enabled":false,"config":{"tag":"x"}}
    ]));
    assert_eq!(value["transforms"], json!([]));
    assert_eq!(
        value["wire"],
        json!({
            "sse_max_frame_length":2048, "strip_encrypted_reasoning":true,
            "chat_reasoning_wire":"think_xml", "chat_think_xml_tag":"analysis",
            "responses_content_to_summary":true, "assistant_images_to_markdown":true,
            "assistant_image_markdown_template":"[img]({url})",
            "model_overrides":[
                {"enabled":true,"models":["chat-*"],"chat_reasoning_wire":"reasoning_content"},
                {"enabled":true,"models":["*"],"chat_reasoning_wire":"summary_only"},
                {"enabled":false,"models":["off"],"chat_reasoning_wire":"think_xml","chat_think_xml_tag":"x"}
            ]
        })
    );
}

#[test]
fn unscoped_disabled_and_empty_models_wire_rules_stay_inactive_while_preserving_config() {
    let value = lower(json!([
        {"transform":"reasoning_to_think_xml","phase":"response","enabled":false,"config":{"tag":"custom"}},
        {"transform":"stream_split_sse_frames","phase":"response","models":[]},
        {"transform":"stream_split_sse_frames","phase":"request","config":{"max_frame_length":999}}
    ]));
    assert_eq!(value["transforms"], json!([]));
    let wire: DownstreamWireOptions = serde_json::from_value(value["wire"].clone()).unwrap();
    assert_eq!(wire.model_overrides.len(), 2);
    assert!(!wire.model_overrides[0].enabled);
    assert_eq!(wire.model_overrides[0].models, vec!["*"]);
    assert_eq!(
        wire.model_overrides[0]
            .options
            .chat_think_xml_tag
            .as_deref(),
        Some("custom")
    );
    assert!(wire.model_overrides[1].models.is_empty());
    let resolved = DownstreamWireOptions::resolve_layers(&[&wire], "gpt-5");
    assert_eq!(resolved, Default::default());
}

#[test]
fn capabilities_preserve_budgets_patterns_direction_and_explicit_false() {
    let value = lower(json!([
        {"transform":"reasoning_effort_to_budget","phase":"request","config":{"low":4,"med":8,"high":16,"xhigh":32,"max":64}},
        {"transform":"reasoning_effort_to_budget","phase":"request","config":{"low":1,"med":2,"high":3}},
        {"transform":"reasoning_effort_to_model_suffix","phase":"request","config":{"rules":[{"pattern":"high","suffix":"-h"}]}},
        {"transform":"role_developer_to_system","phase":"request","enabled":false,"models":["legacy"]},
        {"transform":"role_system_to_developer","phase":"request"},
        {"transform":"role_merge_consecutive","phase":"request"},
        {"transform":"prompt_append_empty_user","phase":"request","config":{"content":"continue"}},
        {"transform":"prompt_strip_orphaned_tool_calls","phase":"request"},
        {"transform":"stream_force","phase":"request","config":{"enabled":false}},
        {"transform":"reasoning_from_think_xml","phase":"response","config":{"tag":"thought"}},
        {"transform":"image_markdown_to_output","phase":"response"}
    ]));
    assert_eq!(value["transforms"], json!([]));
    assert_eq!(
        value["caps"],
        json!([
            {"enabled":true,"reasoning_style":"budget","effort_budgets":{"minimal":4,"low":4,"medium":8,"high":16,"xhigh":32,"max":64}},
            {"enabled":true,"reasoning_style":"budget","effort_budgets":{"minimal":1,"low":1,"medium":2,"high":3,"xhigh":3,"max":3}},
            {"enabled":true,"effort_model_suffixes":[{"pattern":"high","suffix":"-h"}]},
            {"enabled":false,"models":["legacy"],"system_role_wire":"system"},
            {"enabled":true,"system_role_wire":"developer"},
            {"enabled":true,"merge_consecutive_roles":true},
            {"enabled":true,"append_empty_user":"continue"},
            {"enabled":true,"strip_orphaned_tool_calls":true},
            {"enabled":true,"force_upstream_stream":false},
            {"enabled":true,"chat_think_xml_tag":"thought"},
            {"enabled":true,"extract_markdown_images":true}
        ])
    );
}

#[test]
fn bidirectional_tools_pair_once_in_either_order_and_only_with_matching_scope() {
    let value = lower(json!([
        {"transform":"field_custom_tools_to_function","phase":"request","config":{"names":["*"]}},
        {"transform":"field_alias_reserved_tool_names","phase":"response","models":["grok-*"]},
        {"transform":"field_custom_tools_to_function","phase":"request","config":{"names":["*"]}},
        {"transform":"field_alias_reserved_tool_names","phase":"request","models":["grok-*"]},
        {"transform":"field_custom_tools_to_function","phase":"response","config":{"names":["*"]}},
        {"transform":"field_custom_tools_to_function","phase":"response","config":{"names":["edit"]}},
        {"transform":"field_custom_tools_to_function","phase":"response","enabled":false,"config":{"names":["*"]}},
        {"transform":"field_alias_reserved_tool_names","phase":"request","config":{"aliases":{"a":"b"}}},
        {"transform":"field_alias_reserved_tool_names","phase":"response","models":["m"],"config":{"aliases":{"a":"b"}}}
    ]));
    assert_eq!(value["transforms"], json!([]));
    assert_eq!(
        value["caps"],
        json!([
            {"enabled":true,"custom_tools_lowering":{"names":["*"]}},
            {"enabled":true,"models":["grok-*"],"tool_name_aliases":{"view_image":"client_view_image"}},
            {"enabled":true,"custom_tools_lowering":{"names":["*"]}},
            {"enabled":true,"custom_tools_lowering":{"names":["edit"]}},
            {"enabled":false,"custom_tools_lowering":{"names":["*"]}},
            {"enabled":true,"tool_name_aliases":{"a":"b"}},
            {"enabled":true,"models":["m"],"tool_name_aliases":{"a":"b"}}
        ])
    );
}

#[test]
fn aliases_lower_and_kept_rules_retain_order_phase_and_config() {
    let value = lower(json!([
        {"transform":"compress_user_message_images","phase":"request","config":{"output_format":"png"}},
        {"transform":"remove_anthropic_billing_header","phase":"request"},
        {"transform":"split_sse_frames","phase":"response"},
        {"transform":"think_xml_to_reasoning","phase":"response","config":{"tag":"t"}},
        {"transform":"js:local","phase":"response","config":{"x":1}},
        {"transform":"developer_to_system_role","phase":"request"},
        {"transform":"append_empty_user_message","phase":"request"},
        {"transform":"compress_assistant_output_images","phase":"response"},
        {"transform":"strip_reasoning","phase":"response","models":["m"],"enabled":false}
    ]));
    assert_eq!(
        value["transforms"],
        json!([
            {"transform":"prompt_strip_anthropic_billing_header","phase":"request","models":null,"enabled":true,"config":null},
            {"transform":"js:local","phase":"response","models":null,"enabled":true,"config":{"x":1}},
            {"transform":"reasoning_strip_output","phase":"response","models":["m"],"enabled":false,"config":null}
        ])
    );
    assert_eq!(value["media"]["compress_input"]["default_format"], "png");
    assert_eq!(value["media"]["compress_output"]["enabled"], true);
    assert_eq!(value["wire"]["sse_max_frame_length"], 131072);
    assert_eq!(value["caps"][0]["chat_think_xml_tag"], "t");
    assert_eq!(value["caps"][1]["system_role_wire"], "system");
    assert_eq!(value["caps"][2]["append_empty_user"], " ");
}

#[test]
fn historical_wire_and_capability_aliases_keep_their_direction() {
    let result = lower(json!([
        {"transform":"assistant_markdown_images_to_output","phase":"response"},
        {"transform":"assistant_output_images_to_markdown","phase":"response"},
        {"transform":"force_stream","phase":"request","config":{"enabled":true}},
        {"transform":"merge_consecutive_roles","phase":"request"},
        {"transform":"plaintext_reasoning_to_summary","phase":"response"},
        {"transform":"reasoning_content_delta","phase":"response"},
        {"transform":"strip_encrypted_reasoning","phase":"response"},
        {"transform":"strip_orphaned_tool_use","phase":"request"},
        {"transform":"system_to_developer_role","phase":"request"}
    ]));
    assert_eq!(result["transforms"], json!([]));
    assert_eq!(
        result["wire"],
        json!({
            "assistant_images_to_markdown":true, "strip_encrypted_reasoning":true,
            "chat_reasoning_wire":"reasoning_content", "responses_content_to_summary":true
        })
    );
    assert_eq!(
        result["caps"],
        json!([
            {"enabled":true,"extract_markdown_images":true},
            {"enabled":true,"force_upstream_stream":true},
            {"enabled":true,"merge_consecutive_roles":true},
            {"enabled":true,"strip_orphaned_tool_calls":true},
            {"enabled":true,"system_role_wire":"developer"}
        ])
    );
}

#[test]
fn patch_keeps_omitted_groups_absent_and_explicit_options_intact() {
    let mut rules = Some(
        serde_json::from_value(json!([
            {"transform":"strip_encrypted_reasoning","phase":"response"},
            {"transform":"strip_input_reasoning","phase":"request"}
        ]))
        .unwrap(),
    );
    let mut media = None;
    let mut wire = Some(DownstreamWireOptions {
        options: DownstreamWireFlatOptions {
            strip_encrypted_reasoning: Some(false),
            ..Default::default()
        },
        ..Default::default()
    });
    let mut caps = None;
    lower_legacy_update(&mut rules, &mut media, &mut wire, &mut caps).unwrap();
    assert!(media.is_none() && caps.is_none());
    assert_eq!(rules.unwrap()[0].transform, "reasoning_strip_input");
    let wire = wire.unwrap();
    assert_eq!(wire.strip_encrypted_reasoning, Some(false));
    assert!(DownstreamWireOptions::resolve_layers(&[&wire], "m").strip_encrypted_reasoning);
}
