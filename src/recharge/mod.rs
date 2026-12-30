//! Recharge system (`recharge-system.spec.md`): payment-adapter registry,
//! exact amount arithmetic, order storage, notification processing, and the
//! dashboard API handlers.

mod alipay;
pub mod amount;
mod epay;
pub mod handlers;
mod refunds;
mod rsa_keys;
pub(crate) use refunds::reconcile_refunds;
pub use refunds::{Refund, RefundOutcome, RefundUpdate};
pub mod store;
mod stripe;

use axum::http::{HeaderMap, Method, StatusCode};
use serde_json::Value;

pub use store::{NotifyOutcome, RechargeChannel, RechargeOrder};

pub fn order_ttl_secs() -> u64 {
    monoize_core::runtime_settings::current().recharge_order_ttl_secs as u64
}
pub fn tick_interval_secs() -> u64 {
    monoize_core::runtime_settings::current().recharge_tick_interval_secs as u64
}
pub fn max_pending_orders() -> u64 {
    monoize_core::runtime_settings::current().recharge_max_pending_orders as u64
}

/// RC-G2 derived URLs handed to `create_payment`.
#[derive(Debug, Clone)]
pub struct PaymentUrls {
    pub notify_url: String,
    pub return_url: String,
    pub cancel_url: String,
}

impl PaymentUrls {
    pub fn derive(origin: &str, payment_channel_id: &str, order_id: &str) -> Self {
        Self {
            notify_url: format!("{origin}/api/pay/notify/{payment_channel_id}"),
            return_url: format!("{origin}/dashboard/wallet?order_id={order_id}"),
            cancel_url: format!("{origin}/dashboard/wallet?order_id={order_id}&canceled=1"),
        }
    }
}

/// RC-P2 item 1: version 1 defines exactly one initiation kind, `redirect`.
#[derive(Debug, Clone)]
pub struct PaymentInitiation {
    pub url: String,
    /// Persisted to `recharge_orders.provider_order_id` before the RC-O5
    /// response returns when the provider assigns an id at create time
    /// (RC-T1); `None` for EPay (RC-E1).
    pub provider_order_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyResult {
    Success,
    Failure,
    Expired,
    Waiting,
    /// A payment and an external refund cannot be settled as a full top-up.
    Review {
        refund_fee: Option<String>,
        reference: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct VerifiedNotification {
    pub order_id: String,
    pub provider_order_id: Option<String>,
    pub result: NotifyResult,
    pub paid_amount: Option<String>,
    pub paid_currency: Option<String>,
}

/// RC-P2 item 2 verification outcome. `Ignored` covers Stripe event types
/// outside RC-T3, which are acknowledged without touching order state.
pub enum Verification {
    Verified(VerifiedNotification),
    Refund(RefundUpdate),
    Ignored,
}

#[derive(Debug)]
pub struct SignatureError;

/// RC-P2 item 3 ack outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckOutcome {
    Credited,
    Duplicate,
    FailedRecorded,
    UnknownOrder,
    SignatureError,
}

pub struct AckResponse {
    pub status: StatusCode,
    pub content_type: &'static str,
    pub body: String,
}

/// Only an unavailable gateway or a reply that cannot be authenticated warrants
/// pausing other orders on the same channel.
#[derive(Debug)]
pub enum QueryError {
    Request(String),
    Rejected(String),
}

impl QueryError {
    fn message(self) -> String {
        match self {
            Self::Request(reason) | Self::Rejected(reason) => reason,
        }
    }
}

/// Compile-time payment-adapter registry (RC-P1..RC-P6).
#[async_trait::async_trait]
pub trait PaymentAdapter: Send + Sync {
    fn type_id(&self) -> &'static str;

    /// RC-P4: validate `currency` and return the fractional scale.
    fn currency_scale(&self, currency: &str) -> Result<u32, String>;

    /// RC-P5 secret field names inside `config_json`.
    fn secret_fields(&self) -> &'static [&'static str];

    /// Validates credentials before activation. Stripe drafts may lack a signing secret.
    fn validate_config(&self, config: &Value, require_secrets: bool) -> Result<(), String>;

    /// RC-P3 capabilities.
    fn supports_query(&self) -> bool {
        false
    }

    /// Look up an unsettled order. None means the provider has no trade yet.
    async fn query_payment(
        &self,
        _order: &RechargeOrder,
        _config: &Value,
    ) -> Result<Option<VerifiedNotification>, QueryError> {
        Err(QueryError::Rejected("payment query not supported".into()))
    }

    fn supports_refund(&self) -> bool {
        false
    }

    async fn create_payment(
        &self,
        order: &RechargeOrder,
        config: &Value,
        urls: &PaymentUrls,
    ) -> Result<PaymentInitiation, String>;

    fn verify_notification(
        &self,
        method: &Method,
        headers: &HeaderMap,
        raw_body: &[u8],
        query: &str,
        config: &Value,
    ) -> Result<Verification, SignatureError>;

    fn ack(&self, outcome: AckOutcome) -> AckResponse;

    /// Finds the payment to refund before reserving wallet funds.
    async fn payment_id(&self, order: &RechargeOrder, config: &Value) -> Result<String, String>;

    /// Submit or reconcile a full refund with the same merchant reference across retries.
    async fn refund(
        &self,
        _order: &RechargeOrder,
        _refund: &Refund,
        _config: &Value,
    ) -> Result<RefundOutcome, String> {
        Err("refund not supported".to_string())
    }
}

static EPAY: epay::EpayAdapter = epay::EpayAdapter::V1;
static EPAY_V2: epay::EpayAdapter = epay::EpayAdapter::V2;
static STRIPE: stripe::StripeAdapter = stripe::StripeAdapter;
static ALIPAY: alipay::Alipay = alipay::Alipay;

/// Resolves the protocol selected when the channel was created.
pub fn adapter_for(type_id: &str) -> Option<&'static dyn PaymentAdapter> {
    match type_id {
        "epay" => Some(&EPAY),
        "epay_v2" => Some(&EPAY_V2),
        "stripe" => Some(&STRIPE),
        "alipay" => Some(&ALIPAY),
        _ => None,
    }
}

fn config_str<'a>(config: &'a Value, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Constant-time byte-string equality (RC-C1). The XOR fold inspects every
/// byte of equal-length inputs so timing does not leak the mismatch position.
pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

/// Minimal `application/x-www-form-urlencoded` / query-string decoder used by
/// the EPay adapter (GET query and POST form bodies).
pub(crate) fn parse_form_urlencoded(raw: &str) -> Vec<(String, String)> {
    fn decode(component: &str) -> String {
        let plus_decoded = component.replace('+', " ");
        percent_encoding::percent_decode_str(&plus_decoded)
            .decode_utf8_lossy()
            .into_owned()
    }
    raw.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => (decode(key), decode(value)),
            None => (decode(pair), String::new()),
        })
        .collect()
}
