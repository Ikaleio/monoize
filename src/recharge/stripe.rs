//! Stripe protocol binding (`recharge-system.spec.md` §2.2).

use super::{
    AckOutcome, AckResponse, NotifyResult, PaymentAdapter, PaymentInitiation, PaymentUrls,
    SignatureError, Verification, VerifiedNotification, constant_time_eq,
};
use crate::recharge::amount::format_minor_units;
use crate::recharge::store::RechargeOrder;
use axum::http::{HeaderMap, Method, StatusCode};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;
use std::sync::OnceLock;
use std::time::Duration;

pub struct StripeAdapter;

const STRIPE_API_BASE: &str = "https://api.stripe.com";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SIGNATURE_TOLERANCE_SECS: i64 = 300;

/// RC-P4: Stripe zero-decimal currency set.
const ZERO_DECIMAL: [&str; 16] = [
    "BIF", "CLP", "DJF", "GNF", "JPY", "KMF", "KRW", "MGA", "PYG", "RWF", "UGX", "VND", "VUV",
    "XAF", "XOF", "XPF",
];

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

async fn session_json(response: reqwest::Response) -> Result<Value, String> {
    let bytes = crate::bounded_response::read_response_body_with_limit(response, 1024 * 1024)
        .await
        .map_err(|error| format!("stripe session read failed: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("stripe session parse failed: {error}"))
}

fn config_str<'a>(config: &'a Value, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `pay_amount` carries exactly `scale` fractional digits (RC-U4), so the
/// minor-unit integer is the digit string with the point removed.
fn minor_units_from_pay_amount(pay_amount: &str) -> String {
    let stripped: String = pay_amount.chars().filter(|c| *c != '.').collect();
    let trimmed = stripped.trim_start_matches('0');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn compute_signature(secret: &str, timestamp: &str, raw_body: &[u8]) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(raw_body);
    hex::encode(mac.finalize().into_bytes())
}

#[async_trait::async_trait]
impl PaymentAdapter for StripeAdapter {
    fn type_id(&self) -> &'static str {
        "stripe"
    }

    fn currency_scale(&self, currency: &str) -> Result<u32, String> {
        let valid = currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase());
        if !valid {
            return Err("stripe currency must be a 3-letter uppercase ISO 4217 code".to_string());
        }
        Ok(if ZERO_DECIMAL.contains(&currency) {
            0
        } else {
            2
        })
    }

    fn secret_fields(&self) -> &'static [&'static str] {
        &["secret_key", "webhook_secret"]
    }

    fn validate_config(&self, config: &Value, require_secrets: bool) -> Result<(), String> {
        let object = config
            .as_object()
            .ok_or_else(|| "config must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "secret_key" | "webhook_secret") {
                return Err(format!("unknown stripe config field {key}"));
            }
        }
        if require_secrets {
            if config_str(config, "secret_key").is_empty() {
                return Err("secret_key must be non-empty".to_string());
            }
            if config_str(config, "webhook_secret").is_empty() {
                return Err("webhook_secret must be non-empty".to_string());
            }
        }
        Ok(())
    }

    fn supports_refund(&self) -> bool {
        true
    }

    async fn create_payment(
        &self,
        order: &RechargeOrder,
        config: &Value,
        urls: &PaymentUrls,
    ) -> Result<PaymentInitiation, String> {
        let unit_amount = minor_units_from_pay_amount(&order.pay_amount);
        let form: Vec<(&str, String)> = vec![
            ("mode", "payment".to_string()),
            (
                "line_items[0][price_data][currency]",
                order.pay_currency.to_lowercase(),
            ),
            ("line_items[0][price_data][unit_amount]", unit_amount),
            (
                "line_items[0][price_data][product_data][name]",
                "Monoize Recharge".to_string(),
            ),
            ("line_items[0][quantity]", "1".to_string()),
            ("client_reference_id", order.id.clone()),
            ("metadata[order_id]", order.id.clone()),
            ("success_url", urls.return_url.clone()),
            ("cancel_url", urls.cancel_url.clone()),
        ];
        let response = http_client()
            .post(format!("{STRIPE_API_BASE}/v1/checkout/sessions"))
            .timeout(REQUEST_TIMEOUT)
            .bearer_auth(config_str(config, "secret_key"))
            .form(&form)
            .send()
            .await
            .map_err(|error| format!("stripe request failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "stripe checkout session creation failed with status {}",
                response.status()
            ));
        }
        let session = session_json(response).await?;
        let url = session
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| "stripe session has no url".to_string())?
            .to_string();
        let session_id = session
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "stripe session has no id".to_string())?
            .to_string();
        Ok(PaymentInitiation {
            url,
            provider_order_id: Some(session_id),
        })
    }

    fn verify_notification(
        &self,
        method: &Method,
        headers: &HeaderMap,
        raw_body: &[u8],
        _query: &str,
        config: &Value,
    ) -> Result<Verification, SignatureError> {
        // RC-T2: POST only.
        if *method != Method::POST {
            return Err(SignatureError);
        }
        let header = headers
            .get("stripe-signature")
            .and_then(|value| value.to_str().ok())
            .ok_or(SignatureError)?;
        let mut timestamp: Option<&str> = None;
        let mut v1_signatures: Vec<&str> = Vec::new();
        for part in header.split(',') {
            match part.trim().split_once('=') {
                Some(("t", value)) => timestamp = Some(value),
                Some(("v1", value)) => v1_signatures.push(value),
                _ => {}
            }
        }
        let timestamp = timestamp.ok_or(SignatureError)?;
        let timestamp_secs = timestamp.parse::<i64>().map_err(|_| SignatureError)?;
        let now = jiff::Timestamp::now().as_second();
        if (now - timestamp_secs).abs() > SIGNATURE_TOLERANCE_SECS {
            return Err(SignatureError);
        }
        let expected = compute_signature(config_str(config, "webhook_secret"), timestamp, raw_body);
        let matched = v1_signatures
            .iter()
            .any(|candidate| constant_time_eq(expected.as_bytes(), candidate.as_bytes()));
        if !matched {
            return Err(SignatureError);
        }

        let event: Value = serde_json::from_slice(raw_body).map_err(|_| SignatureError)?;
        let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
        let object = event
            .pointer("/data/object")
            .cloned()
            .unwrap_or(Value::Null);
        let order_id = object
            .get("client_reference_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let provider_order_id = object.get("id").and_then(Value::as_str).map(str::to_string);

        // RC-T3 event mapping; everything else is acknowledged and ignored.
        let verified = match event_type {
            "checkout.session.completed" | "checkout.session.async_payment_succeeded" => {
                if event_type == "checkout.session.completed"
                    && object.get("payment_status").and_then(Value::as_str) != Some("paid")
                {
                    return Ok(Verification::Ignored);
                }
                let currency = object
                    .get("currency")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_uppercase();
                let paid_amount = object
                    .get("amount_total")
                    .and_then(Value::as_i64)
                    .map(|total| {
                        let scale = self.currency_scale(&currency).unwrap_or(2);
                        format_minor_units(total as i128, scale)
                    });
                VerifiedNotification {
                    order_id,
                    provider_order_id,
                    result: NotifyResult::Success,
                    paid_amount,
                    paid_currency: Some(currency),
                }
            }
            "checkout.session.async_payment_failed" => VerifiedNotification {
                order_id,
                provider_order_id,
                result: NotifyResult::Failure,
                paid_amount: None,
                paid_currency: None,
            },
            "checkout.session.expired" => VerifiedNotification {
                order_id,
                provider_order_id,
                result: NotifyResult::Expired,
                paid_amount: None,
                paid_currency: None,
            },
            _ => return Ok(Verification::Ignored),
        };
        Ok(Verification::Verified(verified))
    }

    fn ack(&self, outcome: AckOutcome) -> AckResponse {
        // RC-T4 mapping.
        let (status, body) = match outcome {
            AckOutcome::SignatureError => {
                (StatusCode::BAD_REQUEST, r#"{"error":"invalid signature"}"#)
            }
            _ => (StatusCode::OK, r#"{"received":true}"#),
        };
        AckResponse {
            status,
            content_type: "application/json",
            body: body.to_string(),
        }
    }

    async fn refund(&self, order: &RechargeOrder, config: &Value) -> Result<(), String> {
        let session_id = order
            .provider_order_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "order has no stripe session id".to_string())?;
        let secret_key = config_str(config, "secret_key");
        let session_response = http_client()
            .get(format!(
                "{STRIPE_API_BASE}/v1/checkout/sessions/{session_id}"
            ))
            .timeout(REQUEST_TIMEOUT)
            .bearer_auth(secret_key)
            .send()
            .await
            .map_err(|error| format!("stripe session lookup failed: {error}"))?;
        if !session_response.status().is_success() {
            return Err(format!(
                "stripe session lookup failed with status {}",
                session_response.status()
            ));
        }
        let session = session_json(session_response).await?;
        let payment_intent = session
            .get("payment_intent")
            .and_then(Value::as_str)
            .ok_or_else(|| "stripe session has no payment_intent".to_string())?;
        let response = http_client()
            .post(format!("{STRIPE_API_BASE}/v1/refunds"))
            .timeout(REQUEST_TIMEOUT)
            .bearer_auth(secret_key)
            .form(&[("payment_intent", payment_intent)])
            .send()
            .await
            .map_err(|error| format!("stripe refund failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "stripe refund failed with status {}",
                response.status()
            ));
        }
        Ok(())
    }
}
