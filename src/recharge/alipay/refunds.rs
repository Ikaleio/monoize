use super::*;

pub(super) async fn paid_trade(order: &RechargeOrder, config: &Value) -> Result<String, String> {
    let data = query(order, config).await?.ok_or("missing Alipay trade")?;
    let verified = payment(config, |name| field(&data, name))?;
    if data["trade_status"] != "TRADE_SUCCESS"
        || verified.result != NotifyResult::Success
        || verified.provider_order_id != order.provider_order_id
        || order.error_code.as_deref() == Some("alipay_refund_review")
        || !verified
            .paid_amount
            .as_deref()
            .is_some_and(|v| decimals_equal(v, &order.pay_amount))
    {
        return Err("Alipay trade does not match a refundable payment".into());
    }
    verified
        .provider_order_id
        .ok_or_else(|| "missing Alipay trade number".into())
}

fn matches_amount(data: &Value, key: &str, order: &RechargeOrder) -> bool {
    field(data, key).is_some_and(|v| yuan(v) && decimals_equal(v, &order.pay_amount))
}

fn check_refund(
    data: &Value,
    order: &RechargeOrder,
    refund: &Refund,
    config: &Value,
) -> Result<(), String> {
    if data
        .get("out_trade_no")
        .is_some_and(|v| *v != order_number(config, order))
        || data
            .get("trade_no")
            .is_some_and(|v| v != &refund.payment_id)
        || data
            .get("out_request_no")
            .is_some_and(|v| v != &refund.reference)
        || (data.get("total_amount").is_some() && !matches_amount(data, "total_amount", order))
        || (data.get("refund_amount").is_some() && !matches_amount(data, "refund_amount", order))
    {
        return Err("mismatched Alipay refund".into());
    }
    Ok(())
}

async fn lookup(
    order: &RechargeOrder,
    refund: &Refund,
    config: &Value,
    request: &Value,
) -> Result<Option<RefundOutcome>, String> {
    let data = post(config, "alipay.trade.fastpay.refund.query", request).await?;
    check_refund(&data, order, refund, config)?;
    if data["code"] != "10000" {
        return Err(format!("Alipay refund query failed: {}", data["sub_code"]));
    }
    if data.get("refund_status").is_none() {
        // Alipay also omits the status when no request arrived. Reuse exactly the
        // same request, never release the reservation on the strength of absence.
        if Timestamp::now().as_second() - refund.started >= 23 * 3600 {
            return Err("Alipay refund needs manual reconciliation".into());
        }
        return Ok(None);
    }
    if data["refund_status"] != "REFUND_SUCCESS"
        || data.get("trade_no").is_none()
        || data.get("out_trade_no").is_none()
        || data.get("out_request_no").is_none()
        || data.get("refund_amount").is_none()
    {
        return Err("unconfirmed or mismatched Alipay refund".into());
    }
    Ok(Some(RefundOutcome::Succeeded(refund.reference.clone())))
}

pub(super) async fn refund(
    order: &RechargeOrder,
    refund: &Refund,
    config: &Value,
) -> Result<RefundOutcome, String> {
    let mut request = json!({
        "trade_no": refund.payment_id,
        "out_request_no": refund.reference,
    });
    let retry = order.status == "refund_pending";
    if retry && let Some(outcome) = lookup(order, refund, config, &request).await? {
        return Ok(outcome);
    }
    request["refund_amount"] = order.pay_amount.clone().into();
    let data = post(config, "alipay.trade.refund", &request).await?;
    check_refund(&data, order, refund, config)?;
    // A refusal on a retry says nothing about the first call. Even on the first
    // call, system errors, duplicate references and closed trades are ambiguous.
    if !retry
        && data["code"] == "40004"
        && data.get("fund_change").is_none()
        && data.get("refund_fee").is_none()
        && matches!(
            data["sub_code"].as_str(),
            Some(
                "ACQ.SELLER_BALANCE_NOT_ENOUGH"
                    | "ACQ.TRADE_NOT_ALLOW_REFUND"
                    | "ACQ.TRADE_HAS_FINISHED"
                    | "ACQ.INVALID_PARAMETER"
                    | "ACQ.BUYER_NOT_EXIST"
                    | "ACQ.REFUND_ACCOUNT_NOT_EXIST"
                    | "ACQ.CURRENCY_NOT_SUPPORT"
            )
        )
    {
        return Ok(RefundOutcome::Failed(None));
    }
    if data["code"] == "10000"
        && data["fund_change"] == "Y"
        && data.get("trade_no").is_some()
        && data.get("out_trade_no").is_some()
        && matches_amount(&data, "refund_fee", order)
    {
        return Ok(RefundOutcome::Succeeded(refund.reference.clone()));
    }
    // Fastpay queries need to lag submission by at least ten seconds. The
    // existing refund reconciler waits a minute before the first lookup.
    Err(format!(
        "Alipay refund awaiting confirmation: {} {}",
        data["code"], data["sub_code"]
    ))
}
