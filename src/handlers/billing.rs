use super::*;
#[cfg(test)]
use crate::model_price_store::ModelPriceRecord;
use crate::model_price_store::{PriceSnapshot, PricingKeys};
use crate::settlement::{self, SettledUsage, SettlementInputs};

impl MonoizeAttempt {
    // Use the transformed request. A Channel may add cache markers or
    // change the search configuration after routing.
    pub(super) fn capture_price_options(&mut self, req: &urp::UrpRequest) {
        self.priced_at = jiff::Timestamp::now();
        if !self
            .model_price
            .as_ref()
            .is_some_and(|p| p.billing_mode == "catalog")
        {
            return;
        }
        let tools = req.tools.as_deref().unwrap_or_default();
        self.explicit_cache = self.supports_explicit_cache_breakpoints()
            && (req
                .input
                .iter()
                .any(|node| node.cache_breakpoint().is_some())
                || tools.iter().any(|tool| tool.cache_breakpoint.is_some()));
        self.search_context_size = req
            .extra_body
            .get("web_search_options")
            .and_then(|options| options.get("search_context_size"))
            .or_else(|| {
                tools
                    .iter()
                    .filter(|t| {
                        t.function.is_none()
                            && t.custom.is_none()
                            && t.tool_type.starts_with("web_search")
                    })
                    .find_map(|t| {
                        t.config
                            .as_ref()
                            .and_then(|c| c.get("search_context_size"))
                            .or_else(|| t.extra_body.get("search_context_size"))
                    })
            })
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
}

/// Positive charges have committed on the primary or reached the replica's
/// durable delta spool. Only then may a caller publish the terminal breakdown.
#[derive(Debug, Clone, Default)]
pub(super) struct ChargeComputation {
    pub(super) charge_nano_usd: Option<i128>,
    pub(super) billing_breakdown: Option<Value>,
}

pub(super) struct SettlementRequest<'a> {
    pub(super) usage: SettledUsage<'a>,
    pub(super) output: Option<&'a [urp::Node]>,
    pub(super) response_service_tier: Option<&'a str>,
    pub(super) inference_geo: Option<&'a str>,
}

impl<'a> SettlementRequest<'a> {
    fn billing_fields(
        &self,
        provider_type: ProviderType,
        requested_service_tier: Option<&'a str>,
        requested_inference_geo: Option<&'a str>,
    ) -> (Option<&'a str>, Option<&'a str>) {
        let reported = self
            .response_service_tier
            .or_else(|| self.usage.usage().and_then(usage::usage_service_tier));
        let requested = requested_service_tier.and_then(usage::non_empty_trimmed);
        let premium = |tier: &str| {
            ["fast", "priority", "ultrafast"]
                .iter()
                .any(|name| tier.eq_ignore_ascii_case(name))
        };
        let openai = matches!(
            provider_type,
            ProviderType::Responses | ProviderType::ChatCompletion | ProviderType::OpenaiDecisions
        );
        let service_tier =
            if requested.is_some_and(premium) || (openai && reported.is_some_and(premium)) {
                requested
            } else {
                reported.or_else(|| requested.filter(|tier| tier.eq_ignore_ascii_case("flex")))
            };
        let inference_geo = self.inference_geo.or(requested_inference_geo);
        (service_tier, inference_geo)
    }
}

pub(super) fn parse_u64_value(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|v| u64::try_from(v).ok()))
        .or_else(|| value.as_str().and_then(|s| s.parse::<u64>().ok()))
}

pub(super) fn map_get_u64(map: &Map<String, Value>, key: &str) -> Option<u64> {
    map.get(key).and_then(parse_u64_value)
}

pub(super) fn build_usage_breakdown(usage: &urp::Usage) -> Value {
    let usage = usage.accounting();
    let input_details = usage.input_details.as_ref();
    let output_details = usage.output_details.as_ref();

    let input_cached = input_details
        .map(|d| d.cache_read_tokens)
        .filter(|&v| v > 0)
        .or_else(|| {
            usage
                .extra_body
                .get("cache_read_input_tokens")
                .and_then(parse_u64_value)
        })
        .or_else(|| {
            usage
                .extra_body
                .get("input_tokens_details")
                .and_then(|v| v.as_object())
                .and_then(|d| map_get_u64(d, "cached_tokens"))
        })
        .or_else(|| {
            usage
                .extra_body
                .get("prompt_tokens_details")
                .and_then(|v| v.as_object())
                .and_then(|d| map_get_u64(d, "cached_tokens"))
        });
    let input_cache_creation = input_details
        .map(|d| d.cache_creation_tokens)
        .filter(|&v| v > 0)
        .or_else(|| {
            usage
                .extra_body
                .get("cache_creation_input_tokens")
                .and_then(parse_u64_value)
        });
    let input_cache_creation_5m = input_details
        .map(|d| d.cache_creation_5m_tokens)
        .filter(|&v| v > 0);
    let input_cache_creation_1h = input_details
        .map(|d| d.cache_creation_1h_tokens)
        .filter(|&v| v > 0);
    let input_text = input_details
        .and_then(|d| d.modality_breakdown.as_ref())
        .and_then(|m| m.text_tokens);
    let input_cached_text = input_details
        .and_then(|d| d.cache_read_modality_breakdown.as_ref())
        .and_then(|m| m.text_tokens);
    let input_audio = input_details
        .and_then(|d| d.modality_breakdown.as_ref())
        .and_then(|m| m.audio_tokens);
    let input_cached_audio = input_details
        .and_then(|d| d.cache_read_modality_breakdown.as_ref())
        .and_then(|m| m.audio_tokens);
    let input_image = input_details
        .and_then(|d| d.modality_breakdown.as_ref())
        .and_then(|m| m.image_tokens);
    let input_cached_image = input_details
        .and_then(|d| d.cache_read_modality_breakdown.as_ref())
        .and_then(|m| m.image_tokens);
    let output_reasoning = output_details
        .map(|d| d.reasoning_tokens)
        .filter(|&v| v > 0)
        .or_else(|| {
            usage
                .extra_body
                .get("output_tokens_details")
                .and_then(|v| v.as_object())
                .and_then(|d| map_get_u64(d, "reasoning_tokens"))
        })
        .or_else(|| {
            usage
                .extra_body
                .get("completion_tokens_details")
                .and_then(|v| v.as_object())
                .and_then(|d| map_get_u64(d, "reasoning_tokens"))
        });
    let output_total = usage.billable_output_tokens();
    let output_text = output_details
        .and_then(|d| d.modality_breakdown.as_ref())
        .and_then(|m| m.text_tokens);
    let output_audio = output_details
        .and_then(|d| d.modality_breakdown.as_ref())
        .and_then(|m| m.audio_tokens);
    let output_image = output_details
        .and_then(|d| d.modality_breakdown.as_ref())
        .and_then(|m| m.image_tokens);

    json!({
        "version": 1,
        "input": {
            "total_tokens": usage.input_tokens,
            "uncached_tokens": usage.input_tokens
                .saturating_sub(input_cached.unwrap_or(0))
                .saturating_sub(input_cache_creation.unwrap_or(0)),
            "text_tokens": input_text,
            "cached_text_tokens": input_cached_text,
            "cached_tokens": input_cached,
            "cache_creation_tokens": input_cache_creation,
            "cache_creation_5m_tokens": input_cache_creation_5m,
            "cache_creation_1h_tokens": input_cache_creation_1h,
            "cache_creation_30m_tokens": input_details.and_then(|d| d.cache_write_tokens_details.as_ref()).map(|s| s.ttl_30m_tokens),
            "cache_creation_12h_tokens": input_details.and_then(|d| d.cache_write_tokens_details.as_ref()).map(|s| s.ttl_12h_tokens),
            "audio_tokens": input_audio,
            "cached_audio_tokens": input_cached_audio,
            "image_tokens": input_image,
            "cached_image_tokens": input_cached_image
        },
        "output": {
            "total_tokens": output_total,
            "non_reasoning_tokens": output_total.saturating_sub(output_reasoning.unwrap_or(0)),
            "text_tokens": output_text,
            "reasoning_tokens": output_reasoning,
            "audio_tokens": output_audio,
            "image_tokens": output_image
        },
        "raw_usage_extra": usage.extra_body
    })
}

pub(super) async fn build_model_price_snapshot(
    state: &AppState,
    attempts: &[MonoizeAttempt],
    logical_model: &str,
) -> AppResult<PriceSnapshot> {
    let Some(db) = state.db.as_ref() else {
        return Ok(PriceSnapshot::default());
    };
    let keys = PricingKeys::from(state.request_config().runtime.as_ref());
    keys.load(
        &db.model_price_store,
        attempts
            .iter()
            .map(|attempt| (attempt.upstream_model.as_str(), logical_model)),
    )
    .await
    .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))
}

/// MP-F3/MP-F5: `true` when a billable success without normalized usage must
/// reject (non-stream and buffered synthetic stream reject with 403
/// `usage_required`; pass-through streams settle from the byte estimate
/// instead). An unpriced attempt settles free under MP-F5 and never rejects
/// for missing usage.
pub(super) fn missing_usage_rejects(
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
) -> bool {
    auth.user_id.is_some()
        && attempt.model_price.is_some()
        && !attempt.allow_free_when_missing_usage
}

pub(super) fn missing_usage_error() -> AppError {
    AppError::new(
        StatusCode::FORBIDDEN,
        "usage_required",
        "upstream response did not include billable usage",
    )
}

/// Settle one attempt (MP-C11, MP-B1) and charge the ledger when positive.
pub(super) async fn maybe_charge_settled(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    logical_model: &str,
    request: SettlementRequest<'_>,
    request_id: Option<&str>,
) -> AppResult<ChargeComputation> {
    let (Some(db), Some(user_id)) = (state.db.as_ref(), auth.user_id.as_deref()) else {
        return Ok(ChargeComputation::default());
    };
    // The pre-EOF fence covers pricing. Fixed charges replace it with a
    // pending debit; plan allocations retain it through the locked transaction.
    let (service_tier, inference_geo) = request.billing_fields(
        attempt.provider_type,
        attempt.requested_service_tier.as_deref(),
        attempt.requested_inference_geo.as_deref(),
    );
    let SettlementRequest { usage, output, .. } = request;
    let inputs = SettlementInputs {
        priced_at: attempt.priced_at,
        search_context_size: attempt.search_context_size.as_deref(),
        explicit_cache: attempt.explicit_cache,
        usage,
        output,
        price: attempt.model_price.as_deref(),
        pricing_model_key: &attempt.pricing_model_key,
        tool_prices: &attempt.runtime().tool_prices,
        requested_tool_classes: &attempt.server_tool_usage_classes,
        service_tier,
        inference_geo,
        billing_group_id: attempt.billing_group_id.as_deref(),
        group_billing_ratio: attempt.group_billing_ratio,
    };
    let outcome = settle_with_image_authors(&db.model_price_store, attempt, &inputs).await?;
    let charge_nano = outcome.final_charge_nano;
    let billing_breakdown = outcome.breakdown;
    if charge_nano <= 0 {
        drop(db.user_store.claim_stream_settlement(user_id, request_id));
        return Ok(ChargeComputation {
            charge_nano_usd: None,
            billing_breakdown: Some(billing_breakdown),
        });
    }
    // x-request-id is caller controlled and reusable after completion. The
    // log UUID identifies this one server admission across retries.
    let settlement_id = request_id
        .and_then(|id| state.request_log_admissions.get(id.trim()))
        .map(|entry| entry.settlement_id().to_owned())
        .ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "billing_settlement_failed",
                "request has no billing admission",
            )
        })?;
    let mut meta =
        settlement_charge_metadata(auth, attempt, logical_model, usage, charge_nano, request_id);
    meta["settlement_id"] = Value::String(settlement_id);
    // The ledger is also the redo source if the process dies between debit
    // commit and the terminal group commit. Do not retain request bodies.
    meta["channel_id"] = Value::String(attempt.channel_id.clone());
    if let Some(pending) = request_id.and_then(|id| state.pending_request_logs.get(id.trim())) {
        meta["is_stream"] = Value::Bool(pending.is_stream);
        meta["request_created_at"] = Value::String(crate::timestamps::rfc3339(pending.created_at));
    }
    charge_settled_balance(
        state,
        &db.user_store,
        auth,
        user_id,
        charge_nano,
        meta,
        billing_breakdown,
    )
    .await
}

async fn settle_with_image_authors(
    model_price_store: &crate::model_price_store::ModelPriceStore,
    attempt: &MonoizeAttempt,
    inputs: &SettlementInputs<'_>,
) -> AppResult<settlement::SettlementOutcome> {
    let authors: Vec<_> = inputs
        .output
        .into_iter()
        .flatten()
        .filter_map(|node| match node {
            urp::Node::Image {
                role: urp::OrdinaryRole::Assistant,
                metadata,
                ..
            } => metadata.image_generation.svg_usage.as_ref(),
            _ => None,
        })
        .collect();
    let prices = if authors.is_empty() {
        PriceSnapshot::default()
    } else {
        let keys = PricingKeys::from(attempt.runtime().as_ref());
        keys.load(
            model_price_store,
            authors.iter().map(|a| (a.model.as_str(), a.model.as_str())),
        )
        .await
        .map_err(|err| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "billing_settlement_failed",
                err,
            )
        })?
    };
    let mut priced_authors = Vec::with_capacity(authors.len());
    for author in authors {
        let row = prices.price(&author.model, &author.model);
        if row.is_none() && !attempt.allow_free_when_unpriced {
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "model_price_required",
                format!("Missing price for SVG author {}", author.model),
            ));
        }
        priced_authors.push((author, row));
    }
    settlement::settle_with_svg_authors(inputs, &priced_authors).map_err(|err| {
        tracing::error!(
            "billing error: settlement failed for model={}: {}",
            attempt.upstream_model,
            err
        );
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "billing_settlement_failed",
            err,
        )
    })
}

fn settlement_charge_metadata(
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    logical_model: &str,
    usage: SettledUsage<'_>,
    charge_nano: i128,
    request_id: Option<&str>,
) -> Value {
    let reported_usage = usage.usage();
    json!({
        "logical_model": logical_model,
        "upstream_model": attempt.upstream_model,
        "provider_id": attempt.provider_id,
        "group_billing_ratio": attempt.group_billing_ratio,
        "billing_group_id": attempt.billing_group_id,
        "prompt_tokens": reported_usage.map(|u| u.input_tokens),
        "completion_tokens": reported_usage.map(|u| u.output_tokens),
        "cached_tokens": reported_usage.and_then(|u| u.cached_tokens()),
        "cache_creation_tokens": reported_usage
            .and_then(|u| u.input_details.as_ref())
            .map(|d| d.cache_creation_tokens),
        "reasoning_tokens": reported_usage.and_then(|u| u.reasoning_tokens()),
        "charge_nano_usd": charge_nano.to_string(),
        "api_key_id": auth.api_key_id,
        "request_id": request_id,
    })
}

async fn charge_settled_balance(
    state: &AppState,
    user_store: &crate::users::UserStore,
    auth: &crate::auth::AuthResult,
    user_id: &str,
    charge_nano: i128,
    meta: Value,
    mut billing_breakdown: Value,
) -> AppResult<ChargeComputation> {
    if state.node.is_replica() {
        let _settling = user_store
            .claim_stream_settlement(user_id, meta.get("request_id").and_then(Value::as_str));
        // M3: on replicas the synchronous charge path is replaced by a durable
        // balance-delta enqueue; the primary applies it idempotently later.
        let (kind, api_key_id) = if auth.sub_account_enabled {
            ("api_key_charge", auth.api_key_id.as_deref())
        } else {
            ("request_charge", None)
        };
        crate::replica::metering::ReplicaMetering::enqueue_balance_delta_for_request(
            state,
            kind,
            user_id,
            api_key_id,
            charge_nano,
            &meta,
        )
        .await
        .map_err(|err| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "metering_enqueue_failed",
                err,
            )
        })?;
        return Ok(ChargeComputation {
            charge_nano_usd: Some(charge_nano),
            billing_breakdown: Some(billing_breakdown),
        });
    }

    let sub_account = if auth.sub_account_enabled {
        Some(auth.api_key_id.as_deref().ok_or_else(|| {
            AppError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "api key not found",
            )
        })?)
    } else {
        None
    };
    let missing = if sub_account.is_some() {
        "api key not found"
    } else {
        "user not found"
    };
    // A fixed debit can release the next turn at reservation time. Both live
    // and buffered callers still need the committed allocation before logging.
    let allocation = user_store
        .enqueue_settlement(user_id, sub_account, charge_nano, meta, &billing_breakdown)
        .await
        .map_err(|err| balance_charge_error(err, missing))?;
    allocation.apply_to_breakdown(&mut billing_breakdown);
    Ok(ChargeComputation {
        charge_nano_usd: Some(allocation.adjusted_charge_nano_usd),
        billing_breakdown: Some(billing_breakdown),
    })
}

pub(super) fn balance_charge_error(err: crate::users::BillingError, not_found: &str) -> AppError {
    match err.kind {
        BillingErrorKind::InsufficientBalance => AppError::new(
            StatusCode::PAYMENT_REQUIRED,
            "insufficient_balance",
            "insufficient balance",
        ),
        BillingErrorKind::NotFound => {
            AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", not_found)
        }
        _ => AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            err.message,
        ),
    }
}

/// Settle a terminal non-stream/buffered response. Callers enforce the
/// MP-F3 fail-closed rejection (`missing_usage_rejects`) before delivery;
/// a missing-usage response that reaches this point settles free.
pub(super) async fn maybe_charge_response(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    logical_model: &str,
    response: &urp::UrpResponse,
    billing_fields: &ResponseBillingFields,
    request_id: Option<&str>,
) -> AppResult<ChargeComputation> {
    let usage = match response.usage.as_ref() {
        Some(usage) => SettledUsage::Reported(usage),
        None => SettledUsage::MissingFree,
    };
    maybe_charge_settled(
        state,
        auth,
        attempt,
        logical_model,
        SettlementRequest {
            usage,
            output: Some(response.output.as_slice()),
            response_service_tier: billing_fields.service_tier.as_deref(),
            inference_geo: billing_fields.inference_geo.as_deref(),
        },
        request_id,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_breakdown_includes_separately_reported_reasoning_once() {
        let body = json!({
            "status": "completed",
            "usage": {
                "prompt_tokens": 32, "completion_tokens": 9, "total_tokens": 151,
                "completion_tokens_details": {"reasoning_tokens": 110}
            }
        });
        let usage = urp::decode::openai_responses::decode_response(&body)
            .unwrap()
            .usage
            .unwrap();
        let breakdown = build_usage_breakdown(&usage);
        assert_eq!(breakdown["output"]["total_tokens"], 119);
        assert_eq!(breakdown["output"]["non_reasoning_tokens"], 9);
        assert_eq!(breakdown["output"]["reasoning_tokens"], 110);
        assert_eq!(
            urp::encode::openai_responses::encode_usage(&usage)["output_tokens"],
            9
        );
    }

    #[test]
    fn messages_speed_and_inference_geo_change_billing_settlement() {
        let price = ModelPriceRecord {
            model_id: "claude-opus-5-5".into(),
            billing_mode: "tiered_expr".into(),
            input_usd_per_1m: None,
            output_usd_per_1m: None,
            cache_read_usd_per_1m: None,
            cache_write_usd_per_1m: None,
            cache_write_1h_usd_per_1m: None,
            cache_write_30m_usd_per_1m: None,
            cache_write_12h_usd_per_1m: None,
            reasoning_usd_per_1m: None,
            per_request_usd: None,
            billing_expr: Some(json!({
                "tiers": [{"input_usd_per_1m": "1"}],
                "service_tiers": {"fast": {"tiers": [{"input_usd_per_1m": "3.25"}]}},
                "geo_multipliers": {"us": "1.25"},
            })),
            source: "manual".into(),
            locked_fields: Vec::new(),
            raw_json: Value::Null,
            enabled: true,
            updated_at: jiff::Timestamp::UNIX_EPOCH,
        };
        assert!(price.is_complete());
        let usage = urp::Usage {
            input_tokens: 1,
            ..Default::default()
        };
        for (speed, request_geo, response, geo, multiplier, rate, charge) in [
            ("fast", "us", json!({}), "us", "1.25", "4.0625", 4062),
            (
                "standard",
                "global",
                json!({"message": {"usage": {"speed": "fast", "service_tier": "standard", "inference_geo": "us"}}}),
                "us",
                "1.25",
                "4.0625",
                4062,
            ),
            (
                "fast",
                "us",
                json!({"usage": {"inference_geo": "global"}}),
                "global",
                "1",
                "3.25",
                3250,
            ),
        ] {
            let request = urp::decode::anthropic::decode_request(&json!({
                "model": price.model_id,
                "messages": [{"role": "user", "content": "hello"}],
                "max_tokens": 10,
                "speed": speed,
                "inference_geo": request_geo,
            }))
            .unwrap();
            let routing = build_routing_stub(&request, None);
            let reported = ResponseBillingFields::from_json(&response);
            let request = SettlementRequest {
                usage: SettledUsage::Reported(&usage),
                output: None,
                response_service_tier: reported.service_tier.as_deref(),
                inference_geo: reported.inference_geo.as_deref(),
            };
            let (service_tier, inference_geo) = request.billing_fields(
                ProviderType::Messages,
                routing.requested_service_tier.as_deref(),
                routing.requested_inference_geo.as_deref(),
            );
            let outcome = settlement::settle(&SettlementInputs {
                priced_at: jiff::Timestamp::UNIX_EPOCH,
                search_context_size: None,
                explicit_cache: false,
                usage: request.usage,
                output: request.output,
                price: Some(&price),
                pricing_model_key: &price.model_id,
                tool_prices: &json!({}),
                requested_tool_classes: &[],
                service_tier,
                inference_geo,
                billing_group_id: None,
                group_billing_ratio: Multiplier::ONE,
            })
            .unwrap();
            assert_eq!(outcome.breakdown["service_tier"], "fast");
            assert_eq!(outcome.breakdown["applied_service_tier"], "fast");
            assert_eq!(outcome.breakdown["inference_geo"], geo);
            assert_eq!(outcome.breakdown["applied_geo_multiplier"], multiplier);
            assert_eq!(outcome.breakdown["token_line_items"][0]["usd_per_1m"], rate);
            assert_eq!(outcome.final_charge_nano, charge);
        }
    }
}
