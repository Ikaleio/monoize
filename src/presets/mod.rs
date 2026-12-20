use serde_json::{Value, json};

pub fn provider_presets() -> Value {
    json!([
        {
            "id": "openai_official",
            "defaults": {
                "provider_type": "chat_completion",
                "chat_dialect": "openai",
                "base_url": "https://api.openai.com/v1",
                "models": {
                    "gpt-4.1": { "redirect": null, "multiplier": "1" },
                    "gpt-4.1-mini": { "redirect": null, "multiplier": "1" },
                    "gpt-4.1-nano": { "redirect": null, "multiplier": "1" },
                    "o1": { "redirect": null, "multiplier": "1" },
                    "o3": { "redirect": null, "multiplier": "1" },
                    "o3-mini": { "redirect": null, "multiplier": "1" },
                    "o4-mini": { "redirect": null, "multiplier": "1" }
                },
                "transforms": [],
                "capability_overrides": [
                    {
                        "enabled": true,
                        "models": ["o1*", "o3*", "o4*"],
                        "system_role_wire": "developer"
                    }
                ]
            }
        },
        {
            "id": "anthropic_claude",
            "defaults": {
                "provider_type": "messages",
                "base_url": "https://api.anthropic.com/v1",
                "models": {
                    "claude-sonnet-4": { "redirect": "claude-sonnet-4-20250514", "multiplier": "1" },
                    "claude-3.5-haiku": { "redirect": "claude-3-5-haiku-20241022", "multiplier": "1" }
                },
                "transforms": [],
                "capability_overrides": [
                    {
                        "enabled": true,
                        "models": ["claude-3.5-*"],
                        "reasoning_style": "budget",
                        "effort_budgets": {
                            "minimal": 1024, "low": 1024, "medium": 4096,
                            "high": 16384, "xhigh": 16384, "max": 16384
                        }
                    }
                ]
            }
        },
        {
            "id": "deepseek",
            "defaults": {
                "provider_type": "chat_completion",
                "chat_dialect": "deepseek",
                "base_url": "https://api.deepseek.com/v1",
                "models": {
                    "deepseek-r1": { "redirect": "deepseek-reasoner", "multiplier": "1" },
                    "deepseek-v3": { "redirect": "deepseek-chat", "multiplier": "1" }
                },
                "transforms": []
            }
        },
        {
            "id": "google_gemini",
            "defaults": {
                "provider_type": "gemini",
                "base_url": "https://generativelanguage.googleapis.com/v1beta",
                "models": {
                    "gemini-2.5-pro": { "redirect": null, "multiplier": "1" },
                    "gemini-2.5-flash": { "redirect": null, "multiplier": "1" }
                },
                "transforms": []
            }
        },
        {
            "id": "xai_grok",
            "defaults": {
                "provider_type": "chat_completion",
                "chat_dialect": "generic",
                "base_url": "https://api.x.ai",
                "models": {
                    "grok-4": { "redirect": null, "multiplier": "1" },
                    "grok-3": { "redirect": null, "multiplier": "1" }
                },
                "transforms": [],
                "capability_overrides": [
                    {
                        "enabled": true,
                        "models": ["grok-*"],
                        "tool_name_aliases": {"view_image": "client_view_image"}
                    }
                ]
            }
        }
    ])
}

pub fn apikey_presets() -> Value {
    json!([
        {
            "id": "chatui_think_xml",
            "defaults": {
                "max_multiplier": null,
                "transforms": [],
                "downstream_wire": {
                    "chat_reasoning_wire": "think_xml",
                    "chat_think_xml_tag": "think"
                }
            }
        },
        {
            "id": "raw_passthrough",
            "defaults": {
                "max_multiplier": null,
                "transforms": []
            }
        }
    ])
}
