//! Direct Alipay page payments in RSA2 public-key mode.

mod gateway;
mod refunds;

use super::amount::decimals_equal;
use super::rsa_keys::{platform, private};
use super::*;
use gateway::{endpoint, post, signed_fields, timestamp};
use jiff::Timestamp;
use rsa::traits::PublicKeyParts;
use serde_json::json;

pub(super) struct Alipay;

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn yuan(text: &str) -> bool {
    text.split_once('.').map_or_else(
        || digits(text),
        |(whole, fraction)| digits(whole) && digits(fraction) && fraction.len() <= 2,
    )
}

// price fields can be strings or JSON numbers. Keep the exact decimal spelling.
fn field<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).map(|v| match v {
        Value::String(s) => s.as_str(),
        Value::Number(n) => n.as_str(),
        _ => "",
    })
}

// Alipay does not echo a gateway name in notifications. Include the environment
// in the signed merchant order number, not an unsigned callback parameter.
fn prefix(config: &Value) -> &'static str {
    if config["environment"] == "sandbox" {
        "sandbox_"
    } else {
        ""
    }
}

fn order_number(config: &Value, order: &RechargeOrder) -> String {
    format!("{}{}", prefix(config), order.id)
}

fn payment<'a>(
    config: &Value,
    get: impl Fn(&str) -> Option<&'a str>,
) -> Result<VerifiedNotification, &'static str> {
    let id = get("out_trade_no")
        .and_then(|id| id.strip_prefix(prefix(config)))
        .ok_or("missing or mismatched order number")?;
    let trade = get("trade_no").ok_or("missing trade number")?;
    let amount = get("total_amount").ok_or("missing amount")?;
    if get("currency").is_some_and(|value| value != "CNY") {
        return Err("wrong payment currency");
    }
    if id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || !digits(trade)
        || trade.len() > 64
        || !yuan(amount)
        || decimals_equal(amount, "0")
    {
        return Err("invalid order number, trade number or amount");
    }
    let present = |name| get(name).filter(|value| !value.is_empty());
    let fee = present("refund_fee");
    let refund = |v: &str| !yuan(v) || !decimals_equal(v, "0");
    let reference = present("out_biz_no");
    let status = match get("trade_status") {
        Some("TRADE_SUCCESS" | "TRADE_FINISHED") => NotifyResult::Success,
        Some("TRADE_CLOSED") => NotifyResult::Expired,
        Some("WAIT_BUYER_PAY") => NotifyResult::Waiting,
        _ => return Err("invalid trade status"),
    };
    // gmt_close alone is not a refund: a paid trade can also finish normally.
    // A closed trade may be either an unpaid timeout or a full reversal.
    let result = if present("gmt_refund").is_some()
        || fee.is_some_and(refund)
        || present("send_back_fee").is_some_and(refund)
        || (status == NotifyResult::Expired
            && (present("gmt_payment").is_some()
                || present("send_pay_date").is_some()
                || reference.is_some()))
    {
        NotifyResult::Review {
            refund_fee: fee.map(str::to_owned),
            reference: reference.map(str::to_owned),
        }
    } else if reference.is_some() {
        // A revenue-sharing notice is not a payment notice. Query the trade itself.
        tracing::warn!(
            order_id = id,
            trade,
            "Alipay business event, awaiting trade query"
        );
        NotifyResult::Waiting
    } else {
        if status == NotifyResult::Expired && fee.is_none() {
            tracing::warn!(
                order_id = id,
                trade,
                "Alipay trade closed without a refund amount"
            );
        }
        status
    };
    Ok(VerifiedNotification {
        order_id: id.into(),
        provider_order_id: Some(trade.into()),
        result,
        paid_amount: Some(amount.into()),
        paid_currency: Some("CNY".into()),
    })
}

async fn query(order: &RechargeOrder, config: &Value) -> Result<Option<Value>, QueryError> {
    let number = order_number(config, order);
    let data = post(
        config,
        "alipay.trade.query",
        &json!({"out_trade_no": number}),
    )
    .await?;
    match (data["code"].as_str(), data["sub_code"].as_str()) {
        (Some("40004"), Some("ACQ.TRADE_NOT_EXIST")) => Ok(None),
        (Some("10000"), _) if data["out_trade_no"] == number => Ok(Some(data)),
        (code, sub) => Err(QueryError::Rejected(format!(
            "Alipay trade query rejected or mismatched: {code:?} {sub:?}"
        ))),
    }
}

#[async_trait::async_trait]
impl PaymentAdapter for Alipay {
    fn type_id(&self) -> &'static str {
        "alipay"
    }

    fn currency_scale(&self, currency: &str) -> Result<u32, String> {
        if currency != "CNY" {
            return Err("Alipay requires CNY".into());
        }
        Ok(2)
    }

    fn secret_fields(&self) -> &'static [&'static str] {
        &["merchant_private_key"]
    }

    fn validate_config(&self, config: &Value, _: bool) -> Result<(), String> {
        let fields = config.as_object().ok_or("invalid Alipay configuration")?;
        if fields.keys().any(|k| {
            !matches!(
                k.as_str(),
                "app_id"
                    | "seller_id"
                    | "merchant_private_key"
                    | "platform_public_key"
                    | "environment"
            )
        }) {
            return Err("unknown Alipay configuration field".into());
        }
        endpoint(config)?;
        for (key, max) in [("app_id", 32), ("seller_id", 30)] {
            let id = config_str(config, key);
            if !digits(id) || id.len() > max {
                return Err(format!("invalid Alipay {key}"));
            }
        }
        let merchant = private(config).map_err(|_| "invalid Alipay application private key")?;
        let alipay = platform(config).map_err(|_| "invalid Alipay public key")?;
        if merchant.n().bit_width() != 2048
            || alipay.n().bit_width() != 2048
            || merchant.validate().is_err()
        {
            return Err("Alipay RSA2 requires valid 2048-bit RSA keys".into());
        }
        if merchant.n() == alipay.n() {
            return Err("Use Alipay's public key, not the application's public key".into());
        }
        Ok(())
    }

    fn supports_query(&self) -> bool {
        true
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
        let mut url = reqwest::Url::parse(endpoint(config)?).map_err(|e| e.to_string())?;
        let biz = json!({
            "out_trade_no": order_number(config, order),
            "total_amount": order.pay_amount,
            "subject": "Monoize Recharge",
            "product_code": "FAST_INSTANT_TRADE_PAY",
            "time_expire": timestamp(crate::timestamps::parse(&order.expires_at)?),
        });
        let fields = signed_fields(config, "alipay.trade.page.pay", &biz, Some(urls))?;
        url.query_pairs_mut().extend_pairs(fields);
        Ok(PaymentInitiation {
            url: url.into(),
            provider_order_id: None,
        })
    }

    fn verify_notification(
        &self,
        method: &Method,
        _: &HeaderMap,
        body: &[u8],
        query: &str,
        config: &Value,
    ) -> Result<Verification, SignatureError> {
        if method != Method::POST || !query.is_empty() || body.len() > 65536 {
            return Err(SignatureError);
        }
        let fields = gateway::notification(config, body)?;
        let get = |key: &str| fields.get(key).map(String::as_str);
        let app_id = config_str(config, "app_id");
        let reason = if get("app_id") != Some(app_id)
            || get("auth_app_id").is_some_and(|v| !v.is_empty() && v != app_id)
            || get("seller_id")
                .is_some_and(|v| !v.is_empty() && v != config_str(config, "seller_id"))
            || get("notify_type").is_some_and(|v| v != "trade_status_sync")
        {
            "wrong Alipay application, seller or event type"
        } else {
            match payment(config, get) {
                Ok(verified) => return Ok(Verification::Verified(verified)),
                Err(reason) => reason,
            }
        };
        tracing::warn!(
            order_id = get("out_trade_no"),
            reason,
            "rejected signed Alipay notification"
        );
        Err(SignatureError)
    }

    fn ack(&self, outcome: AckOutcome) -> AckResponse {
        let ok = matches!(outcome, AckOutcome::Credited | AckOutcome::Duplicate);
        AckResponse {
            status: if ok {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            },
            content_type: "text/plain",
            body: if ok { "success" } else { "fail" }.into(),
        }
    }

    async fn query_payment(
        &self,
        order: &RechargeOrder,
        config: &Value,
    ) -> Result<Option<VerifiedNotification>, QueryError> {
        let Some(data) = query(order, config).await? else {
            return Ok(None);
        };
        if data["trade_status"] == "WAIT_BUYER_PAY" && data.get("trade_no").is_none() {
            // Alipay may not have assigned a trade number yet.
            return Ok(Some(VerifiedNotification {
                order_id: order.id.clone(),
                provider_order_id: None,
                result: NotifyResult::Waiting,
                paid_amount: field(&data, "total_amount").map(str::to_owned),
                paid_currency: Some("CNY".into()),
            }));
        }
        payment(config, |k| field(&data, k))
            .map(Some)
            .map_err(|reason| QueryError::Rejected(reason.into()))
    }

    async fn payment_id(&self, order: &RechargeOrder, config: &Value) -> Result<String, String> {
        refunds::paid_trade(order, config).await
    }

    async fn refund(
        &self,
        order: &RechargeOrder,
        refund: &Refund,
        config: &Value,
    ) -> Result<RefundOutcome, String> {
        refunds::refund(order, refund, config).await
    }
}
