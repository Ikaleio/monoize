//! Reconcile persistent upstream connections with live routing and network policy.
use super::Gateway;
use crate::monoize_routing::{
    MonoizeChannel, MonoizeProvider, MonoizeProviderType, MonoizeRuntimeConfig, ResponsesOptions,
    ResponsesTransport,
};
use std::sync::atomic::Ordering;

impl Gateway {
    /// Reconcile the complete set of physical WS routes, including zero-floor
    /// routes that may still have active continuations.
    pub async fn refresh_responses_ws_pool(&self) {
        self.reconcile_responses_ws_pool(false).await;
    }

    pub(super) async fn reconcile_responses_ws_pool(&self, limits_changed: bool) {
        // Serialize snapshot reads with publication so two simultaneous edits
        // cannot reinstall targets from an older snapshot.
        let _refresh = self.responses_pool_refresh.lock().await;
        if limits_changed {
            self.responses_pool.invalidate();
        }
        let providers = match self.routes.providers().await {
            Ok(providers) => providers,
            Err(error) => {
                tracing::warn!(%error, "failed to load configured upstream hosts and WS targets");
                return;
            }
        };
        let proxy = self.http_clients.global_proxy_url();
        register_upstream_hosts(proxy.as_deref(), &providers);
        if self.background_shutdown.load(Ordering::Acquire) {
            return;
        }
        let runtime = self.monoize_runtime.read().await.clone();
        self.urp_pool
            .reconcile(&providers, &runtime, proxy.as_deref(), limits_changed);
        let mut targets = Vec::new();
        for provider in providers.iter().filter(|provider| provider.enabled) {
            self.prewarm_responses_channels(provider, &runtime, proxy.as_deref(), &mut targets);
        }
        self.responses_pool.reconcile_channels(targets);
    }

    fn prewarm_responses_channels(
        &self,
        provider: &MonoizeProvider,
        runtime: &MonoizeRuntimeConfig,
        global_proxy: Option<&str>,
        targets: &mut Vec<crate::upstream_websocket::UpstreamWsTarget>,
    ) {
        use crate::handlers::routing::{
            effective_websocket_supported, resolve_static_ws_extra_headers,
        };
        use crate::upstream_websocket::UpstreamWsTarget;

        for channel in &provider.channels {
            if !channel.enabled
                || channel.weight <= 0
                || !channel.has_any_models()
                || channel.forward_client_key
                || channel.api_key.trim().is_empty()
                || effective_websocket_supported(self, channel) == Some(false)
            {
                continue;
            }
            let (headers, has_dynamic_auth) =
                resolve_static_ws_extra_headers(channel.extra_headers.as_ref(), &channel.api_key);
            for mut options in responses_routes(channel) {
                if has_dynamic_auth {
                    options.min_warm_connections = 0;
                }
                let headers = headers.clone();
                targets.push(UpstreamWsTarget {
                    pool: self.responses_pool.clone(),
                    options,
                    identity: None,
                    policy: Default::default(),
                    provider_id: provider.id.clone(),
                    base_url: channel.base_url.clone(),
                    static_base_url: channel.base_url.clone(),
                    static_headers: headers.clone(),
                    headers,
                    egress: channel.egress().or_proxy(global_proxy),
                    timeout_ms: runtime.request_timeout(provider),
                    channel_id: channel.id.clone(),
                    upstream_model: String::new(),
                });
            }
        }
    }
}

fn responses_routes(channel: &MonoizeChannel) -> Vec<ResponsesOptions> {
    // Endpoint, credentials, proxy and timeout are fixed within a Channel.
    // Dialect, transport and multiplex distinguish its WS pool routes; Codex
    // routes carry warm_floor() == 0 so they enroll in active_routes without
    // prewarming idle spares.
    let mut routes: Vec<ResponsesOptions> = Vec::new();
    let models = channel
        .models
        .keys()
        .map(String::as_str)
        .chain(channel.wildcard_models.iter().map(|(pat, _)| pat.as_str()));
    for model in models {
        add_responses_route(&mut routes, channel, model);
    }
    routes
}

fn add_responses_route(routes: &mut Vec<ResponsesOptions>, channel: &MonoizeChannel, model: &str) {
    let (api, _, mut options) = channel.effective_api_type(model);
    if api != MonoizeProviderType::Responses || options.transport == ResponsesTransport::Http {
        return;
    }
    options.min_warm_connections = options.min_warm_connections.min(256);
    if let Some(route) = routes.iter_mut().find(|route| {
        route.dialect == options.dialect
            && route.transport == options.transport
            && route.multiplex == options.multiplex
    }) {
        route.min_warm_connections = route.min_warm_connections.max(options.min_warm_connections);
    } else {
        routes.push(options);
    }
}

pub(super) fn limits_changed(
    old: &crate::runtime_settings::Options,
    next: &crate::runtime_settings::Options,
) -> bool {
    old.responses_ws_message_max_bytes != next.responses_ws_message_max_bytes
        || old.responses_ws_connection_max_bytes != next.responses_ws_connection_max_bytes
        || old.responses_ws_history_max_bytes != next.responses_ws_history_max_bytes
        || old.responses_ws_history_max_items != next.responses_ws_history_max_items
        || old.responses_ws_max_turns != next.responses_ws_max_turns
        || old.responses_ws_max_age_secs != next.responses_ws_max_age_secs
        || old.responses_ws_sse_frame_max_bytes != next.responses_ws_sse_frame_max_bytes
        || old.responses_ws_sse_buffer_max_bytes != next.responses_ws_sse_buffer_max_bytes
        || old.responses_ws_queue_max_bytes != next.responses_ws_queue_max_bytes
        || old.responses_ws_shared_queue_max_bytes != next.responses_ws_shared_queue_max_bytes
        || old.responses_ws_prefix_index_max_bytes != next.responses_ws_prefix_index_max_bytes
        || old.responses_pool_max_idle != next.responses_pool_max_idle
        || old.responses_pool_channel_connections != next.responses_pool_channel_connections
        || old.responses_pool_spares_per_route != next.responses_pool_spares_per_route
        || old.responses_pool_spare_ttl_secs != next.responses_pool_spare_ttl_secs
        || old.responses_pool_session_ttl_secs != next.responses_pool_session_ttl_secs
        || old.responses_pool_max_age_secs != next.responses_pool_max_age_secs
}

fn register_upstream_hosts(global_proxy: Option<&str>, providers: &[MonoizeProvider]) {
    // SAN-D1 step 2: request logs and early errors can name any configured host.
    if let Some(proxy_url) = global_proxy {
        crate::error_sanitize::register_configured_url(proxy_url);
    }
    for channel in providers.iter().flat_map(|provider| &provider.channels) {
        crate::error_sanitize::register_configured_url(&channel.base_url);
        if let Some(proxy_url) = channel.proxy_url.as_deref() {
            crate::error_sanitize::register_configured_url(proxy_url);
        }
    }
}
