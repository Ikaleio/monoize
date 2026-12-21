use super::*;

/// Position of one dispatch within the routed Channel slots.
#[derive(Clone, Copy)]
pub(super) struct AttemptPosition {
    /// Request-wide upstream attempt number, starting at 1.
    pub(super) attempt_number: u32,
    /// Dispatches on this Channel so far, this one included.
    pub(super) channel_attempts_used: usize,
    /// FP6j-2: no later slot can follow, so this slot takes the pristine request.
    pub(super) final_slot: bool,
}

/// One dispatch to the Channel of `attempt`.
pub(super) struct AttemptSlot {
    pub(super) attempt: MonoizeAttempt,
    pub(super) position: AttemptPosition,
}

#[derive(Default)]
struct ProviderBudget {
    used: usize,
    pending: usize,
}

#[derive(Default)]
struct FailureDecision {
    class: Option<RetryableFailureClass>,
    shared_origin: bool,
    retry_after: Option<u16>,
}

/// RTA-4/RTA-5 executor shared by every forwarding path. A caller runs its
/// transport between `next` and `fail`; a local error ends the request
/// without calling `fail`.
pub(super) struct AttemptDriver {
    candidates: std::vec::IntoIter<MonoizeAttempt>,
    /// A same-Channel retry queued by `fail`, with that Channel's dispatch count.
    retry: Option<(MonoizeAttempt, usize)>,
    /// RTA-4: dispatches per Provider, bounded by its total attempt budget.
    budgets: HashMap<usize, ProviderBudget>,
    /// Pending candidates whose Provider still has budget. Affinity may
    /// promote one candidate out of order, so Providers need not be contiguous.
    reachable: usize,
    /// RTA-6c: `provider_id\0origin_key` of origins skipped after a shared-origin blast.
    shared_origin_skips: HashSet<String>,
    attempt_count: u32,
    dispatch_started: Option<Instant>,
    /// Whether passive Channel health excludes candidates and retries.
    health_gated: bool,
    pub(super) tried_providers: Vec<TriedProvider>,
    pub(super) last_failed_attempt: Option<MonoizeAttempt>,
}

impl AttemptDriver {
    pub(super) fn new(attempts: Vec<MonoizeAttempt>) -> Self {
        let mut budgets = HashMap::<usize, ProviderBudget>::new();
        for attempt in &attempts {
            budgets.entry(attempt.provider_index).or_default().pending += 1;
        }
        Self {
            reachable: attempts.len(),
            candidates: attempts.into_iter(),
            retry: None,
            budgets,
            shared_origin_skips: HashSet::new(),
            attempt_count: 0,
            dispatch_started: None,
            health_gated: true,
            tried_providers: Vec::new(),
            last_failed_attempt: None,
        }
    }

    /// Token counting never writes health samples, so cooldowns from
    /// generation traffic must not hide its Channels.
    pub(super) fn ignoring_channel_health(attempts: Vec<MonoizeAttempt>) -> Self {
        Self {
            health_gated: false,
            ..Self::new(attempts)
        }
    }

    async fn channel_routable(&self, state: &AppState, attempt: &MonoizeAttempt) -> bool {
        !self.health_gated || is_attempt_channel_healthy(state, attempt).await
    }

    /// The queued same-Channel retry, else the next candidate that neither
    /// budget nor shared-origin skip excludes.
    pub(super) async fn next(&mut self, state: &AppState) -> Option<AttemptSlot> {
        if let Some(slot) = self.next_retry(state).await {
            return Some(slot);
        }
        loop {
            let attempt = self.candidates.next()?;
            let budget = self
                .budgets
                .get_mut(&attempt.provider_index)
                .expect("routed provider");
            if budget.pending == 0 {
                continue;
            }
            budget.pending -= 1;
            self.reachable -= 1;
            if let Some(slot) = self.begin_slot(state, attempt, 0).await {
                return Some(slot);
            }
        }
    }

    pub(super) async fn next_retry(&mut self, state: &AppState) -> Option<AttemptSlot> {
        let (attempt, used) = self.retry.take()?;
        self.begin_slot(state, attempt, used).await
    }

    async fn begin_slot(
        &mut self,
        state: &AppState,
        mut attempt: MonoizeAttempt,
        used: usize,
    ) -> Option<AttemptSlot> {
        if self.should_skip(&attempt) || !self.channel_routable(state, &attempt).await {
            return None;
        }
        let channel_attempts_used = used + 1;
        // Retries can cross a price boundary. Streams keep their dispatch time.
        attempt.priced_at = jiff::Timestamp::now();
        let attempt_number = self.start_dispatch(&attempt);
        let final_slot = self.reachable == 0
            && (self.budget_spent(&attempt)
                || channel_attempts_used >= same_channel_attempt_slots(&attempt));
        Some(AttemptSlot {
            attempt,
            position: AttemptPosition {
                attempt_number,
                channel_attempts_used,
                final_slot,
            },
        })
    }

    fn start_dispatch(&mut self, attempt: &MonoizeAttempt) -> u32 {
        self.dispatch_started = Some(Instant::now());
        let budget = self
            .budgets
            .get_mut(&attempt.provider_index)
            .expect("routed provider");
        budget.used += 1;
        if attempt.provider_attempt_limit == Some(budget.used) {
            self.reachable -= std::mem::take(&mut budget.pending);
        }
        self.attempt_count += 1;
        self.attempt_count
    }

    fn budget_spent(&self, attempt: &MonoizeAttempt) -> bool {
        attempt
            .provider_attempt_limit
            .is_some_and(|limit| self.budgets[&attempt.provider_index].used >= limit)
    }

    fn should_skip(&self, attempt: &MonoizeAttempt) -> bool {
        self.budget_spent(attempt)
            || shared_origin_skip_token(attempt)
                .is_some_and(|token| self.shared_origin_skips.contains(&token))
    }

    /// Records one failure and queues a same-Channel retry when permitted.
    pub(super) async fn fail(
        &mut self,
        state: &AppState,
        slot: AttemptSlot,
        error: &AppError,
        failure_class: Option<RetryableFailureClass>,
    ) {
        let final_class = self
            .record_terminal_failure(state, &slot, error, failure_class)
            .await;
        self.schedule_retry(state, slot, error, failure_class, final_class)
            .await;
    }

    /// Counting shares request-local routing decisions but must never write
    /// health samples or invalidate an affinity binding.
    pub(super) async fn count_failure(
        &mut self,
        state: &AppState,
        slot: AttemptSlot,
        error: &AppError,
        failure_class: Option<RetryableFailureClass>,
    ) {
        let decision = self.note_failure(state, &slot, error, failure_class).await;
        self.schedule_retry(state, slot, error, failure_class, decision.class)
            .await;
    }

    async fn schedule_retry(
        &mut self,
        state: &AppState,
        slot: AttemptSlot,
        error: &AppError,
        failure_class: Option<RetryableFailureClass>,
        final_class: Option<RetryableFailureClass>,
    ) {
        if !error.target_capability
            && final_class != Some(RetryableFailureClass::Persistent)
            && self
                .allows_same_channel_retry(state, &slot, failure_class)
                .await
        {
            let interval_ms = slot.attempt.channel_retry_interval_ms;
            if interval_ms > 0 {
                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
            }
            self.retry = Some((slot.attempt, slot.position.channel_attempts_used));
        }
    }

    /// Records a failed dispatch and its health sample without scheduling a retry.
    pub(super) async fn record_terminal_failure(
        &mut self,
        state: &AppState,
        slot: &AttemptSlot,
        error: &AppError,
        failure_class: Option<RetryableFailureClass>,
    ) -> Option<RetryableFailureClass> {
        let decision = self.note_failure(state, slot, error, failure_class).await;
        if let Some(class) = decision.class {
            record_channel_failure(
                state,
                &slot.attempt,
                class,
                decision.shared_origin,
                decision.retry_after,
            )
            .await;
        }
        decision.class
    }

    async fn note_failure(
        &mut self,
        state: &AppState,
        slot: &AttemptSlot,
        error: &AppError,
        failure_class: Option<RetryableFailureClass>,
    ) -> FailureDecision {
        let mask_sensitive_info = state.monoize_runtime.read().await.mask_sensitive_info;
        self.tried_providers.push(TriedProvider::from_app_error(
            slot.position.attempt_number,
            &slot.attempt,
            error,
            self.dispatch_duration_ms(),
            mask_sensitive_info,
        ));
        self.last_failed_attempt = Some(slot.attempt.clone());
        if error.target_capability {
            return FailureDecision::default();
        }
        let custom_class = error.reported_error.classify(
            &slot.attempt.failure_classification_rules,
            error.actual_upstream_status,
        );
        let class = custom_class.or(failure_class).or_else(|| {
            classify_channel_health_failure(
                error.upstream_status,
                error
                    .upstream_code
                    .as_deref()
                    .or_else(|| is_upstream_adapter_failure(error).then_some(error.code.as_str())),
                error.upstream_type.as_deref(),
            )
        });
        let blast_status = match custom_class {
            Some(_) if failure_class == Some(RetryableFailureClass::Transient) => {
                error.actual_upstream_status
            }
            Some(_) => None,
            None => error.upstream_status,
        };
        let retry_after = if custom_class == Some(RetryableFailureClass::RateLimited) {
            error
                .reported_error
                .retry_after_seconds()
                .or(error.retry_after_seconds)
        } else {
            error.retry_after_seconds
        };
        let shared_origin = class == Some(RetryableFailureClass::Transient)
            && is_shared_origin_status(blast_status);
        if shared_origin && let Some(token) = shared_origin_skip_token(&slot.attempt) {
            self.shared_origin_skips.insert(token);
        }
        FailureDecision {
            class,
            shared_origin,
            retry_after,
        }
    }

    /// RTA-4a: the affinity-hit target earns one dispatch beyond
    /// `channel_max_retries + 1` for a Transient failure, so one transient
    /// fault on the bound Channel does not discard prompt-cache locality.
    async fn allows_same_channel_retry(
        &self,
        state: &AppState,
        slot: &AttemptSlot,
        failure_class: Option<RetryableFailureClass>,
    ) -> bool {
        let attempt = &slot.attempt;
        let limit = match failure_class {
            None | Some(RetryableFailureClass::Persistent) => return false,
            Some(RetryableFailureClass::Transient) if attempt.affinity_hit == Some(true) => {
                channel_attempt_limit(attempt) + 1
            }
            Some(_) => channel_attempt_limit(attempt),
        };
        slot.position.channel_attempts_used < limit
            && !self.should_skip(attempt)
            && self.channel_routable(state, attempt).await
    }

    /// Image transport negotiation is another dispatch on the same slot,
    /// not a passive failure or a same-Channel retry.
    pub(super) fn negotiate(
        &mut self,
        slot: &mut AttemptSlot,
        error: &AppError,
        mask_sensitive_info: bool,
    ) {
        self.tried_providers.push(TriedProvider::from_app_error(
            slot.position.attempt_number,
            &slot.attempt,
            error,
            self.dispatch_duration_ms(),
            mask_sensitive_info,
        ));
        slot.position.attempt_number = self.start_dispatch(&slot.attempt);
    }

    fn dispatch_duration_ms(&self) -> Option<u64> {
        self.dispatch_started
            .map(|started| started.elapsed().as_millis() as u64)
    }

    /// RTA-8 plus SE1d: same-family routes also forward the final attempt's
    /// retry and rate-limit headers.
    pub(super) fn exhausted_error(
        &self,
        logical_model: &str,
        downstream: DownstreamProtocol,
    ) -> AppError {
        self.exhausted_error_for(logical_model, |upstream| {
            downstream.is_same_family(upstream)
        })
    }

    pub(super) fn exhausted_error_for(
        &self,
        logical_model: &str,
        same_family: impl FnOnce(ProviderType) -> bool,
    ) -> AppError {
        let mut err = build_exhausted_upstream_error(logical_model, &self.tried_providers);
        match self.last_failed_attempt.as_ref() {
            Some(attempt) if same_family(attempt.provider_type) => {
                if let Some(last) = self.tried_providers.last() {
                    err.forwarded_headers = last.forwarded_headers.clone();
                }
            }
            // A translated error has no native `param` to keep or omit; OpenAI envelopes
            // then carry an explicit `null`.
            Some(_) => err.param_is_null |= err.param.is_none(),
            None => {}
        }
        err
    }
}

/// RTA-4: `channel_max_retries + 1` dispatches per Channel.
fn channel_attempt_limit(attempt: &MonoizeAttempt) -> usize {
    (attempt.channel_max_retries + 1).max(1) as usize
}

/// RTA-4/RTA-4a: the Channel's slot count, including the affinity-hit
/// target's extra slot that `allows_same_channel_retry` may grant.
fn same_channel_attempt_slots(attempt: &MonoizeAttempt) -> usize {
    channel_attempt_limit(attempt) + usize::from(attempt.affinity_hit == Some(true))
}

fn shared_origin_skip_token(attempt: &MonoizeAttempt) -> Option<String> {
    let origin_key = attempt.origin_key.as_deref()?;
    Some(format!("{}\0{origin_key}", attempt.provider_id))
}

pub(super) struct RequestRoutingSnapshot {
    pub(super) config: Arc<crate::app::RequestConfig>,
    pub(super) providers: Arc<[MonoizeProvider]>,
    pub(super) catalog: Arc<urp::capabilities::CapabilityCatalog>,
}

impl std::fmt::Debug for RequestRoutingSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The catalog includes credentials for other attempts on this request.
        f.debug_struct("RequestRoutingSnapshot")
            .field("routing_revision", &self.config.routing_revision)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub(super) struct MonoizeAttempt {
    pub(super) priced_at: jiff::Timestamp,
    pub(super) search_context_size: Option<String>,
    pub(super) explicit_cache: bool,
    pub(super) provider_id: String,
    pub(super) provider_name: String,
    pub(super) provider_type: ProviderType,
    pub(super) channel_id: String,
    pub(super) channel_name: String,
    pub(super) base_url: String,
    pub(super) api_key: String,
    pub(super) logical_model: String,
    pub(super) upstream_model: String,
    pub(super) requested_service_tier: Option<String>,
    pub(super) requested_inference_geo: Option<String>,
    pub(super) server_tool_usage_classes: Vec<String>,
    pub(super) provider_index: usize,
    pub(super) breaker: BreakerPolicy,
    pub(super) channel_max_retries: i32,
    pub(super) channel_retry_interval_ms: u64,
    pub(super) failure_classification_rules: crate::settings::CompiledFailureRules,
    pub(super) circuit_breaker_enabled: bool,
    pub(super) per_model_circuit_break: bool,
    pub(super) provider_attempt_limit: Option<usize>,
    pub(super) request_timeout_ms: u64,
    pub(super) extra_fields_whitelist: Vec<String>,
    pub(super) strip_cross_protocol_nested_extra: bool,
    pub(super) model_price: Option<Arc<crate::model_price_store::ModelPriceRecord>>,
    pub(super) pricing_model_key: String,
    pub(super) allow_free_when_unpriced: bool,
    pub(super) allow_free_when_missing_usage: bool,
    pub(super) billing_group_id: Option<String>,
    pub(super) group_billing_ratio: Multiplier,
    pub(super) affinity_key: Option<crate::monoize_routing::ChannelAffinityKey>,
    pub(super) affinity_key_hash: Option<String>,
    pub(super) affinity_hit: Option<bool>,
    pub(super) affinity_target: Option<String>,
    pub(super) affinity_enabled: bool,
    pub(super) affinity_idle_ttl_seconds: u64,
    pub(super) affinity_failback_mode: crate::monoize_routing::AffinityFailbackMode,
    pub(super) affinity_failback_delay_seconds: u64,
    pub(super) routing_config_revision: u64,
    pub(super) proxy_url: Option<String>,
    pub(super) extra_headers: Option<std::collections::BTreeMap<String, String>>,
    pub(super) session_affinity_auto: bool,
    pub(super) websocket_supported: Option<bool>,
    pub(super) responses: crate::monoize_routing::ResponsesOptions,
    pub(super) chat_dialect: urp::encode::openai_chat::ChatDialect,
    pub(super) channel_capability_patch: Option<urp::capabilities::CapabilityPatch>,
    pub(super) snapshot: Arc<RequestRoutingSnapshot>,
    pub(super) capabilities: OnceLock<urp::capabilities::ResolvedModelCapabilities>,
    pub(super) client_session_id: Option<String>,
    pub(super) derived_session_affinity: Option<String>,
    pub(super) session_affinity_value: Option<String>,
    pub(super) client_anthropic_headers: urp::AnthropicClientHeaders,
    pub(super) origin_key: Option<String>,
    pub(super) origin_peers: Option<Arc<[OriginPeer]>>,
}

impl MonoizeAttempt {
    pub(super) fn runtime(&self) -> &Arc<MonoizeRuntimeConfig> {
        &self.snapshot.config.runtime
    }

    pub(super) fn provider(&self) -> &MonoizeProvider {
        &self.snapshot.providers[self.provider_index]
    }

    pub(super) fn provider_transforms(&self) -> &[TransformRuleConfig] {
        self.snapshot
            .providers
            .get(self.provider_index)
            .map_or(&[], |provider| provider.transforms.as_slice())
    }

    pub(super) fn resolved_capabilities(
        &self,
    ) -> Option<(
        urp::ProviderProtocol,
        &urp::capabilities::ResolvedModelCapabilities,
    )> {
        let protocol = provider_type_protocol(self.provider_type)?;
        let caps = self.capabilities.get_or_init(|| {
            let mut caps = self
                .snapshot
                .catalog
                .resolve(
                    protocol,
                    Some(self.chat_dialect),
                    &self.upstream_model,
                    None,
                )
                .capabilities;
            caps.apply_scoped_overrides(
                &self.runtime().global_capability_overrides,
                &self.logical_model,
            );
            if let Some(provider) = self.snapshot.providers.get(self.provider_index) {
                caps.apply_scoped_overrides(&provider.capability_overrides, &self.logical_model);
            }
            if let Some(patch) = &self.channel_capability_patch {
                caps.apply_patch(patch);
            }
            caps
        });
        Some((protocol, caps))
    }

    pub(super) fn supports_explicit_cache_breakpoints(&self) -> bool {
        self.resolved_capabilities()
            .is_some_and(|(_, caps)| caps.supports_explicit_cache_breakpoints)
    }

    pub(super) fn requires_buffered_response_stream(&self, downstream: DownstreamProtocol) -> bool {
        !matches!(downstream, DownstreamProtocol::Responses)
            && self
                .resolved_capabilities()
                .is_some_and(|(_, caps)| caps.extract_markdown_images)
    }

    pub(super) fn normalize_outbound_request(&self, req: &mut urp::UrpRequest) -> AppResult<()> {
        let Some((protocol, caps)) = self.resolved_capabilities() else {
            return Ok(());
        };
        urp::compat::normalize_request_for_capabilities(req, caps)
            .map_err(|msg| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", msg))?;
        if !self.is_responses_peer() {
            urp::normalize_history_ids(&mut req.input, protocol);
        }
        Ok(())
    }

    fn is_responses_peer(&self) -> bool {
        // A bridge transports history for another adapter. Only the final
        // hop knows which ID grammar applies to the real upstream.
        self.provider_type == ProviderType::Responses
            && self.extra_headers.as_ref().is_some_and(|headers| {
                headers
                    .iter()
                    .any(|(k, v)| crate::upstream_websocket::is_peer_header(k, v))
            })
    }

    pub(super) fn normalize_response_capabilities(&self, resp: &mut urp::UrpResponse) {
        if let Some((_, caps)) = self.resolved_capabilities() {
            urp::compat::normalize_response_for_capabilities(resp, caps);
        }
    }

    pub(super) fn chat_wire_paths(&self) -> Option<urp::capabilities::ChatWirePaths> {
        if self.provider_type != ProviderType::ChatCompletion {
            return None;
        }
        self.resolved_capabilities()?.1.chat_wire_paths()
    }
}

#[derive(Clone, Debug)]
pub(super) struct OriginPeer {
    pub(super) channel_id: String,
    pub(super) breaker: BreakerPolicy,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BreakerPolicy {
    pub(super) passive_failure_count_threshold: u32,
    pub(super) passive_cooldown_seconds: u64,
    pub(super) passive_window_seconds: u64,
    pub(super) rate_limit_wait: Option<u64>,
    pub(super) recovery_mode: crate::monoize_routing::RecoveryMode,
    pub(super) probe_interval: u64,
}
