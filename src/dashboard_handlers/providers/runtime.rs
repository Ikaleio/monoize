use crate::app::AppState;
pub(in crate::dashboard_handlers) use monoize_core::monoize_routing::console::summarize_channel_health;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
pub(super) async fn advance_routing_config_revision(state: &AppState, channel_ids: &[String]) {
    let ids: HashSet<&str> = channel_ids.iter().map(String::as_str).collect();
    let mut health = state.gateway.channel_health.lock().unwrap();
    state
        .gateway
        .routing_config_revision
        .fetch_add(1, Ordering::AcqRel);
    if ids.is_empty() {
        return;
    }
    health.retain(|channel_key, _| {
        let channel_id = channel_key
            .split_once("::")
            .map(|(channel_id, _)| channel_id)
            .unwrap_or(channel_key.as_str());
        !ids.contains(channel_id)
    });
}

pub(super) async fn prune_provider_channel_affinity(state: &AppState, channel_ids: &[String]) {
    if channel_ids.is_empty() {
        return;
    }
    let ids: HashSet<&str> = channel_ids.iter().map(String::as_str).collect();
    state
        .gateway
        .channel_affinity
        .lock()
        .unwrap()
        .retain(|_, binding| !ids.contains(binding.channel_id.as_ref()));
}
