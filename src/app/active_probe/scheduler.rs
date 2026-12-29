use super::*;
use futures_util::StreamExt;
use monoize_core::handlers::channel_probe::{ChannelProbeOutcome, prepare_channel_probe};
use monoize_core::monoize_routing::{MonoizeChannel, MonoizeProvider, recovery::*};

/// Primary-only background loop that probes unhealthy channels and records each
/// successful probe as a billed request log for the probe system user.
pub(in crate::app) struct ActiveProbeScheduler {
    pub(in crate::app) state: AppState,
    pub(in crate::app) user_id: String,
    /// Keeps shutdown waiting until the loop has exited.
    pub(in crate::app) _task_registration: TaskRegistration,
}

struct ProbeTick<'a> {
    scheduler: &'a ActiveProbeScheduler,
    pricing: &'a PriceSnapshot,
    settings: &'a MonoizeRuntimeConfig,
    revision: u64,
}

impl ActiveProbeScheduler {
    pub(in crate::app) fn spawn(self) {
        tokio::spawn(self.run());
    }

    fn shutting_down(&self) -> bool {
        self.state
            .gateway
            .background_shutdown
            .load(Ordering::Acquire)
    }

    async fn run(self) {
        while !self.shutting_down() {
            sleep(std::time::Duration::from_secs(1)).await;
            if self.shutting_down() {
                break;
            }
            self.tick().await;
        }
    }

    async fn tick(&self) {
        let (revision, due) = due_keys(&self.state.gateway);
        if due.is_empty() || self.shutting_down() {
            return;
        }
        let providers = match self
            .state
            .monoize_store
            .list_active_probe_candidates()
            .await
        {
            Ok(providers) => providers,
            Err(_) => return,
        };
        let (settings, pricing) = {
            let settings = self.state.gateway.monoize_runtime.read().await;
            (settings.clone(), self.state.pricing_policy())
        };
        let jobs = build_probe_jobs(&due, &providers, &settings);
        if jobs.is_empty() {
            return;
        }
        let pricing = match pricing
            .keys
            .load(
                &self.state.full_db().model_price_store,
                jobs.iter()
                    .map(|job| (job.probe.upstream_model, job.probe.logical_model)),
            )
            .await
        {
            Ok(snapshot) => snapshot,
            Err(err) => {
                tracing::warn!(error = %err, "active probe pricing snapshot failed");
                PriceSnapshot::default()
            }
        };
        let tick = ProbeTick {
            scheduler: self,
            pricing: &pricing,
            settings: &settings,
            revision,
        };
        let mut active = futures_util::stream::FuturesUnordered::new();
        for job in jobs {
            if active.len() == 8 {
                let _ = active.next().await;
            }
            if self.shutting_down() {
                break;
            }
            active.push(tick.run_job(job));
        }
        while active.next().await.is_some() {}
    }
}

fn log_probe_result(
    provider: &MonoizeProvider,
    channel: &MonoizeChannel,
    model: &str,
    success: bool,
) {
    tracing::debug!(channel_id = %channel.id, provider = %provider.name, probe_model = %model, success, "active health probe result");
}

impl ProbeTick<'_> {
    async fn run_job(&self, job: ProbeJob<'_>) {
        if self.scheduler.shutting_down() {
            return;
        }
        let http = match self
            .scheduler
            .state
            .gateway
            .http_clients
            .for_channel(&job.channel.egress())
        {
            Ok(client) => client,
            Err(error) => {
                tracing::warn!(channel_id = %job.channel.id, %error, "active probe skipped because channel proxy could not be built");
                return;
            }
        };
        let Some(outcome) = self.execute_probe(&job, &http).await else {
            return;
        };
        update_health(&self.scheduler.state.gateway, self.revision, &job, &outcome);
    }

    async fn admit_probe_log(
        user_store: &UserStore,
        log_context: ActiveProbeLogContext<'_>,
    ) -> Option<crate::db_cache::RequestLogReservation> {
        let request_log_reservation = match user_store.reserve_terminal_request_log() {
            Ok(reservation) => reservation,
            Err(error) => {
                tracing::warn!(
                    channel_id = %log_context.channel_id,
                    channel_name = %log_context.channel_name,
                    provider = %log_context.provider_name,
                    probe_model = %log_context.logical_model,
                    "active probe skipped because request-log spool admission failed: {error}"
                );
                return None;
            }
        };
        if let Err(error) = user_store
            .arm_terminal_request_log(
                build_active_probe_interrupted_log(log_context),
                &request_log_reservation,
            )
            .await
        {
            tracing::warn!(
                channel_id = %log_context.channel_id,
                channel_name = %log_context.channel_name,
                provider = %log_context.provider_name,
                probe_model = %log_context.logical_model,
                "active probe skipped because request-log fallback could not be armed: {error}"
            );
            return None;
        }
        Some(request_log_reservation)
    }

    /// Reserves and arms the terminal request log, runs the probe, then cancels the
    /// reservation on failure or settles it on success.
    async fn execute_probe(
        &self,
        job: &ProbeJob<'_>,
        probe_http: &reqwest::Client,
    ) -> Option<ChannelProbeOutcome> {
        let ProbeJob {
            provider,
            channel,
            probe,
            ..
        } = job;
        let model_name = probe.logical_model;
        if !can_dispatch(&self.scheduler.state.gateway, self.revision, job.due)
            || self.scheduler.shutting_down()
        {
            return None;
        }
        let prepared = match prepare_channel_probe(
            &self.scheduler.state.gateway,
            probe_http,
            provider,
            channel,
            *probe,
            self.settings,
            job.stream,
        )
        .await
        {
            Ok(prepared) => prepared,
            Err(error) => {
                log_probe_result(provider, channel, model_name, false);
                return Some(error.into_outcome());
            }
        };
        if self.scheduler.shutting_down() {
            return None;
        }
        let user_store = &self.scheduler.state.full_db().user_store;
        let request_id = uuid::Uuid::new_v4().to_string();
        let transformed_model = prepared
            .upstream_model()
            .filter(|model| *model != probe.upstream_model)
            .map(str::to_owned);
        let log_context = ActiveProbeLogContext {
            request_id: &request_id,
            user_id: &self.scheduler.user_id,
            provider_id: &provider.id,
            provider_name: &provider.name,
            provider_type: probe.provider_type,
            channel_id: &channel.id,
            channel_name: &channel.name,
            logical_model: model_name,
            upstream_model: transformed_model.as_deref().unwrap_or(probe.upstream_model),
            is_stream: prepared.is_stream(),
            created_at: jiff::Timestamp::now(),
        };
        let request_log_reservation = Self::admit_probe_log(user_store, log_context).await?;
        if !can_dispatch(&self.scheduler.state.gateway, self.revision, job.due)
            || self.scheduler.shutting_down()
        {
            if let Err(error) = user_store
                .cancel_terminal_request_log(&request_log_reservation)
                .await
            {
                tracing::error!(
                    channel_id = %channel.id,
                    channel_name = %channel.name,
                    provider = %provider.name,
                    probe_model = %model_name,
                    "active probe request-log reservation cancellation failed: {error}"
                );
            }
            return None;
        }
        let started_at = std::time::Instant::now();
        let mut outcome = prepared.send(job.timeout_ms).await;
        log_probe_result(provider, channel, model_name, outcome.ok);
        if !outcome.ok {
            if let Err(error) = user_store
                .cancel_terminal_request_log(&request_log_reservation)
                .await
            {
                tracing::error!(
                    channel_id = %channel.id,
                    channel_name = %channel.name,
                    provider = %provider.name,
                    probe_model = %model_name,
                    "failed active probe request-log reservation cancellation failed: {error}"
                );
                return None;
            }
            return Some(outcome);
        }
        if let Err(error) = persist_active_probe_request_log(
            user_store,
            log_context,
            self.pricing.resolve(probe.upstream_model, model_name),
            outcome.usage.take(),
            started_at.elapsed().as_millis() as u64,
            request_log_reservation,
        )
        .await
        {
            tracing::error!(
                channel_id = %channel.id,
                channel_name = %channel.name,
                provider = %provider.name,
                probe_model = %model_name,
                "active probe request log could not be durably enqueued: {error}"
            );
            return None;
        }
        Some(outcome)
    }
}
