//! Server policy and per-request accounting, outside the forwarding path.
mod auth;
mod billing;
mod preflight;
pub(crate) mod request_logging;

use super::{DbServices, RequestLogLifecycle, TaskTracker};
use crate::custom_transforms::CustomTransformStore;
use crate::model_price_store::{ModelPriceRecord, PriceSnapshot, PricingKeys};
use crate::model_registry_store::ModelRegistryStore;
use crate::users::InsertRequestLog;
use axum::http::{HeaderMap, StatusCode};
use billing::{
    Answerer, ChargeComputation, PriceOptions, SettlementRequest, StreamUsage,
    maybe_charge_settled, missing_usage_error,
};
use dashmap::DashMap;
use monoize_core::auth::AuthResult;
use monoize_core::error::{AppError, AppResult};
use monoize_core::exact_decimal::Multiplier;
use monoize_core::gateway::host::{
    Answer, Host, Outcome, RequestLogContext, RequestLogStreamError, RequestLogSuccess,
    RequestRecord, Session, SettlementStatus,
};
use monoize_core::handlers::MonoizeAttempt;
use monoize_core::monoize_routing::ModelTokenLimits;
use monoize_core::upstream::reader::Meter;
use monoize_core::urp::{self, Usage};
use request_logging::{
    PendingRequestLogGuard, admit_request_log, billing_settlement_error, spawn_request_log,
    spawn_request_log_error, spawn_request_log_reported_error, spawn_request_log_settlement_error,
    update_pending_channel_info, update_pending_usage,
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};
use tokio::sync::OnceCell;

pub(crate) struct PricingPolicy {
    pub(crate) keys: PricingKeys,
    tool_prices: Value,
}

impl From<&crate::settings::SystemSettings> for PricingPolicy {
    fn from(settings: &crate::settings::SystemSettings) -> Self {
        Self {
            keys: PricingKeys::from(settings),
            tool_prices: settings.tool_prices.clone(),
        }
    }
}

pub(super) type SharedPricing = Arc<std::sync::RwLock<Arc<PricingPolicy>>>;

pub(super) struct ServerHost {
    pub(super) db: Arc<DbServices>,
    pub(super) replica: bool,
    pub(super) metering: Option<Arc<crate::replica::metering::ReplicaMetering>>,
    pub(super) model_registry_store: ModelRegistryStore,
    pub(super) custom_transform_store: CustomTransformStore,
    pub(super) log_broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
    pub(super) pending_request_logs: Arc<DashMap<String, InsertRequestLog>>,
    pub(super) request_log_admissions: Arc<DashMap<String, Arc<RequestLogLifecycle>>>,
    pub(super) request_log_tasks: TaskTracker,
    pub(super) pricing: SharedPricing,
}

#[async_trait::async_trait]
impl Host for ServerHost {
    async fn authenticate(
        &self,
        headers: &HeaderMap,
        gemini_key: Option<&str>,
    ) -> AppResult<AuthResult> {
        auth::authenticate(headers, self, gemini_key).await
    }

    fn session(self: Arc<Self>) -> Arc<dyn Session> {
        let policy = self.pricing.read().unwrap().clone();
        Arc::new(ServerSession {
            host: self,
            policy,
            ratios: OnceCell::new(),
            prices: OnceCell::new(),
        })
    }

    async fn token_limits(
        &self,
        ids: &[&str],
        include_context_band: bool,
    ) -> Result<HashMap<String, ModelTokenLimits>, String> {
        self.model_registry_store
            .model_token_limits(ids, include_context_band)
            .await
    }

    fn scripts(&self) -> Option<Arc<dyn monoize_core::transforms::Scripts>> {
        Some(self.custom_transform_store.snapshot())
    }
}

struct ServerSession {
    host: Arc<ServerHost>,
    policy: Arc<PricingPolicy>,
    ratios: OnceCell<Arc<HashMap<String, String>>>,
    prices: OnceCell<PriceSnapshot>,
}

impl ServerSession {
    fn price(&self, attempt: &MonoizeAttempt) -> Option<&ModelPriceRecord> {
        self.prices.get()?.row(&attempt.pricing_model_key)
    }

    fn needs_usage(&self, attempt: &MonoizeAttempt) -> bool {
        let sheet = self.price(attempt).and_then(|price| price.sheet());
        sheet.is_some_and(crate::price_sheet::needs_usage) && !attempt.allow_free_when_missing_usage
    }
}

#[async_trait::async_trait]
impl Session for ServerSession {
    async fn group_ratios(&self) -> Result<&HashMap<String, String>, String> {
        self.ratios
            .get_or_try_init(|| self.host.db.user_store.group_billing_ratios())
            .await
            .map(Arc::as_ref)
    }

    async fn price_attempts(
        &self,
        model: &str,
        attempts: Vec<MonoizeAttempt>,
    ) -> AppResult<Vec<MonoizeAttempt>> {
        // MP-R8: one set-based query for all distinct pricing keys.
        let pricing_snapshot = self
            .prices
            .get_or_try_init(|| async {
                self.policy
                    .keys
                    .load(
                        &self.host.db.model_price_store,
                        attempts.iter().map(|a| (a.upstream_model.as_str(), model)),
                    )
                    .await
                    .map_err(|e| {
                        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
                    })
            })
            .await?;
        // MP-G2: billing ratios come from the cached group registry (DPT-RC8).
        let group_billing_ratios = if attempts.iter().any(|attempt| attempt.group_id.is_some()) {
            Some(self.group_ratios().await.map_err(|e| {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            })?)
        } else {
            None
        };

        let mut blocked_models: std::collections::BTreeSet<String> =
            std::collections::BTreeSet::new();
        let mut allowed_attempts = Vec::with_capacity(attempts.len());
        for mut attempt in attempts {
            let (pricing_model_key, model_price) =
                pricing_snapshot.resolve(&attempt.upstream_model, model);
            // MP-F2: an unpriced attempt is billable only under the effective
            // `allow_free_when_unpriced` flag.
            if model_price.is_none() && !attempt.allow_free_when_unpriced {
                blocked_models.insert(pricing_model_key);
                continue;
            }
            if let Some(group_id) = attempt.group_id.as_deref()
                && let Some(ratio) = group_billing_ratios.and_then(|ratios| ratios.get(group_id))
            {
                attempt.group_ratio = Multiplier::parse(ratio).map_err(|err| {
                    AppError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        format!("group {group_id} has invalid billing_ratio: {err}"),
                    )
                })?;
            }
            attempt.pricing_model_key = pricing_model_key;
            allowed_attempts.push(attempt);
        }

        if allowed_attempts.is_empty() && !blocked_models.is_empty() {
            let blocked_list = blocked_models.into_iter().collect::<Vec<_>>().join(", ");
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "model_pricing_required",
                format!("pricing metadata required for model(s): {blocked_list}"),
            ));
        }
        Ok(allowed_attempts)
    }

    async fn open(
        self: Arc<Self>,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        attempts: &mut Vec<MonoizeAttempt>,
        request: Option<&urp::Request>,
        warmup: bool,
    ) -> AppResult<Box<dyn RequestRecord>> {
        let requested_tools = request
            .map(crate::settlement::requested_tools)
            .unwrap_or_default();
        if let Some(prices) = self.prices.get() {
            preflight::keep_payable_attempts(&self.host, auth, attempts, prices, &requested_tools)
                .await?;
        }
        let pending = admit_request_log(&self.host, auth, context, warmup)?;
        Ok(Box::new(ServerRecord {
            session: self,
            pending,
            fence: None,
            options: PriceOptions::new(requested_tools),
            stream_usage: None,
            charge: None,
        }))
    }
}

struct ServerRecord {
    session: Arc<ServerSession>,
    // Fields drop in declaration order: fallback logging still runs under the fence.
    pending: PendingRequestLogGuard,
    fence: Option<crate::users::store::charges::queue::Settlement>,
    options: PriceOptions,
    stream_usage: Option<StreamUsage>,
    charge: Option<AppResult<ChargeComputation>>,
}

#[async_trait::async_trait]
impl RequestRecord for ServerRecord {
    fn prepared(&mut self, attempt: &MonoizeAttempt, request: &urp::Request) {
        self.options
            .capture_price_options(request, attempt, self.session.price(attempt).is_some());
    }

    fn check_usage(&self, attempt: &MonoizeAttempt, usage: Option<&Usage>) -> AppResult<()> {
        if !usage.is_some_and(Usage::has_counts) && self.session.needs_usage(attempt) {
            return Err(missing_usage_error());
        }
        Ok(())
    }

    fn channel(
        &self,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        attempt: &MonoizeAttempt,
        usage: Option<&Usage>,
    ) {
        update_pending_channel_info(&self.session.host, auth, attempt, context, usage);
    }

    fn live(&self, meter: &Meter, ttfb_ms: Option<u64>) {
        update_pending_usage(
            &self.session.host,
            Some(&self.pending.request_id),
            meter,
            ttfb_ms,
        );
    }

    fn before_eof(&mut self, auth: &AuthResult) {
        self.fence = self
            .session
            .host
            .db
            .user_store
            .begin_stream_settlement(auth.user_id.as_deref(), Some(&self.pending.request_id));
    }

    fn cancel(self: Box<Self>) {
        self.pending.cancel();
    }

    async fn settle(
        &mut self,
        auth: &AuthResult,
        attempt: &MonoizeAttempt,
        answer: Answer<'_>,
    ) -> SettlementStatus {
        use crate::settlement::SettledUsage;
        let request = match answer {
            Answer::Json(usage) => SettlementRequest {
                usage: SettledUsage::reported(usage),
                output: &[],
                answerer: Answerer::default(),
            },
            Answer::Whole(meter) => SettlementRequest {
                usage: SettledUsage::reported(meter.usage.as_ref()),
                output: &meter.billed,
                answerer: Answerer::from(meter),
            },
            Answer::Stream(meter, sent_bytes) => {
                let usage = StreamUsage::of(self.session.needs_usage(attempt), meter, sent_bytes);
                self.stream_usage = Some(usage);
                SettlementRequest {
                    usage: self.stream_usage.as_ref().unwrap().settled(),
                    output: &meter.billed,
                    answerer: Answerer::from(meter),
                }
            }
        };
        let charge = maybe_charge_settled(self, auth, attempt, request).await;
        let status = if charge.is_ok() {
            SettlementStatus::Settled
        } else {
            SettlementStatus::Failed
        };
        self.charge = Some(charge);
        status
    }

    fn finish(
        mut self: Box<Self>,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        outcome: Outcome<'_>,
    ) {
        let state = &self.session.host;
        match outcome {
            Outcome::Error(attempt, error, tried) => {
                spawn_request_log_error(state, auth, attempt, context, error, tried);
            }
            Outcome::StreamError(attempt, report) => {
                spawn_request_log_reported_error(state, auth, attempt, context, report);
            }
            Outcome::Success(attempt, success) => {
                let usage = match &self.stream_usage {
                    Some(stream) => stream.settled().usage(),
                    None => success.usage,
                };
                match self.charge.take().expect("delivered answer was settled") {
                    Ok(charge) => spawn_request_log(
                        state,
                        auth,
                        attempt,
                        context,
                        RequestLogSuccess { usage, ..success },
                        charge,
                    ),
                    Err(error) if success.meter.is_some() => {
                        tracing::error!(code = %error.code, "failed to settle a stream: {}", error.message);
                        let report = RequestLogStreamError {
                            ttfb_ms: success.ttfb_ms,
                            ttft_ms: success.ttft_ms,
                            error: &billing_settlement_error(&error),
                            tried_providers: success.tried_providers,
                            usage,
                        };
                        spawn_request_log_reported_error(state, auth, attempt, context, report);
                    }
                    Err(error) => spawn_request_log_settlement_error(
                        state,
                        auth,
                        attempt,
                        context,
                        &error,
                        usage,
                        success.tried_providers,
                    ),
                }
            }
        }
    }
}
