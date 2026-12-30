use super::*;
use crate::model_price_store::PriceSnapshot;

pub(super) mod scheduler;

const ACTIVE_PROBE_CONNECTIVITY_KIND: &str = "active_probe_connectivity";
const ACTIVE_PROBE_SYSTEM_USER: &str = "_monoize_active_probe";

pub(super) async fn ensure_active_probe_system_user(user_store: &UserStore) -> AppResult<String> {
    let existing = user_store
        .get_user_by_username(ACTIVE_PROBE_SYSTEM_USER)
        .await
        .map_err(active_probe_user_init_error)?;
    if let Some(user) = existing {
        if !user.balance_unlimited {
            user_store
                .update_user(
                    &user.id,
                    crate::users::UpdateUserInput {
                        balance_unlimited: Some(true),
                        ..Default::default()
                    },
                )
                .await
                .map_err(active_probe_user_init_error)?;
        }
        return Ok(user.id);
    }
    let user = user_store
        .create_user(
            ACTIVE_PROBE_SYSTEM_USER,
            &uuid::Uuid::new_v4().to_string(),
            UserRole::User,
            true,
            &[],
        )
        .await
        .map_err(active_probe_user_init_error)?;
    user_store
        .update_user(
            &user.id,
            crate::users::UpdateUserInput {
                balance_unlimited: Some(true),
                ..Default::default()
            },
        )
        .await
        .map_err(active_probe_user_init_error)?;
    Ok(user.id)
}

fn active_probe_user_init_error(error: String) -> AppError {
    AppError::new(
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        "active_probe_user_init_failed",
        error,
    )
}

/// Identity of one probe attempt, shared by its armed fallback log and its success log.
#[derive(Clone, Copy)]
struct ActiveProbeLogContext<'a> {
    request_id: &'a str,
    user_id: &'a str,
    provider_id: &'a str,
    provider_name: &'a str,
    provider_type: monoize_core::monoize_routing::MonoizeProviderType,
    channel_id: &'a str,
    channel_name: &'a str,
    logical_model: &'a str,
    upstream_model: &'a str,
    is_stream: bool,
    created_at: jiff::Timestamp,
}

fn base_probe_log(context: ActiveProbeLogContext<'_>, status: &str) -> InsertRequestLog {
    let ActiveProbeLogContext {
        request_id,
        user_id,
        provider_id,
        provider_name,
        provider_type,
        channel_id,
        channel_name,
        logical_model,
        upstream_model,
        is_stream,
        created_at,
    } = context;
    InsertRequestLog {
        request_id: Some(request_id.to_string()),
        user_id: user_id.to_string(),
        api_key_id: None,
        model: logical_model.to_string(),
        provider_id: Some(provider_id.to_string()),
        upstream_model: Some(upstream_model.to_string()),
        upstream_response_model: None,
        channel_id: Some(channel_id.to_string()),
        names: crate::users::RequestLogNameSnapshots {
            username: Some(ACTIVE_PROBE_SYSTEM_USER.to_string()),
            api_key_name: None,
            provider_name: Some(provider_name.to_string()),
            channel_name: Some(channel_name.to_string()),
        },
        is_stream,
        input_tokens: None,
        output_tokens: None,
        cache_read_tokens: None,
        cache_creation_tokens: None,
        tool_prompt_tokens: None,
        reasoning_tokens: None,
        accepted_prediction_tokens: None,
        rejected_prediction_tokens: None,
        provider_multiplier: Some(Multiplier::ONE),
        charge_nano_usd: None,
        status: status.to_string(),
        usage_breakdown_json: None,
        billing_breakdown_json: None,
        error_code: None,
        error_message: None,
        error_http_status: None,
        duration_ms: None,
        ttfb_ms: None,
        ttft_ms: None,
        request_ip: None,
        reasoning_effort: None,
        tried_providers_json: None,
        request_kind: Some(ACTIVE_PROBE_CONNECTIVITY_KIND.to_string()),
        effective_provider_type: Some(provider_type.as_str().to_string()),
        affinity_hit: None,
        affinity_key_hash: None,
        affinity_target: None,
        session_affinity_value: None,
        session_ids: Vec::new(),
        upstream_dispatch: None,
        arrived_at_once: false,
        created_at,
    }
}

fn build_active_probe_interrupted_log(context: ActiveProbeLogContext<'_>) -> InsertRequestLog {
    let mut log = base_probe_log(context, crate::users::REQUEST_LOG_STATUS_ERROR);
    log.error_code = Some("active_probe_interrupted".to_string());
    log.error_message =
        Some("active probe ended before terminal request-log persistence".to_string());
    log.error_http_status = Some(axum::http::StatusCode::INTERNAL_SERVER_ERROR.as_u16());
    log
}

async fn persist_active_probe_request_log(
    user_store: &UserStore,
    context: ActiveProbeLogContext<'_>,
    pricing: (
        String,
        Option<Arc<crate::model_price_store::ModelPriceRecord>>,
    ),
    usage: Option<monoize_core::urp::Usage>,
    duration_ms: u64,
    reservation: crate::db_cache::RequestLogReservation,
) -> Result<(), String> {
    let ActiveProbeLogContext {
        logical_model,
        upstream_model,
        created_at,
        ..
    } = context;
    let (pricing_model_key, model_price) = pricing;
    let usage = usage.filter(monoize_core::urp::Usage::has_counts);
    let (charge_nano_usd, billing_breakdown_json) = if let Some(price) = model_price.as_deref()
        && let Some(usage) = usage.as_ref()
    {
        // Active probe traffic settles at ratio 1; the probe user has no group memberships.
        let inputs = crate::settlement::SettlementInputs {
            priced_at: created_at,
            search_context_size: None,
            explicit_cache: false,
            pictures: &crate::settlement::PictureRequest::default(),
            usage: crate::settlement::SettledUsage::Reported(usage),
            output: &[],
            models: crate::settlement::Models::only(upstream_model),
            price: Some(price),
            pricing_model_key: &pricing_model_key,
            tool_prices: &Value::Null,
            requested_tools: &[],
            service_tier: None,
            region: None,
            billing_group_id: None,
            group_billing_ratio: Multiplier::ONE,
        };
        match crate::settlement::settle(&inputs, &|_| None) {
            Ok(outcome) => (Some(outcome.final_charge_nano), Some(outcome.breakdown)),
            Err(err) => {
                tracing::warn!(
                    logical_model,
                    upstream_model,
                    error = %err,
                    "active probe charge calculation failed"
                );
                (None, None)
            }
        }
    } else {
        (None, None)
    };

    let mut log = base_probe_log(context, "success");
    log.charge_nano_usd = charge_nano_usd;
    log.billing_breakdown_json = billing_breakdown_json;
    log.duration_ms = Some(duration_ms);

    crate::app::host::request_logging::apply_usage_fields(&mut log, usage.as_ref());
    user_store
        .finalize_reserved_request_log(log, reservation)
        .await
}
