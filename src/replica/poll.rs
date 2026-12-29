//! Replica configuration-epoch poller (E3–E4): one single-row SELECT
//! per tick; a full settings rebuild runs only when the observed epoch changed.

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::app::AppState;
use crate::settings::{ConfigEpochs, read_config_epochs};

async fn apply_config_epoch_tick(state: &AppState, last: &mut ConfigEpochs) {
    let db = state.full_db();
    let observed = match read_config_epochs(&db.db_pool).await {
        Ok(epochs) => epochs,
        Err(error) => {
            tracing::warn!(%error, "replica config epoch poll failed");
            return;
        }
    };
    if observed.access != last.access {
        db.user_store.invalidate_replica_access();
        last.access = observed.access;
    }
    let routing_changed = observed.routing != last.routing;
    if routing_changed {
        state.monoize_store.invalidate_routing_catalog();
        state.gateway.websocket_supported_overlay.clear();
        state
            .gateway
            .routing_config_revision
            .fetch_add(1, Ordering::AcqRel);
        last.routing = observed.routing;
    }
    if observed.settings != last.settings {
        state.model_capability_store.invalidate();
        match refresh_runtime(state, routing_changed).await {
            Ok(()) => {
                last.settings = observed.settings;
                return;
            }
            Err(error) => tracing::warn!(%error, "replica settings refresh failed"),
        }
    }
    if routing_changed {
        state.gateway.refresh_responses_ws_pool().await;
    }
}

async fn refresh_runtime(state: &AppState, routing_changed: bool) -> Result<(), String> {
    let settings = state.full_db().settings_store.get_all().await?;
    let next = crate::app::runtime_config_from_settings(&settings);
    state.custom_transform_store.reload().await?;
    state
        .apply_runtime_settings_update(next, routing_changed)
        .await;
    Ok(())
}

pub(crate) fn spawn_config_epoch_poller(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_applied = ConfigEpochs::default();
        while !state.gateway.background_shutdown.load(Ordering::Acquire) {
            apply_config_epoch_tick(&state, &mut last_applied).await;
            monoize_core::runtime_settings::wait_interval(|| {
                Duration::from_secs(
                    monoize_core::runtime_settings::current().config_poll_interval_seconds as u64,
                )
            })
            .await;
        }
    })
}
