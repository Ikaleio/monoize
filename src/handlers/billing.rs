use super::*;
use crate::model_price_store::{PriceSnapshot, PricingKeys};
use crate::settlement::{
    self, Models, PictureRequest, SettledUsage, SettlementInputs, SettlementOutcome,
};
use crate::upstream::reader::Meter;
use crate::urp::{
    BuiltinTool, Fallback, Head, Kind, Node, Service, Tier, TokenCounts, Tool, ToolChange,
    ToolEntry, ToolSpec, Usage,
};

impl MonoizeAttempt {
    /// Reads the request as the upstream gets it. A Channel may add cache markers, change the
    /// search configuration, or remove the fallback models after routing.
    pub(super) fn capture_price_options(&mut self, request: &urp::Request) {
        self.priced_at = jiff::Timestamp::now();
        self.fallback_models = request.fallback.as_ref().map(|fallback| match fallback {
            Fallback::Provider => Vec::new(),
            Fallback::Models(models) => models.iter().map(|entry| entry.model.clone()).collect(),
        });
        let image_model = |tool: &Tool| match &tool.spec {
            ToolSpec::Builtin {
                tool: BuiltinTool::ImageGeneration,
                model,
                ..
            } => model.clone(),
            _ => None,
        };
        let dynamic = request
            .input
            .nodes
            .iter()
            .rev()
            .filter_map(|node| match &node.kind {
                Kind::ConfigUpdate(update) => match update.tools.as_ref()? {
                    ToolChange::Replace { tools } | ToolChange::Edit { add: tools, .. } => {
                        Some(tools.iter().rev())
                    }
                },
                _ => None,
            })
            .flatten()
            .find_map(|entry| match entry {
                ToolEntry::Define(tool) => image_model(tool),
                ToolEntry::Enable(_) => None,
            });
        self.price_options.image_model =
            dynamic.or_else(|| request.tools.iter().find_map(image_model));
        if self.model_price.is_none() {
            return;
        }
        self.price_options.explicit_cache =
            self.supports_explicit_cache_breakpoints() && has_cache_marker(request);
        self.price_options.search_context_size =
            request.tools.iter().find_map(|tool| match &tool.spec {
                ToolSpec::Builtin { search, .. } => search.as_ref()?.context_size.clone(),
                _ => None,
            });
        let in_tool = request.tools.iter().find_map(|tool| match &tool.spec {
            ToolSpec::Builtin { image, .. } => image.as_deref(),
            _ => None,
        });
        self.price_options.pictures = PictureRequest::new(
            urp::codec::images::count_pictures(&request.input),
            request.image_generation.as_ref().or(in_tool),
        );
    }

    /// Whether the price counts the tokens that the upstream reports.
    fn needs_usage(&self) -> bool {
        let sheet = self.model_price.as_deref().and_then(|price| price.sheet());
        sheet.is_some_and(crate::price_sheet::needs_usage) && !self.allow_free_when_missing_usage
    }
}

fn has_cache_marker(request: &urp::Request) -> bool {
    fn is_marked(node: &Node) -> bool {
        let inner = match &node.kind {
            Kind::ToolResult(result) => result.output.as_slice(),
            _ => &[],
        };
        node.cache.is_some() || inner.iter().any(is_marked)
    }
    request.tools.iter().any(|tool| tool.cache.is_some())
        || request.input.iter().any(is_marked)
        || request
            .input
            .messages
            .iter()
            .any(|message| message.cache.is_some())
}

/// Positive charges have committed on the primary or reached the replica's
/// durable delta spool. Only then may a caller publish the terminal breakdown.
#[derive(Debug, Clone, Default)]
pub(super) struct ChargeComputation {
    pub(super) charge_nano_usd: Option<i128>,
    pub(super) billing_breakdown: Option<Value>,
}

/// The models that a response names, see [`Head::requested_model`].
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Answerer<'a> {
    pub(super) model: Option<&'a str>,
    pub(super) requested_model: Option<&'a str>,
}

impl<'a> From<&'a Head> for Answerer<'a> {
    fn from(head: &'a Head) -> Self {
        Self {
            model: Some(head.model.as_str()).filter(|model| !model.is_empty()),
            requested_model: head.requested_model.as_deref(),
        }
    }
}

impl<'a> From<&'a Meter> for Answerer<'a> {
    fn from(meter: &'a Meter) -> Self {
        Self {
            model: meter.model.as_deref(),
            requested_model: meter.requested_model.as_deref(),
        }
    }
}

pub(super) struct SettlementRequest<'a> {
    pub(super) usage: SettledUsage<'a>,
    pub(super) output: &'a [Node],
    pub(super) answerer: Answerer<'a>,
}

/// The tier and the region to bill. A provider may serve a premium request at a lower tier, or
/// any request at the tier that its project defaults to, and neither changes the price of what the
/// client asked for.
fn billed_service<'a>(
    provider_type: ProviderType,
    requested: &'a Service,
    reported: Option<&'a Service>,
) -> (Option<Tier>, Option<&'a str>) {
    // The fast mode of Messages has the key `fast` in the price tables.
    let speed = |service: &Service| service.speed.clone().map(Tier::from);
    let is_premium = |tier: &Tier| {
        matches!(tier, Tier::Priority | Tier::Ultrafast)
            || tier.as_str().eq_ignore_ascii_case("fast")
    };
    let asked = requested.tier.clone().or_else(|| speed(requested));
    let served = reported.and_then(|service| speed(service).or_else(|| service.tier.clone()));
    let is_openai = matches!(
        provider_type,
        ProviderType::Responses | ProviderType::ChatCompletion | ProviderType::OpenaiDecisions
    );
    let tier = if asked.as_ref().is_some_and(is_premium)
        || (is_openai && served.as_ref().is_some_and(is_premium))
    {
        asked
    } else {
        served.or_else(|| asked.filter(|tier| *tier == Tier::Flex))
    };
    let region = reported.and_then(|service| service.region.as_deref());
    (tier, region.or(requested.region.as_deref()))
}

/// `usage_breakdown_json` version 1. `counts` holds the [`Usage::total`] of `usage`.
pub(super) fn build_usage_breakdown(usage: &Usage, counts: &TokenCounts) -> Value {
    let used = |count: Option<u64>| count.filter(|count| *count > 0);
    let input = counts.input_by_medium.clone().unwrap_or_default();
    let cached = counts.cache_read_by_medium.clone().unwrap_or_default();
    let output = counts.output_by_medium.clone().unwrap_or_default();
    let cache = counts
        .cache_read
        .unwrap_or(0)
        .saturating_add(counts.cache_write.unwrap_or(0));
    let unknown: Map<String, Value> = usage
        .native
        .iter()
        .flat_map(|native| native.unknown())
        .map(|(path, value)| (path, value.clone()))
        .collect();
    json!({
        "version": 1,
        "input": {
            "total_tokens": counts.input,
            "uncached_tokens": counts.input.map(|input| input.saturating_sub(cache)),
            "text_tokens": input.text,
            "cached_text_tokens": cached.text,
            "cached_tokens": used(counts.cache_read),
            "cache_creation_tokens": used(counts.cache_write),
            "cache_creation_5m_tokens": used(counts.cache_write_5m),
            "cache_creation_1h_tokens": used(counts.cache_write_1h),
            "cache_creation_30m_tokens": counts.cache_write_30m,
            "cache_creation_12h_tokens": counts.cache_write_12h,
            "audio_tokens": input.audio,
            "cached_audio_tokens": cached.audio,
            "image_tokens": input.image,
            "cached_image_tokens": cached.image
        },
        "output": {
            "total_tokens": counts.output,
            "non_reasoning_tokens": counts
                .output
                .map(|output| output.saturating_sub(counts.reasoning.unwrap_or(0))),
            "text_tokens": output.text,
            "reasoning_tokens": used(counts.reasoning),
            "audio_tokens": output.audio,
            "image_tokens": output.image
        },
        "raw_usage_extra": unknown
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
    usage: Option<&Usage>,
) -> bool {
    !usage.is_some_and(settlement::has_counts) && auth.user_id.is_some() && attempt.needs_usage()
}

pub(super) fn missing_usage_error() -> AppError {
    AppError::new(
        StatusCode::FORBIDDEN,
        "usage_required",
        "upstream response did not include billable usage",
    )
}

/// Rough, for what the upstream did not count.
fn estimated_tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

/// MP-F3: the usage that a finished stream settles by.
pub(super) enum StreamUsage {
    /// Settles for free when the upstream reported nothing.
    Reported(Option<Usage>),
    Estimated(Usage),
}

impl StreamUsage {
    /// Fills in what the upstream did not count, from the size of the request and of the answer.
    pub(super) fn of(attempt: &MonoizeAttempt, meter: &Meter, sent_bytes: usize) -> Self {
        let reported = meter.usage.clone();
        let has_counts = reported.as_ref().is_some_and(settlement::has_counts);
        // The upstream would have counted the rest of an answer at its end.
        let lacks_counts = !has_counts || (meter.is_cut && !meter.is_counted);
        if !lacks_counts || !attempt.needs_usage() {
            return Self::Reported(reported);
        }
        let mut answer_bytes = meter.text_bytes;
        if meter.is_cut {
            answer_bytes += meter.other_bytes;
        } else {
            tracing::warn!("upstream stream ended without usage; billing from estimate");
        }
        let reported = reported.unwrap_or_default();
        let known = match has_counts {
            true => reported.total(),
            false => TokenCounts::default(),
        };
        Self::Estimated(Usage {
            counts: TokenCounts {
                input: known
                    .input
                    .filter(|input| *input > 0)
                    .or_else(|| Some(estimated_tokens(sent_bytes as u64))),
                output: known.output.max(Some(estimated_tokens(answer_bytes))),
                ..known
            },
            tools: reported.tools,
            service: reported.service,
            ..Usage::default()
        })
    }

    pub(super) fn settled(&self) -> SettledUsage<'_> {
        match self {
            Self::Reported(usage) => SettledUsage::reported(usage.as_ref()),
            Self::Estimated(usage) => SettledUsage::Estimated(usage),
        }
    }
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
    let usage = request.usage;
    let outcome = settle_attempt(&db.model_price_store, attempt, request).await?;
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
        .ok_or_else(|| settlement_failed("request has no billing admission"))?;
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

fn settlement_failed(message: impl Into<String>) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "billing_settlement_failed",
        message,
    )
}

async fn settle_attempt(
    model_price_store: &crate::model_price_store::ModelPriceStore,
    attempt: &MonoizeAttempt,
    request: SettlementRequest<'_>,
) -> AppResult<SettlementOutcome> {
    let SettlementRequest {
        usage,
        output,
        answerer,
    } = request;
    let default_image_tool = attempt
        .resolved_capabilities()
        .and_then(|caps| caps.responses_default_image_tool_model.as_deref());
    let models = Models {
        image_tool: attempt
            .price_options
            .image_model
            .as_deref()
            .or(default_image_tool),
        ..Models::only(&attempt.upstream_model)
    }
    .answered(
        answerer.model,
        answerer.requested_model,
        attempt.fallback_models.as_deref(),
    );
    let others = models.others(usage.usage(), output);
    let prices = if others.is_empty() {
        PriceSnapshot::default()
    } else {
        PricingKeys::from(attempt.runtime().as_ref())
            .load(
                model_price_store,
                others.iter().map(|model| (*model, *model)),
            )
            .await
            .map_err(settlement_failed)?
    };
    let (service_tier, region) = billed_service(
        attempt.provider_type,
        &attempt.requested_service,
        usage.usage().map(|usage| &usage.service),
    );
    let inputs = SettlementInputs {
        priced_at: attempt.priced_at,
        search_context_size: attempt.price_options.search_context_size.as_deref(),
        explicit_cache: attempt.price_options.explicit_cache,
        pictures: &attempt.price_options.pictures,
        usage,
        output,
        models,
        price: attempt.model_price.as_deref(),
        pricing_model_key: &attempt.pricing_model_key,
        tool_prices: &attempt.runtime().tool_prices,
        requested_tools: &attempt.requested_tools,
        service_tier: service_tier.as_ref(),
        region,
        billing_group_id: attempt.billing_group_id.as_deref(),
        group_billing_ratio: attempt.group_billing_ratio,
    };
    let outcome =
        settlement::settle(&inputs, &|model| prices.price(model, model)).map_err(|error| {
            tracing::error!(
                "billing error: settlement failed for model={}: {error}",
                attempt.upstream_model
            );
            settlement_failed(error)
        })?;
    if !outcome.unpriced_models.is_empty() {
        tracing::warn!(
            models = ?outcome.unpriced_models,
            provider_id = attempt.provider_id,
            channel_id = attempt.channel_id,
            "models without a price did a part of the work; billed at the price of {}",
            attempt.upstream_model
        );
    }
    Ok(outcome)
}

fn settlement_charge_metadata(
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    logical_model: &str,
    usage: SettledUsage<'_>,
    charge_nano: i128,
    request_id: Option<&str>,
) -> Value {
    let counts = usage.usage().map(Usage::total);
    let counts = counts.as_ref();
    json!({
        "logical_model": logical_model,
        "upstream_model": attempt.upstream_model,
        "provider_id": attempt.provider_id,
        "group_billing_ratio": attempt.group_billing_ratio,
        "billing_group_id": attempt.billing_group_id,
        "prompt_tokens": counts.and_then(|counts| counts.input),
        "completion_tokens": counts.and_then(|counts| counts.output),
        "cached_tokens": counts.and_then(|counts| counts.cache_read),
        "cache_creation_tokens": counts.and_then(|counts| counts.cache_write),
        "reasoning_tokens": counts.and_then(|counts| counts.reasoning),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_price_store::ModelPriceRecord;

    #[test]
    fn messages_speed_and_region_change_billing_settlement() {
        let price = ModelPriceRecord {
            model_id: "claude-opus-5-5".into(),
            official: None,
            source: None,
            origin: Value::Null,
            retired: false,
            custom: Some(json!({
                "text": {"input": {
                    "price": "1",
                    "overrides": [{"when": {"service_tier": {"equals": "fast"}}, "price": "3.25"}],
                }},
                "multipliers": [{"when": {"region": {"equals": "us"}}, "factor": "1.25"}],
            })),
            basis: None,
            enabled: true,
            updated_at: jiff::Timestamp::UNIX_EPOCH,
        };
        assert!(price.is_applicable());
        let service = |tier: Option<Tier>, speed: Option<&str>, region: Option<&str>| Service {
            tier,
            speed: speed.map(str::to_owned),
            region: region.map(str::to_owned),
        };
        for (requested, reported, region, multiplier, rate, charge) in [
            (
                service(None, Some("fast"), Some("us")),
                Service::default(),
                "us",
                "1.25",
                "4.0625",
                4062,
            ),
            (
                service(None, Some("standard"), Some("global")),
                service(Some(Tier::Standard), Some("fast"), Some("us")),
                "us",
                "1.25",
                "4.0625",
                4062,
            ),
            (
                service(None, Some("fast"), Some("us")),
                service(None, None, Some("global")),
                "global",
                "1",
                "3.25",
                3250,
            ),
        ] {
            let (service_tier, region_to_bill) =
                billed_service(ProviderType::Messages, &requested, Some(&reported));
            let usage = Usage {
                counts: TokenCounts {
                    input: Some(1),
                    output: Some(0),
                    ..TokenCounts::default()
                },
                ..Usage::default()
            };
            let outcome = settlement::settle(
                &SettlementInputs {
                    priced_at: jiff::Timestamp::UNIX_EPOCH,
                    search_context_size: None,
                    explicit_cache: false,
                    pictures: &PictureRequest::default(),
                    usage: SettledUsage::reported(Some(&usage)),
                    output: &[],
                    models: Models::only(&price.model_id),
                    price: Some(&price),
                    pricing_model_key: &price.model_id,
                    tool_prices: &json!({}),
                    requested_tools: &[],
                    service_tier: service_tier.as_ref(),
                    region: region_to_bill,
                    billing_group_id: None,
                    group_billing_ratio: Multiplier::ONE,
                },
                &|_| None,
            )
            .unwrap();
            assert_eq!(outcome.breakdown["service_tier"], "fast");
            assert_eq!(outcome.breakdown["applied_service_tier"], "fast");
            assert_eq!(outcome.breakdown["inference_geo"], region);
            assert_eq!(outcome.breakdown["applied_geo_multiplier"], multiplier);
            assert_eq!(outcome.breakdown["token_line_items"][0]["usd_per_1m"], rate);
            assert_eq!(outcome.final_charge_nano, charge);
        }
    }
}
