//! Primary-only release notifications, independent of automatic price updates.
use crate::app::AppState;
use base64::{Engine, engine::general_purpose::STANDARD};
use monoize_update::Manifest;
use std::sync::atomic::Ordering;
use std::time::Duration;

const ATTEMPT: &str = "runtime/updates/last_attempt";
const CACHED: &str = "runtime/updates/signed_manifest";
const DAY: i64 = 86400;

fn available(manifest: &Manifest) -> Option<String> {
    let target = monoize_update::native_target()?;
    let update = manifest
        .newer("monoize", target, env!("CARGO_PKG_VERSION"))
        .ok()??;
    Some(update.version.to_owned())
}

/// Start on the primary after reading the database-backed proxy configuration.
pub fn start(state: &AppState) {
    let settings = state.full_db().settings_store.clone();
    let clients = state.gateway.http_clients.clone();
    let stop = state.gateway.background_shutdown.clone();
    let notice = state.available_update.clone();
    tokio::spawn(async move {
        let mut last = settings
            .get(ATTEMPT)
            .await
            .ok()
            .flatten()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or_default();
        let mut known = settings
            .get(CACHED)
            .await
            .ok()
            .flatten()
            .filter(|value| value.len() <= 90000)
            .and_then(|value| STANDARD.decode(value).ok())
            .and_then(|bytes| Manifest::verify(bytes).ok())
            .and_then(|manifest| available(&manifest));
        while !stop.load(Ordering::Acquire) {
            let enabled = matches!(settings.get("check_updates").await, Ok(Some(v)) if v == "true");
            let now = jiff::Timestamp::now().as_second();
            if enabled && !(0..DAY).contains(&now.saturating_sub(last)) {
                last = now;
                if settings.set(ATTEMPT, &now.to_string()).await.is_ok() {
                    match Manifest::fetch(&clients.global_client()).await {
                        Ok(manifest) => {
                            known = available(&manifest);
                            let _ = settings
                                .set(CACHED, &STANDARD.encode(manifest.signed_bytes()))
                                .await;
                        }
                        Err(error) => {
                            tracing::debug!(reason = error.code(), "release check failed")
                        }
                    }
                }
            }
            notice.send_if_modified(|old| {
                let next = enabled.then_some(&known).and_then(Option::as_ref);
                if old.as_ref() == next {
                    return false;
                }
                *old = next.cloned();
                true
            });
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}
