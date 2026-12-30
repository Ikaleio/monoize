use super::*;

pub(super) async fn paid_trade(order: &RechargeOrder, config: &Value) -> Result<String, String> {
    let data = query(order, config)
        .await
        .map_err(QueryError::message)?
        .ok_or("missing Alipay trade")?;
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
    let data = post(config, "alipay.trade.fastpay.refund.query", request)
        .await
        .map_err(QueryError::message)?;
    check_refund(&data, order, refund, config)?;
    if data["code"] != "10000" {
        return Err(format!("Alipay refund query failed: {}", data["sub_code"]));
    }
    if data.get("refund_status").is_none() {
        // Alipay also omits the status when no request arrived. Reuse exactly the
        // same request, never release the reservation on the strength of absence.
        if order.error_code.as_deref() == Some("alipay_refund_review")
            || Timestamp::now().as_second() - refund.started >= 23 * 3600
        {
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

// Alipay can report an earlier success as a conflicting repeat or a closed
// trade. Do not release the hold on those, system errors, or unknown codes.
fn refused(data: &Value) -> bool {
    if data.get("fund_change").is_some() || data.get("refund_fee").is_some() {
        return false;
    }
    match data["code"].as_str() {
        Some("20001" | "40001" | "40002" | "40006") => true,
        Some("40004") => matches!(
            data["sub_code"].as_str(),
            Some(
                "ACQ.ALLOC_AMOUNT_VALIDATE_ERROR"
                    | "ACQ.BUYER_ENABLE_STATUS_FORBID"
                    | "ACQ.BUYER_ERROR"
                    | "ACQ.BUYER_NOT_EXIST"
                    | "ACQ.CURRENCY_NOT_SUPPORT"
                    | "ACQ.CUSTOMER_VALIDATE_ERROR"
                    | "ACQ.ENTERPRISE_PAY_BIZ_ERROR"
                    | "ACQ.INVALID_PARAMETER"
                    | "ACQ.NOT_ALLOW_PARTIAL_REFUND"
                    | "ACQ.ONLINE_TRADE_VOUCHER_NOT_ALLOW_REFUND"
                    | "ACQ.OVERDRAFT_AGREEMENT_NOT_MATCH"
                    | "ACQ.OVERDRAFT_ASSIGN_ACCOUNT_INVALID"
                    | "ACQ.REASON_TRADE_BEEN_FREEZEN"
                    | "ACQ.REFUNDALLOC_UNAUTH_LIMIT"
                    | "ACQ.REFUND_ACCOUNT_NOT_EXIST"
                    | "ACQ.REFUND_ROYALTY_PAYEE_ACCOUNT_NOT_EXIST"
                    | "ACQ.SELLER_BALANCE_NOT_ENOUGH"
                    | "ACQ.TRADE_HAS_FINISHED"
                    | "ACQ.TRADE_NOT_EXIST"
                    | "ACQ.TRADE_SETTLE_ERROR"
                    | "ACQ.USER_NOT_MATCH_ERR"
            )
        ),
        _ => false,
    }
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
    let data = post(config, "alipay.trade.refund", &request)
        .await
        .map_err(QueryError::message)?;
    check_refund(&data, order, refund, config)?;
    // A console refund can leave too little refundable money or close the trade
    // without a notification. Stop resubmitting and keep checking the reference.
    if matches!(
        data["sub_code"].as_str(),
        Some(
            "ACQ.REASON_TRADE_REFUND_FEE_ERR"
                | "ACQ.REASON_TRADE_STATUS_INVALID"
                | "ACQ.REFUND_AMT_NOT_EQUAL_TOTAL"
                | "ACQ.REFUND_CHARGE_ERROR"
                | "ACQ.REFUND_FEE_ERROR"
                | "ACQ.TRADE_NOT_ALLOW_REFUND"
                | "ACQ.TRADE_STATUS_ERROR"
        )
    ) {
        tracing::warn!(order_id = order.id, code = %data["sub_code"], "check Alipay refund history before adjusting wallet");
        return Ok(RefundOutcome::Review);
    }
    // A refusal on a retry says nothing about the first call.
    if !retry && refused(&data) {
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
