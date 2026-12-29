//! Optional discovery for clients that need a model's actual limits before they can start.

use crate::clients::files;
use monoize_core::{
    bounded_response::read_response_body_with_limit,
    gateway::Gateway,
    handlers::ModelProfile,
    models_dev::{self, Catalog},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime},
};
use tokio::sync::watch;

const DAY: Duration = Duration::from_secs(86_400);
const MAX_DOWNLOAD: usize = 32 * 1024 * 1024;
const MAX_CACHE: u64 = 8 * 1024 * 1024;

// A single user service owns this file across gateway and worker-pool reloads. Use the file's
// timestamp for the last attempt, including failed attempts that preserved an older catalog.
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

struct Store {
    catalog: Arc<Catalog>,
    attempted: SystemTime,
    pending: Option<watch::Receiver<()>>,
}

impl Store {
    fn read(path: &Path) -> Self {
        let metadata = fs::metadata(path)
            .ok()
            .filter(|m| m.len() <= MAX_CACHE && m.is_file());
        let cached = metadata.and_then(|meta| {
            let bytes = fs::read(path).ok()?;
            let catalog = serde_json::from_slice(&bytes).ok()?;
            Some((catalog, meta.modified().ok()?))
        });
        let (catalog, attempted) =
            cached.unwrap_or_else(|| (Catalog::default(), SystemTime::UNIX_EPOCH));
        Self {
            catalog: Arc::new(catalog),
            attempted,
            pending: None,
        }
    }
}

pub(super) fn complete(gateway: &Gateway, models: &mut [(String, ModelProfile)], connect: bool) {
    let Some(dir) = monoize_control::config_dir() else {
        return;
    };
    let path = dir.join("models-dev.json");
    if files::no_link(&path).is_err() {
        return;
    }
    let store = STORE.get_or_init(|| Mutex::new(Store::read(&path)));
    let runtime = tokio::runtime::Handle::current();
    let pending = {
        let mut cache = store.lock().unwrap();
        if connect && cache.attempted.elapsed().map_or(true, |age| age >= DAY) {
            let (tx, rx) = watch::channel(());
            cache.attempted = SystemTime::now();
            cache.pending = Some(rx);
            let proxy = gateway.http_clients.global_proxy_url();
            runtime.spawn(async move {
                let result = download(proxy.as_deref()).await;
                let _ = tokio::task::spawn_blocking(move || publish(store, path, result)).await;
                drop(tx);
            });
        }
        if connect && cache.catalog.is_empty() {
            cache.pending.clone()
        } else {
            None
        }
    };
    // Never hold the cache lock across I/O or keep a launch waiting for a slow provider. The
    // request continues after this deadline; a later launch will see the completed snapshot.
    if let Some(mut pending) = pending {
        runtime.block_on(async {
            let _ = tokio::time::timeout(Duration::from_millis(1800), pending.changed()).await;
        });
    }
    let catalog = Arc::clone(&store.lock().unwrap().catalog);
    if !catalog.is_empty() {
        for (_, model) in models {
            if model.needs_metadata() {
                model.supplement(&catalog);
            }
        }
    }
}

async fn download(proxy: Option<&str>) -> Result<Catalog, String> {
    let client = monoize_core::http_clients::discovery_client(&monoize_core::egress::Egress::new(
        proxy, None,
    ))?;
    let response = client
        .get(models_dev::URL)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.without_url().to_string())?;
    let bytes = read_response_body_with_limit(response, MAX_DOWNLOAD)
        .await
        .map_err(|error| error.to_string())?;
    tokio::task::spawn_blocking(move || {
        let root = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        Catalog::parse(&root)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn publish(store: &Mutex<Store>, path: PathBuf, result: Result<Catalog, String>) {
    let catalog = {
        let mut cache = store.lock().unwrap();
        match result {
            Ok(catalog) => cache.catalog = Arc::new(catalog),
            Err(error) => tracing::warn!(%error, "Could not update models.dev metadata"),
        }
        cache.pending = None;
        Arc::clone(&cache.catalog)
    };
    let bytes = serde_json::to_vec(&*catalog).expect("model hints contain only JSON values");
    if files::no_link(&path).is_err() {
        return;
    }
    if let Err(error) = files::write(&path, Some(&bytes), 0o600) {
        tracing::warn!(%error, "Could not cache models.dev metadata");
    }
}
