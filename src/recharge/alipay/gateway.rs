//! Alipay signs decoded request fields but the original JSON bytes on replies.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use rsa::sha2::Sha256;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{collections::BTreeMap, sync::OnceLock, time::Duration};

type Fields = BTreeMap<String, String>;

pub(super) fn endpoint(config: &Value) -> Result<&'static str, String> {
    match config_str(config, "environment") {
        "production" => Ok("https://openapi.alipay.com/gateway.do"),
        "sandbox" => Ok("https://openapi-sandbox.dl.alipaydev.com/gateway.do"),
        _ => Err("Choose an Alipay environment".into()),
    }
}

pub(super) fn timestamp(time: Timestamp) -> String {
    jiff::tz::offset(8)
        .to_datetime(time)
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn canonical(fields: &Fields) -> String {
    let mut text = String::new();
    for (key, value) in fields {
        if value.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('&');
        }
        text.push_str(key);
        text.push('=');
        text.push_str(value);
    }
    text
}

pub(super) fn signed_fields(
    config: &Value,
    method: &str,
    biz: &Value,
    urls: Option<&PaymentUrls>,
) -> Result<Fields, String> {
    let mut fields = Fields::from([
        ("app_id".into(), config_str(config, "app_id").into()),
        ("method".into(), method.into()),
        ("charset".into(), "utf-8".into()),
        ("format".into(), "JSON".into()),
        ("sign_type".into(), "RSA2".into()),
        ("timestamp".into(), timestamp(Timestamp::now())),
        ("version".into(), "1.0".into()),
        ("biz_content".into(), biz.to_string()),
    ]);
    if let Some(urls) = urls {
        fields.insert("notify_url".into(), urls.notify_url.clone());
        fields.insert("return_url".into(), urls.return_url.clone());
    }
    let signature = private(config)?
        .pkcs1v15_sign::<Sha256>(canonical(&fields).as_bytes())
        .map_err(|_| "Alipay request signing failed")?;
    fields.insert("sign".into(), STANDARD.encode(signature));
    Ok(fields)
}

fn verify(config: &Value, text: &str, sign: &str) -> Result<(), SignatureError> {
    let signature = STANDARD.decode(sign).map_err(|_| SignatureError)?;
    platform(config)
        .map_err(|_| SignatureError)?
        .pkcs1v15_verify::<Sha256>(text.as_bytes(), &signature)
        .map_err(|_| SignatureError)
}

// Alipay joins decoded fields with '&'. Business fields must be independent
// parameters, never hidden in an unrelated field's value.
fn ambiguous_value(value: &str) -> bool {
    value.split('&').skip(1).any(|part| {
        matches!(
            part.split_once('='),
            Some((
                "app_id"
                    | "auth_app_id"
                    | "seller_id"
                    | "notify_type"
                    | "trade_no"
                    | "out_trade_no"
                    | "total_amount"
                    | "trade_status"
                    | "gmt_refund"
                    | "refund_fee"
                    | "out_biz_no"
                    | "gmt_payment"
                    | "gmt_close"
                    | "send_back_fee"
                    | "currency",
                _
            ))
        )
    })
}

pub(super) fn notification(config: &Value, body: &[u8]) -> Result<Fields, SignatureError> {
    endpoint(config).map_err(|_| SignatureError)?;
    let mut fields = Fields::new();
    for (key, value) in
        parse_form_urlencoded(std::str::from_utf8(body).map_err(|_| SignatureError)?)
    {
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || ambiguous_value(&value)
            || fields.insert(key, value).is_some()
        {
            return Err(SignatureError);
        }
    }
    // Only callbacks omit sign_type from the signature.
    if fields.remove("sign_type").as_deref() != Some("RSA2") {
        return Err(SignatureError);
    }
    let signature = fields.remove("sign").ok_or(SignatureError)?;
    verify(config, &canonical(&fields), &signature)?;
    Ok(fields)
}

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    alipay_trade_query_response: Option<&'a RawValue>,
    #[serde(borrow)]
    alipay_trade_refund_response: Option<&'a RawValue>,
    #[serde(borrow)]
    alipay_trade_fastpay_refund_query_response: Option<&'a RawValue>,
    sign: String,
}

async fn signed_response(config: &Value, method: &str, biz: &Value) -> Result<Value, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    // Alipay selects the response encoding from the URL, not the form body.
    let mut fields = signed_fields(config, method, biz, None)?;
    let charset = fields.remove("charset").expect("signed Alipay charset");
    let response = CLIENT
        .get_or_init(reqwest::Client::new)
        .post(endpoint(config)?)
        .query(&[("charset", charset)])
        .timeout(Duration::from_secs(10))
        .form(&fields)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.without_url().to_string())?;
    let bytes =
        monoize_core::bounded_response::read_response_body_with_limit(response, 1024 * 1024)
            .await
            .map_err(|e| e.to_string())?;
    let envelope: Envelope<'_> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let raw = match method {
        "alipay.trade.query" => envelope.alipay_trade_query_response,
        "alipay.trade.refund" => envelope.alipay_trade_refund_response,
        "alipay.trade.fastpay.refund.query" => envelope.alipay_trade_fastpay_refund_query_response,
        _ => None,
    }
    .ok_or("missing Alipay response node")?
    .get();
    verify(config, raw, &envelope.sign).map_err(|_| "invalid Alipay response signature")?;
    serde_json::from_str(raw).map_err(|e| e.to_string())
}

pub(super) async fn post(config: &Value, method: &str, biz: &Value) -> Result<Value, QueryError> {
    let data = signed_response(config, method, biz)
        .await
        .map_err(QueryError::Request)?;
    if matches!(data["code"].as_str(), Some("20000" | "40005")) {
        return Err(QueryError::Request(format!(
            "Alipay gateway error: {} {}",
            data["code"], data["sub_code"]
        )));
    }
    if ["app_id", "seller_id"]
        .iter()
        .any(|&key| data.get(key).is_some_and(|v| v != &config[key]))
    {
        return Err(QueryError::Rejected("wrong Alipay merchant".into()));
    }
    Ok(data)
}
