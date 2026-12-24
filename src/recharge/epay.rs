//! EPay redirect and notification formats share the same field ordering.

mod v2;

use super::{
    AckOutcome, AckResponse, NotifyResult, PaymentAdapter, PaymentInitiation, PaymentUrls,
    SignatureError, Verification, VerifiedNotification, constant_time_eq, parse_form_urlencoded,
};
use crate::recharge::store::RechargeOrder;
use axum::http::{HeaderMap, Method, StatusCode};
use md5::{Digest, Md5};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

pub(super) enum EpayAdapter {
    V1,
    V2,
}

/// The gateway signs the original values, before URL encoding.
fn signing_text(pairs: &[(String, String)]) -> String {
    let mut signable: Vec<&(String, String)> = pairs
        .iter()
        .filter(|(key, value)| key != "sign" && key != "sign_type" && !value.is_empty())
        .collect();
    signable.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    signable
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn epay_sign(pairs: &[(String, String)], merchant_key: &str) -> String {
    let joined = signing_text(pairs);
    let mut hasher = Md5::new();
    hasher.update(joined.as_bytes());
    hasher.update(merchant_key.as_bytes());
    hex::encode(hasher.finalize())
}

fn config_str<'a>(config: &'a Value, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("")
}

#[async_trait::async_trait]
impl PaymentAdapter for EpayAdapter {
    fn type_id(&self) -> &'static str {
        match self {
            Self::V1 => "epay",
            Self::V2 => "epay_v2",
        }
    }

    fn currency_scale(&self, currency: &str) -> Result<u32, String> {
        if currency == "CNY" {
            Ok(2)
        } else {
            Err("epay currency must be CNY".to_string())
        }
    }

    fn secret_fields(&self) -> &'static [&'static str] {
        match self {
            Self::V1 => &["merchant_key"],
            Self::V2 => &["merchant_private_key"],
        }
    }

    fn validate_config(&self, config: &Value, _require_secrets: bool) -> Result<(), String> {
        let object = config
            .as_object()
            .ok_or_else(|| "config must be a JSON object".to_string())?;
        let allowed = match self {
            Self::V1 => &["merchant_key"][..],
            Self::V2 => &["merchant_private_key", "platform_public_key"][..],
        };
        for key in object.keys() {
            if !matches!(key.as_str(), "gateway_url" | "merchant_id" | "pay_type")
                && !allowed.contains(&key.as_str())
            {
                return Err(format!("unknown epay config field {key}"));
            }
        }
        let gateway = config_str(config, "gateway_url");
        let url = reqwest::Url::parse(gateway).map_err(|_| "invalid gateway URL")?;
        if !(url.scheme() == "https" || (matches!(self, Self::V1) && url.scheme() == "http"))
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || gateway.ends_with('/')
        {
            return Err("invalid EPay gateway URL".into());
        }
        if config_str(config, "merchant_id").trim().is_empty() {
            return Err("merchant_id must be non-empty".to_string());
        }
        match self {
            Self::V1 if config_str(config, "merchant_key").trim().is_empty() => {
                return Err("missing merchant key".into());
            }
            Self::V2 => v2::validate(config)?,
            _ => {}
        }
        if !config.get("pay_type").is_none_or(|value| value.is_string()) {
            return Err("pay_type must be a string".to_string());
        }
        Ok(())
    }

    async fn create_payment(
        &self,
        order: &RechargeOrder,
        config: &Value,
        urls: &PaymentUrls,
    ) -> Result<PaymentInitiation, String> {
        let gateway_url = config_str(config, "gateway_url");
        let merchant_key = config_str(config, "merchant_key");
        let pay_type = config_str(config, "pay_type");

        let mut pairs: Vec<(String, String)> = vec![
            (
                "pid".to_string(),
                config_str(config, "merchant_id").to_string(),
            ),
            ("out_trade_no".to_string(), order.id.clone()),
            ("notify_url".to_string(), urls.notify_url.clone()),
            ("return_url".to_string(), urls.return_url.clone()),
            ("name".to_string(), "Monoize Recharge".to_string()),
            ("money".to_string(), order.pay_amount.clone()),
        ];
        if !pay_type.is_empty() {
            pairs.push(("type".to_string(), pay_type.to_string()));
        }
        let path = match self {
            Self::V1 => {
                let sign = epay_sign(&pairs, merchant_key);
                pairs.push(("sign".to_string(), sign));
                pairs.push(("sign_type".to_string(), "MD5".to_string()));
                "submit.php"
            }
            Self::V2 => {
                v2::sign(&mut pairs, config)?;
                "api/pay/submit"
            }
        };

        let query = encode(&pairs);
        Ok(PaymentInitiation {
            url: format!("{gateway_url}/{path}?{query}"),
            provider_order_id: None,
        })
    }

    fn verify_notification(
        &self,
        method: &Method,
        _headers: &HeaderMap,
        raw_body: &[u8],
        query: &str,
        config: &Value,
    ) -> Result<Verification, SignatureError> {
        // RC-E3: GET carries parameters in the query, POST in the form body.
        let raw_params = if *method == Method::POST {
            String::from_utf8_lossy(raw_body).into_owned()
        } else {
            query.to_string()
        };
        let pairs = parse_form_urlencoded(&raw_params);
        let mut names = std::collections::HashSet::new();
        if !pairs.iter().all(|(name, _)| names.insert(name.as_str())) {
            return Err(SignatureError);
        }
        let get = |name: &str| field(&pairs, name);
        let merchant = get("pid").ok_or(SignatureError)?;
        if merchant != config_str(config, "merchant_id") {
            return Err(SignatureError);
        }
        match self {
            Self::V1 => {
                let key = config_str(config, "merchant_key");
                let sign = get("sign").ok_or(SignatureError)?;
                if key.is_empty()
                    || !constant_time_eq(
                        epay_sign(&pairs, key).as_bytes(),
                        sign.to_ascii_lowercase().as_bytes(),
                    )
                {
                    return Err(SignatureError);
                }
            }
            Self::V2 => v2::verify(&pairs, config)?,
        }
        let order_id = get("out_trade_no").ok_or(SignatureError)?.to_owned();
        let trade_no = get("trade_no").ok_or(SignatureError)?.to_owned();
        let result = if get("trade_status") == Some("TRADE_SUCCESS") {
            NotifyResult::Success
        } else {
            NotifyResult::Failure
        };
        Ok(Verification::Verified(VerifiedNotification {
            order_id,
            provider_order_id: Some(trade_no),
            result,
            paid_amount: get("money").map(str::to_owned),
            paid_currency: Some("CNY".to_string()),
        }))
    }

    fn supports_refund(&self) -> bool {
        matches!(self, Self::V2)
    }

    async fn payment_id(&self, order: &RechargeOrder, config: &Value) -> Result<String, String> {
        if !self.supports_refund() {
            return Err("EPay V1 requires manual refunds".into());
        }
        v2::paid_trade(order, config).await
    }

    async fn refund(
        &self,
        order: &RechargeOrder,
        refund: &super::Refund,
        config: &Value,
    ) -> Result<super::RefundOutcome, String> {
        match self {
            Self::V1 => Err("EPay V1 requires manual refunds".into()),
            Self::V2 => v2::refund(order, refund, config).await,
        }
    }

    fn ack(&self, outcome: AckOutcome) -> AckResponse {
        // RC-E5 mapping.
        let (status, body) = match outcome {
            AckOutcome::Credited | AckOutcome::Duplicate | AckOutcome::FailedRecorded => {
                (StatusCode::OK, "success")
            }
            AckOutcome::UnknownOrder => (StatusCode::OK, "fail"),
            AckOutcome::SignatureError => (StatusCode::BAD_REQUEST, "fail"),
        };
        AckResponse {
            status,
            content_type: "text/plain",
            body: body.to_string(),
        }
    }
}

fn field<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

fn encode(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{key}={}", utf8_percent_encode(value, NON_ALPHANUMERIC)))
        .collect::<Vec<_>>()
        .join("&")
}
