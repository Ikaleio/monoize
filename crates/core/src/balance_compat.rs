//! Compatibility response bodies shared by the authenticated endpoints of both hosts.
use axum::{
    Json,
    http::{HeaderValue, header::CACHE_CONTROL},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

fn no_store_json(value: Value) -> Response {
    let mut response = Json(value).into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub fn codex(available: bool, balance_usd: Option<String>) -> Response {
    let rate_limit_reached_type = if available {
        Value::Null
    } else {
        json!({ "type": "rate_limit_reached" })
    };

    no_store_json(json!({
        "plan_type": "unknown",
        "rate_limit": {
            "allowed": available,
            "limit_reached": !available,
            "primary_window": null,
            "secondary_window": null
        },
        "credits": {
            "has_credits": balance_usd.is_some() && available,
            "unlimited": balance_usd.is_none(),
            "balance": balance_usd
        },
        "spend_control": null,
        "additional_rate_limits": null,
        "rate_limit_reached_type": rate_limit_reached_type,
        "rate_limit_reset_credits": {
            "available_count": 0
        }
    }))
}

pub fn deepseek(available: bool, balance_usd: &str) -> Response {
    no_store_json(json!({
        "is_available": available,
        "balance_infos": [
            {
                "currency": "USD",
                "total_balance": balance_usd,
                "granted_balance": "0",
                "topped_up_balance": balance_usd
            }
        ]
    }))
}
