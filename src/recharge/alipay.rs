//! Alipay Open Platform, page pay, RSA2 public-key mode.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use jiff::Timestamp;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rsa::{
    PrivateKey, PublicKey,
    pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    sha2::Sha256,
};
use std::collections::BTreeMap;

pub(super) struct Alipay;
type Params = BTreeMap<String, String>;

fn config_str<'a>(config: &'a Value, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("")
}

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


fn canonical(fields: &Params) -> String {
    fields.iter().filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

fn numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

#[async_trait::async_trait]
impl PaymentAdapter for Alipay {
    fn type_id(&self) -> &'static str { "alipay" }

    fn currency_scale(&self, currency: &str) -> Result<u32, String> {
        if currency == "CNY" { Ok(2) } else { Err("Alipay requires CNY".into()) }
    }

    fn secret_fields(&self) -> &'static [&'static str] { &["merchant_private_key"] }

    fn validate_config(&self, config: &Value, _: bool) -> Result<(), String> {
        let obj = config.as_object().ok_or("invalid Alipay config")?;
        if obj.keys().any(|k| !matches!(k.as_str(),
            "app_id" | "seller_id" | "merchant_private_key" | "platform_public_key" | "environment"))
            || !numeric(config_str(config, "app_id"))
            || !numeric(config_str(config, "seller_id"))
            || !matches!(config_str(config, "environment"), "sandbox" | "production")
        {
            return Err("invalid Alipay IDs or environment".into());
        }
        private(config)?;
        platform(config)?;
        Ok(())
    }

    async fn create_payment(
        &self, order: &RechargeOrder, config: &Value, urls: &PaymentUrls,
    ) -> Result<PaymentInitiation, String> {
        let gateway = match config_str(config, "environment") {
            "sandbox" if std::env::var("MONOIZE_ALIPAY_SANDBOX").as_deref() == Ok("1") => "https://openapi-sandbox.dl.alipaydev.com/gateway.do",
            "production" => "https://openapi.alipay.com/gateway.do",
            _ => return Err("invalid Alipay environment".into()),
        };
        let timestamp = Timestamp::now().to_zoned(jiff::tz::TimeZone::fixed(jiff::tz::offset(8)))
            .strftime("%Y-%m-%d %H:%M:%S").to_string();
        let biz = serde_json::json!({
            "out_trade_no": order.id,
            "total_amount": order.pay_amount,
            "subject": "Monoize Recharge",
            "product_code": "FAST_INSTANT_TRADE_PAY",
            "seller_id": config_str(config, "seller_id")
        });
        let mut fields = Params::from([
            ("app_id".into(), config_str(config, "app_id").into()),
            ("method".into(), "alipay.trade.page.pay".into()),
            ("charset".into(), "utf-8".into()),
            ("format".into(), "JSON".into()),
            ("sign_type".into(), "RSA2".into()),
            ("timestamp".into(), timestamp),
            ("version".into(), "1.0".into()),
            ("notify_url".into(), urls.notify_url.clone()),
            ("return_url".into(), urls.return_url.clone()),
            ("biz_content".into(), biz.to_string()),
        ]);
        let signature = private(config)?.pkcs1v15_sign::<Sha256>(canonical(&fields).as_bytes())
            .map_err(|_| "Alipay signing failed")?;
        fields.insert("sign".into(), STANDARD.encode(signature));
        let query = fields.iter().map(|(k,v)| format!("{k}={}", utf8_percent_encode(v, NON_ALPHANUMERIC)))
            .collect::<Vec<_>>().join("&");
        Ok(PaymentInitiation { url: format!("{gateway}?{query}"), provider_order_id: None })
    }

    fn verify_notification(
        &self, method: &Method, _: &HeaderMap, body: &[u8], query: &str, config: &Value,
    ) -> Result<Verification, SignatureError> {
        if *method != Method::POST || !query.is_empty() || body.len() > 65536 {
            return Err(SignatureError);
        }
        let mut fields = Params::new();
        for (k,v) in parse_form_urlencoded(std::str::from_utf8(body).map_err(|_| SignatureError)?) {
            if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || fields.insert(k, v).is_some() {
                return Err(SignatureError);
            }
        }
        // Requests include sign_type. Asynchronous notifications exclude it.
        if fields.remove("sign_type").as_deref() != Some("RSA2") {
            return Err(SignatureError);
        }
        let sig = STANDARD.decode(fields.remove("sign").ok_or(SignatureError)?)
            .map_err(|_| SignatureError)?;
        platform(config).map_err(|_| SignatureError)?
            .pkcs1v15_verify::<Sha256>(canonical(&fields).as_bytes(), &sig)
            .map_err(|_| SignatureError)?;
        let get = |k: &str| fields.get(k).map(String::as_str).filter(|v| !v.is_empty()).ok_or(SignatureError);
        if get("app_id")? != config_str(config, "app_id")
            || get("seller_id")? != config_str(config, "seller_id") {
            return Err(SignatureError);
        }
        match get("trade_status")? {
            "TRADE_SUCCESS" | "TRADE_FINISHED" => (),
            "WAIT_BUYER_PAY" | "TRADE_CLOSED" => return Ok(Verification::Ignored),
            _ => return Err(SignatureError),
        }
        if fields.contains_key("gmt_refund") || fields.contains_key("refund_fee") {
            return Ok(Verification::Ignored);
        }
        let amount = get("total_amount")?;
        let valid = amount.split_once('.').map_or_else(|| numeric(amount),
            |(a,b)| numeric(a) && numeric(b) && b.len() <= 2);
        if !valid || !numeric(get("trade_no")?) { return Err(SignatureError); }
        Ok(Verification::Verified(VerifiedNotification {
            order_id: get("out_trade_no")?.to_owned(),
            provider_order_id: Some(get("trade_no")?.to_owned()),
            result: NotifyResult::Success,
            paid_amount: Some(amount.to_owned()),
            paid_currency: Some("CNY".into()),
        }))
    }

    async fn payment_id(&self, _: &RechargeOrder, _: &Value) -> Result<String, String> {
        Err("Alipay refunds require manual processing".into())
    }

    fn ack(&self, outcome: AckOutcome) -> AckResponse {
        let ok = matches!(outcome, AckOutcome::Credited | AckOutcome::Duplicate);
        AckResponse {
            status: StatusCode::OK,
            content_type: "text/plain",
            body: if ok { "success" } else { "failure" }.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openssl_signed_notification() {
        let config = serde_json::json!({"app_id":"123","seller_id":"456","platform_public_key":"MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAzTnSLJM+srq9ZFKHCw3ZcTsJOHaosHsG5a0FbhyhcEbE9wqu2kgO5viGY9KUbkxiqycBd+swj4TXncNH6fASEC1WYRMFIMV3/+52BGJtuzfilF5gBWoU3fOm0wQFl5Cmq2xdAMWc3YtESOFzu3cvBXkK6SmAIVgKDGBC87mrcHiYnbRSQLPR5zdyHW9IMblNKkWzSPOEd1PY35gSmXPagMyvCHOiizXp3/SzQALmCZq98xzwRvv/QVmlARP4LnFqqkmr7Y27gQBlsDZoIn73qiBsllwRtBpENBM+Ug79GExv8XOs5Qom3oYoWhpdQYap6lry5rBy+Tkzb/YH49ExtQIDAQAB"});
        let raw = "app_id=123&out_trade_no=abc&seller_id=456&total_amount=2.50&trade_no=789&trade_status=TRADE_SUCCESS&sign_type=RSA2&sign=aZ%2FzI1OGXTCR3EsVi7nm5BnjlVe2BGBSj7eBqU%2BxKG%2B%2Bhqu5x2A9x%2BincAq7qsmvkRf7G4HtBOMyZd%2Bn9FuYDMopu2ZZsDwkjyhPeTXjcDP0cIsDdn8vWSNPsL3TyQomrL2RPSJxyCmLhj%2F1uXJG16jNllcmIjOZB%2Fqp3CHL11%2BlE%2B9IJeF5o%2FlR9B%2BJjYbGmv3%2F7C0MW97VGKwbxtlpJoJ4JCnCrqFLDsRzrBSGJNz%2BtzGV1zlyZB4k85jQ1%2FOhMIn4OjhG38fy7fTy8OCQhQcg2kEvnqKUu5BX3AcdzCrOUH1RtcwnQo6c3EHOUqhFTSinmwBtZLZw%2B5Vt%2B279Dw%3D%3D";
        let verify = |s: &str, c: &Value| Alipay.verify_notification(
            &Method::POST, &HeaderMap::new(), s.as_bytes(), "", c);
        assert!(matches!(verify(raw, &config), Ok(Verification::Verified(_))));
        assert!(verify(&raw.replace("2.50", "0.01"), &config).is_err());
        assert!(verify(&format!("{raw}&app_id=123"), &config).is_err());
        assert!(verify(&raw.replace("RSA2", "RSA"), &config).is_err());
        let mut other = config.clone();
        other["seller_id"] = "999".into();
        assert!(verify(raw, &other).is_err());
        assert_eq!(Alipay.ack(AckOutcome::Duplicate).body, "success");
        assert_eq!(Alipay.ack(AckOutcome::FailedRecorded).body, "failure");
    }
}
