use super::*;
use crate::{app::RuntimeConfig, db::DbPool, entity::system_settings};
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QuerySelect};
use sea_orm_migration::SchemaManager;

const PREFIX: &str = "runtime/";
/// Where a node remembers its name. A container that is built again has another hostname.
const ID_FILE: &str = "./data/node-id";

/// The name of a node by its hostname and listen address, as an admin writes it.
fn host_id(listen: &str) -> String {
    let host = std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .unwrap_or_else(|| "local".to_owned());
    format!("{}@{listen}", host.trim())
}

pub(super) async fn list(db: &DbPool) -> Result<Vec<String>, String> {
    let rows = system_settings::Entity::find()
        .select_only()
        .column(system_settings::Column::Key)
        .filter(system_settings::Column::Key.starts_with(PREFIX))
        .into_tuple::<String>()
        .all(db.read())
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter_map(|key| key.strip_prefix(PREFIX).map(str::to_owned))
        .collect())
}

/// Settings that only earlier versions know. No migration can remove them in time, because the
/// profile decides whether this node may run migrations at all.
const RETIRED: &[&str] = &[
    "request_capture_max_attempts",
    "request_capture_max_frames",
    "request_capture_max_frame_bytes",
];

fn parse(profile: &str) -> serde_json::Result<Options> {
    let mut stored: serde_json::Map<String, Value> = serde_json::from_str(profile)?;
    let known = stored.len();
    stored.retain(|name, _| !RETIRED.contains(&name.as_str()));
    if stored.len() == known {
        return serde_json::from_str(profile);
    }
    serde_json::from_str(&Value::Object(stored).to_string())
}

pub(super) async fn read(db: &DbPool, id: &str) -> Result<Option<(Options, String)>, String> {
    let row = system_settings::Entity::find_by_id(format!("{PREFIX}{id}"))
        .one(db.read())
        .await
        .map_err(|e| e.to_string())?;
    row.map(|row| {
        parse(&row.value)
            .map(|options| (options, row.updated_at))
            .map_err(|e| {
                format!(
                    "Invalid runtime settings at line {}, column {}",
                    e.line(),
                    e.column()
                )
            })
    })
    .transpose()
}

pub(super) async fn write(
    db: &DbPool,
    id: &str,
    options: &Options,
    revision: Option<&str>,
) -> Result<String, String> {
    let updated = crate::timestamps::rfc3339(jiff::Timestamp::now());
    let mut stored = options.value();
    // Older binaries reject a literal zero. A missing field selects each
    // version's default and keeps binary rollback possible.
    if options.responses_ws_prefix_index_max_bytes == 0 {
        stored
            .as_object_mut()
            .unwrap()
            .remove("responses_ws_prefix_index_max_bytes");
    }
    // They reject a field that they do not know as well.
    let default = Options::default().request_capture_queue_max_bytes;
    if options.request_capture_queue_max_bytes == default {
        stored
            .as_object_mut()
            .unwrap()
            .remove("request_capture_queue_max_bytes");
    }
    let mut args = vec![
        format!("{PREFIX}{id}").into(),
        stored.to_string().into(),
        updated.clone().into(),
    ];
    let sql = if let Some(revision) = revision {
        args.push(revision.into());
        "UPDATE system_settings SET value=$2, updated_at=$3 WHERE key=$1 AND updated_at=$4"
    } else {
        "INSERT INTO system_settings (key,value,updated_at) VALUES ($1,$2,$3) ON CONFLICT (key) DO NOTHING"
    };
    let guard = db.write().await;
    let rows = guard
        .execute_raw(db.stmt(sql, args))
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    if rows != 1 {
        return Err("runtime_settings_changed".into());
    }
    Ok(updated)
}

fn first_install() -> Result<Options, String> {
    // Import legacy deployments exactly once. An empty CIDR list disables trust.
    let mut values = Options::default().value();
    for (key, v) in values.as_object_mut().unwrap() {
        let var = if key == "log_filter" {
            "RUST_LOG".into()
        } else {
            format!("MONOIZE_{}", key.to_uppercase())
        };
        let Some(raw) = std::env::var_os(&var) else {
            continue;
        };
        let raw = raw
            .into_string()
            .map_err(|_| format!("Invalid Unicode in {var}"))?;
        let raw = raw.trim();
        if raw.is_empty() && key != "trusted_proxy_cidrs" {
            continue;
        }
        *v = if key.ends_with("_bytes") {
            Value::from(crate::resources::parse_size(raw)?)
        } else if v.is_number() {
            Value::from(
                raw.parse::<usize>()
                    .map_err(|_| format!("Invalid number in {var}"))?,
            )
        } else {
            Value::String(raw.into())
        };
    }
    serde_json::from_value(values).map_err(|e| e.to_string())
}

/// The name of this node, and its settings if the database has them.
async fn find_profile(
    db: &DbPool,
    listen: &str,
) -> Result<(String, Option<(Options, String)>), String> {
    if db.is_sqlite() {
        return Ok(("local".into(), read(db, "local").await?));
    }
    let id = host_id(listen);
    if let Some(row) = read(db, &id).await? {
        return Ok((id, Some(row)));
    }
    let defaults = first_install()?;
    let replica = defaults.node_role == "replica";
    let fits = |options: &Options| !replica || options.node_role == "replica";
    let remembered = tokio::fs::read_to_string(ID_FILE).await;
    let remembered = remembered.unwrap_or_default();
    let remembered = remembered.trim();
    if !remembered.is_empty()
        && let Some(row) = read(db, remembered).await?
        && fits(&row.0)
    {
        return Ok((remembered.to_owned(), Some(row)));
    }
    // A site from before the file. Only a primary that ran here can own the single profile: a new
    // machine that lacks its role must not become a second primary.
    if !replica
        && tokio::fs::try_exists(&defaults.request_log_spool_dir)
            .await
            .unwrap_or(false)
        && let [only] = &list(db).await?[..]
        && let Some(row) = read(db, only).await?
        && row.0.node_role != "replica"
    {
        return Ok((only.clone(), Some(row)));
    }
    Ok((id, None))
}

fn remember(id: &str) {
    let path = std::path::Path::new(ID_FILE);
    if std::fs::read_to_string(path).is_ok_and(|known| known.trim() == id) {
        return;
    }
    let written = std::fs::create_dir_all(path.parent().expect("a file in the data directory"))
        .and_then(|()| std::fs::write(path, id));
    if let Err(error) = written {
        tracing::warn!(%error, path = ID_FILE, "cannot save the node name; with another hostname this node will not find its settings");
    }
}

// Determine the role before running migrations. A read-only replica must never
// create tables or persist its own settings.
pub(crate) async fn bootstrap(
    db: &DbPool,
    runtime: &mut RuntimeConfig,
) -> Result<Option<Options>, String> {
    let initialized = SchemaManager::new(db.read())
        .has_table("system_settings")
        .await
        .map_err(|e| e.to_string())?;
    let (key, row) = if initialized {
        find_profile(db, &runtime.listen).await?
    } else if db.is_sqlite() {
        ("local".into(), None)
    } else {
        (host_id(&runtime.listen), None)
    };
    let initial = row.is_none();
    let options = match row {
        Some((o, _)) => o,
        None => first_install()?,
    };
    if initial
        && db.is_postgres()
        && !options.node()?.is_replica()
        && initialized
        && !list(db).await?.is_empty()
    {
        return Err(format!(
            "No runtime profile for {key}. Configure this node on the primary before starting it."
        ));
    }
    options.validate(&runtime.database_dsn)?;
    runtime.metrics_path = options.metrics_path.clone();
    runtime.node = options.node()?;
    runtime.node_id.clone_from(&key);
    if db.is_postgres() {
        remember(&key);
    }
    tracing::info!(node=%key, initial, "loaded node settings");
    let seed = (initial && !runtime.node.is_replica()).then(|| options.clone());
    if initial && runtime.node.is_replica() {
        tracing::warn!(node=%key,"Legacy replica settings are read-only. Save this node profile on the primary.");
    }
    publish(options);
    Ok(seed)
}

pub(crate) async fn seed(
    db: &DbPool,
    runtime: &RuntimeConfig,
    options: Options,
) -> Result<(), String> {
    write(db, &runtime.node_id, &options, None).await?;
    Ok(())
}

pub(crate) fn poll(db: DbPool, runtime: Arc<RuntimeConfig>) {
    let id = runtime.node_id.clone();
    tokio::spawn(async move {
        let mut updates = subscribe();
        loop {
            let delay =
                std::time::Duration::from_secs(current().config_poll_interval_seconds as u64);
            tokio::select! {
                _ = updates.changed()=>continue,
                _ = tokio::time::sleep(delay)=>{}
            }
            let previous = current();
            match read(&db, &id).await {
                Ok(Some((next, _))) if next != *previous => {
                    if let Err(e) = next.validate(&runtime.database_dsn) {
                        tracing::warn!(error=%e,"ignored invalid runtime settings");
                    } else if let Err(error) = api::check_directories(&previous, &next).await {
                        tracing::warn!(%error, "ignored invalid runtime directories");
                    } else {
                        CURRENT.send_if_modified(|active| {
                            if !Arc::ptr_eq(active, &previous) {
                                return false;
                            }
                            *active = Arc::new(next);
                            true
                        });
                    }
                }
                Err(e) => tracing::warn!(error=%e,"cannot read node settings"),
                _ => {}
            }
        }
    });
}
