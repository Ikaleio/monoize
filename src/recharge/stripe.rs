//! Stripe protocol binding (`recharge-system.spec.md` §2.2).

use super::{
    AckOutcome, AckResponse, NotifyResult, PaymentAdapter, PaymentInitiation, PaymentUrls,
    SignatureError, Verification, VerifiedNotification, constant_time_eq,
};
use crate::recharge::store::RechargeOrder;
use crate::recharge::{
    Refund, RefundOutcome, RefundUpdate,
    amount::{decimals_equal, format_minor_units},
};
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

async fn stripe_json(response: reqwest::Response) -> Result<Value, String> {
    let bytes =
        monoize_core::bounded_response::read_response_body_with_limit(response, 1024 * 1024)
            .await
            .map_err(|error| format!("stripe response read failed: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("stripe response parse failed: {error}"))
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
        if config_str(config, "secret_key").trim().is_empty() {
            return Err("secret_key must be non-empty".to_string());
        }
        if require_secrets && config_str(config, "webhook_secret").trim().is_empty() {
            return Err("webhook_secret must be non-empty".to_string());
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
                "expires_at",
                crate::timestamps::parse(&order.expires_at)?
                    .as_second()
                    .to_string(),
            ),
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
            .header("Idempotency-Key", format!("checkout-{}", order.id))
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
        let session = stripe_json(response).await?;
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
        if *method != Method::POST || config_str(config, "webhook_secret").trim().is_empty() {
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
        if now.abs_diff(timestamp_secs) > SIGNATURE_TOLERANCE_SECS as u64 {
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
        if matches!(
            event_type,
            "refund.created" | "refund.updated" | "refund.failed"
        ) {
            if object.pointer("/metadata/monoize_refund").is_none() {
                return Ok(Verification::Ignored);
            }
            return refund_update(&object)
                .map(Verification::Refund)
                .map_err(|_| SignatureError);
        }
        let order_id = object
            .get("client_reference_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let provider_order_id = object.get("id").and_then(Value::as_str).map(str::to_string);

        // RC-T3 event mapping; everything else is acknowledged and ignored.
        let verified = match event_type {
            "checkout.session.completed" | "checkout.session.async_payment_succeeded" => {
                if object.get("payment_status").and_then(Value::as_str) != Some("paid") {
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

    async fn payment_id(&self, order: &RechargeOrder, config: &Value) -> Result<String, String> {
        let id = order
            .provider_order_id
            .as_deref()
            .ok_or("missing Checkout session")?;
        let session = get(config, &format!("checkout/sessions/{id}")).await?;
        if session["id"] != id
            || session["client_reference_id"] != order.id
            || session["amount_total"]
                .as_u64()
                .map(|amount| amount.to_string())
                != Some(minor_units_from_pay_amount(&order.pay_amount))
            || session["currency"] != order.pay_currency.to_lowercase()
            || session["payment_status"] != "paid"
        {
            return Err("Stripe session does not match the paid order".into());
        }
        required(&session, "payment_intent")
    }

    async fn refund(
        &self,
        order: &RechargeOrder,
        refund: &Refund,
        config: &Value,
    ) -> Result<RefundOutcome, String> {
        let object = if let Some(id) = &refund.provider_id {
            get(config, &format!("refunds/{id}")).await?
        } else if order.status == "refund_pending" {
            let list = get(
                config,
                &format!("refunds?payment_intent={}&limit=100", refund.payment_id),
            )
            .await?;
            let found = list["data"]
                .as_array()
                .ok_or("missing Stripe refunds")?
                .iter()
                .find(|item| item["metadata"]["monoize_refund"] == refund.reference);
            if let Some(found) = found {
                found.clone()
            } else {
                // Stripe may discard idempotency keys after a day. Never resubmit past that window.
                if jiff::Timestamp::now().as_second() - refund.started >= 23 * 3600 {
                    return Err("Stripe refund needs manual reconciliation".into());
                }
                return submit_refund(order, refund, config, true).await;
            }
        } else {
            return submit_refund(order, refund, config, false).await;
        };
        checked_outcome(order, refund, &object)
    }
}

async fn get(config: &Value, path: &str) -> Result<Value, String> {
    let response = http_client()
        .get(format!("{STRIPE_API_BASE}/v1/{path}"))
        .timeout(REQUEST_TIMEOUT)
        .bearer_auth(config_str(config, "secret_key"))
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !response.status().is_success() {
        return Err(format!("Stripe lookup failed with {}", response.status()));
    }
    stripe_json(response).await
}

fn required(object: &Value, key: &str) -> Result<String, String> {
    object[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("missing Stripe {key}"))
}

fn refund_update(object: &Value) -> Result<RefundUpdate, String> {
    let id = required(object, "id")?;
    let currency = required(object, "currency")?.to_uppercase();
    let scale = StripeAdapter.currency_scale(&currency)?;
    let amount = object["amount"]
        .as_u64()
        .ok_or("missing Stripe refund amount")?;
    let outcome = match required(object, "status")?.as_str() {
        "succeeded" => RefundOutcome::Succeeded(id),
        "failed" | "canceled" => RefundOutcome::Failed(Some(id)),
        "pending" | "requires_action" => RefundOutcome::Pending(id),
        _ => return Err("unknown Stripe refund status".into()),
    };
    Ok(RefundUpdate {
        order_id: required(&object["metadata"], "order_id")?,
        reference: required(&object["metadata"], "monoize_refund")?,
        payment_id: required(object, "payment_intent")?,
        amount: format_minor_units(amount.into(), scale),
        currency,
        outcome,
    })
}

fn checked_outcome(
    order: &RechargeOrder,
    refund: &Refund,
    object: &Value,
) -> Result<RefundOutcome, String> {
    let update = refund_update(object)?;
    if update.order_id != order.id
        || update.reference != refund.reference
        || update.payment_id != refund.payment_id
        || update.currency != order.pay_currency
        || !decimals_equal(&update.amount, &order.pay_amount)
    {
        return Err("Stripe refund does not match the order".into());
    }
    Ok(update.outcome)
}

async fn submit_refund(
    order: &RechargeOrder,
    refund: &Refund,
    config: &Value,
    retry: bool,
) -> Result<RefundOutcome, String> {
    let response = http_client()
        .post(format!("{STRIPE_API_BASE}/v1/refunds"))
        .timeout(REQUEST_TIMEOUT)
        .bearer_auth(config_str(config, "secret_key"))
        .header("Idempotency-Key", format!("refund-{}", refund.reference))
        .form(&[
            ("payment_intent", refund.payment_id.as_str()),
            ("amount", &minor_units_from_pay_amount(&order.pay_amount)),
            ("metadata[order_id]", order.id.as_str()),
            ("metadata[monoize_refund]", refund.reference.as_str()),
        ])
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let status = response.status();
    if !status.is_success() {
        if !retry && matches!(status.as_u16(), 400..=404) {
            return Ok(RefundOutcome::Failed(None));
        }
        return Err(format!("Stripe refund returned {status}"));
    }
    checked_outcome(order, refund, &stripe_json(response).await?)
}
