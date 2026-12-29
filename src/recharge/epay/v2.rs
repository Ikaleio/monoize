//! Rainbow EPay V2 uses SHA256WithRSA over the unescaped, sorted form fields.

use super::{SignatureError, config_str, encode, field, signing_text};
use crate::recharge::{RechargeOrder, Refund, RefundOutcome, amount::decimals_equal};
use base64::{Engine, engine::general_purpose::STANDARD};
use jiff::Timestamp;
use monoize_core::ssrf::{OutboundRequest, SsrfPolicy, UntrustedHttpClient};
use rsa::{
    PrivateKey, PublicKey,
    pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    sha2::Sha256,
};
use serde_json::Value;
use std::time::Duration;

type Fields = Vec<(String, String)>;

fn der(raw: &str) -> Result<Vec<u8>, String> {
    // Merchants receive either a PEM block or its unwrapped base64 payload.
    let encoded: String = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .flat_map(str::split_whitespace)
        .collect();
    STANDARD
        .decode(encoded)
        .map_err(|_| "invalid base64 key".into())
}

fn private(config: &Value) -> Result<PrivateKey, String> {
    let bytes = der(config_str(config, "merchant_private_key"))?;
    PrivateKey::from_pkcs8_der(&bytes)
        .or_else(|_| PrivateKey::from_pkcs1_der(&bytes))
        .map_err(|_| "invalid merchant private key".into())
}

fn platform(config: &Value) -> Result<PublicKey, String> {
    let bytes = der(config_str(config, "platform_public_key"))?;
    PublicKey::from_public_key_der(&bytes)
        .or_else(|_| PublicKey::from_pkcs1_der(&bytes))
        .map_err(|_| "invalid platform public key".into())
}

pub(super) fn validate(config: &Value) -> Result<(), String> {
    private(config)?;
    platform(config)?;
    Ok(())
}

pub(super) fn sign(fields: &mut Fields, config: &Value) -> Result<(), String> {
    fields.push(("timestamp".into(), Timestamp::now().as_second().to_string()));
    let signature = private(config)?
        .pkcs1v15_sign::<Sha256>(signing_text(fields).as_bytes())
        .map_err(|_| "EPay signing failed")?;
    fields.push(("sign_type".into(), "RSA".into()));
    fields.push(("sign".into(), STANDARD.encode(signature)));
    Ok(())
}

pub(super) fn verify(fields: &[(String, String)], config: &Value) -> Result<(), SignatureError> {
    let timestamp = field(fields, "timestamp")
        .and_then(|t| t.parse::<i64>().ok())
        .ok_or(SignatureError)?;
    if field(fields, "sign_type") != Some("RSA")
        || Timestamp::now().as_second().abs_diff(timestamp) > 300
    {
        return Err(SignatureError);
    }
    let signature = STANDARD
        .decode(field(fields, "sign").ok_or(SignatureError)?)
        .map_err(|_| SignatureError)?;
    platform(config)
        .map_err(|_| SignatureError)?
        .pkcs1v15_verify::<Sha256>(signing_text(fields).as_bytes(), &signature)
        .map_err(|_| SignatureError)
}

async fn post(config: &Value, endpoint: &str, mut fields: Fields) -> Result<Fields, String> {
    let gateway = config_str(config, "gateway_url");
    fields.push(("pid".into(), config_str(config, "merchant_id").into()));
    sign(&mut fields, config)?;
    let client = UntrustedHttpClient::from_policy(SsrfPolicy::default())?;
    let response = client
        .send(OutboundRequest {
            method: reqwest::Method::POST,
            url: &format!("{gateway}/api/pay/{endpoint}"),
            headers: &[(
                "content-type".into(),
                "application/x-www-form-urlencoded".into(),
            )],
            body: Some(encode(&fields).into()),
            timeout: Duration::from_secs(15),
        })
        .await?;
    if !response.status().is_success() {
        return Err(format!("EPay returned {}", response.status()));
    }
    let data = monoize_core::bounded_response::read_response_body_with_limit(response, 1024 * 1024)
        .await
        .map_err(|e| e.to_string())?;
    let body: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    let fields: Fields = body
        .as_object()
        .ok_or("invalid EPay response")?
        .iter()
        .filter_map(|(name, value)| {
            let value = match value {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            Some((name.clone(), value))
        })
        .collect();
    verify(&fields, config).map_err(|_| "invalid EPay response signature")?;
    Ok(fields)
}

/// A refund must still refer to the paid trade on the currently configured merchant.
pub(super) async fn paid_trade(order: &RechargeOrder, config: &Value) -> Result<String, String> {
    let trade = order
        .provider_order_id
        .as_deref()
        .ok_or("missing EPay trade")?;
    let result = post(
        config,
        "query",
        vec![("out_trade_no".into(), order.id.clone())],
    )
    .await?;
    let get = |key| field(&result, key);
    if get("code") != Some("0")
        || get("status") != Some("1")
        || get("pid") != Some(config_str(config, "merchant_id"))
        || get("trade_no") != Some(trade)
        || get("out_trade_no") != Some(&order.id)
        || !get("money").is_some_and(|amount| decimals_equal(amount, &order.pay_amount))
        || get("refundmoney").is_some_and(|amount| !decimals_equal(amount, "0"))
    {
        return Err("EPay order does not match the paid trade".into());
    }
    Ok(trade.to_owned())
}

pub(super) async fn refund(
    order: &RechargeOrder,
    refund: &Refund,
    config: &Value,
) -> Result<RefundOutcome, String> {
    let reference = ("out_refund_no".into(), refund.reference.clone());
    let retry = order.status == "refund_pending";
    if retry {
        let result = post(config, "refundquery", vec![reference.clone()]).await?;
        if field(&result, "code") == Some("0") {
            return refund_result(order, refund, &result, true);
        }
        if refund.provider_id.is_some()
            || Timestamp::now().as_second() - refund.started >= 23 * 3600
        {
            return Err("EPay refund needs manual reconciliation".into());
        }
    }
    let result = post(
        config,
        "refund",
        vec![
            reference,
            ("trade_no".into(), refund.payment_id.clone()),
            ("money".into(), order.pay_amount.clone()),
        ],
    )
    .await?;
    if field(&result, "code") != Some("0") {
        // A duplicate-merchant-reference error is not evidence the first call failed.
        if retry || field(&result, "code").is_none() {
            return Err("EPay refund requires reconciliation".into());
        }
        return Ok(RefundOutcome::Failed(None));
    }
    refund_result(order, refund, &result, false)
}

fn refund_result(
    order: &RechargeOrder,
    refund: &Refund,
    fields: &[(String, String)],
    query: bool,
) -> Result<RefundOutcome, String> {
    let get = |name| field(fields, name);
    if get("out_refund_no") != Some(&refund.reference)
        || get("trade_no") != Some(&refund.payment_id)
        || (query && get("out_trade_no") != Some(&order.id))
        || !get("money").is_some_and(|amount| decimals_equal(amount, &order.pay_amount))
    {
        return Err("mismatched EPay refund".into());
    }
    let id = get("refund_no").ok_or("missing EPay refund id")?.to_owned();
    match get("status") {
        Some("0") => Ok(RefundOutcome::Failed(Some(id))),
        Some("1") => Ok(RefundOutcome::Succeeded(id)),
        None if !query => Ok(RefundOutcome::Succeeded(id)),
        _ => Ok(RefundOutcome::Pending(id)),
    }
}
