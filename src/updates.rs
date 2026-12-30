//! Primary-only release notifications, independent of automatic price updates.
use crate::app::AppState;
use base64::{Engine, engine::general_purpose::STANDARD};
use monoize_update::Manifest;
use std::sync::atomic::Ordering;
use std::time::Duration;

const ATTEMPT: &str = "updates/last_attempt";
const CACHED: &str = "updates/signed_manifest";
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
    let users = state.full_db().user_store.clone();
    let changed = state.update_settings_changed.clone();
    let clients = state.gateway.http_clients.clone();
    let stop = state.gateway.background_shutdown.clone();
    let notice = state.available_update.clone();
    tokio::spawn(async move {
        let mut initialized = false;
        let mut last = settings
            .get(ATTEMPT)
            .await
            .ok()
            .flatten()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or_default();
        let mut cached = settings
            .get(CACHED)
            .await
            .ok()
            .flatten()
            .filter(|value| value.len() <= 90000)
            .and_then(|value| STANDARD.decode(value).ok())
            .and_then(|bytes| Manifest::verify(bytes).ok());
        let mut known = cached.as_ref().and_then(available);
        while !stop.load(Ordering::Acquire) {
            // As in registration, exclude internal accounts. The first real user is the administrator.
            initialized = initialized || users.user_count().await.is_ok_and(|count| count > 0);
            let enabled = initialized
                && matches!(settings.get("check_updates").await, Ok(Some(v)) if v == "true");
            let now = jiff::Timestamp::now().as_second();
            if enabled && !(0..DAY).contains(&now.saturating_sub(last)) {
                last = now;
                if settings.set(ATTEMPT, &now.to_string()).await.is_ok() {
                    let Ok(client) = monoize_update::client(clients.global_proxy_url().as_deref())
                    else {
                        continue;
                    };
                    let result = tokio::select! {
                        result = Manifest::fetch(&client) => result,
                        _ = changed.notified() => continue,
                    };
                    if let Ok(manifest) = result
                        && manifest.check_floor(cached.as_ref()).is_ok()
                    {
                        known = available(&manifest);
                        let _ = settings
                            .set(CACHED, &STANDARD.encode(manifest.signed_bytes()))
                            .await;
                        cached = Some(manifest);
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
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {},
                _ = changed.notified() => {},
            }
        }
    });
}
