use crate::db::DbPool;
use monoize_core::media::MediaPolicy;
use monoize_core::transforms::legacy::lower_legacy_transform_rules;
use monoize_core::urp::{
    capabilities::ScopedCapabilityOverride, compat::wire::DownstreamWireOptions,
};
use sea_orm::{ConnectionTrait, QueryResult};
use serde::de::DeserializeOwned;

pub(crate) fn encode_policy_columns(
    media: &MediaPolicy,
    wire: &DownstreamWireOptions,
    caps: &[ScopedCapabilityOverride],
) -> Result<[sea_orm::Value; 3], String> {
    Ok([
        serde_json::to_string(media)
            .map_err(|e| e.to_string())?
            .into(),
        serde_json::to_string(wire)
            .map_err(|e| e.to_string())?
            .into(),
        serde_json::to_string(caps)
            .map_err(|e| e.to_string())?
            .into(),
    ])
}

pub(crate) fn policy_column<T: DeserializeOwned>(
    row: &QueryResult,
    name: &str,
) -> Result<T, String> {
    let raw: String = row
        .try_get("", name)
        .map_err(|e| format!("invalid persisted {name}: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid persisted {name}: {e}"))
}

fn migrate_row(row: &QueryResult) -> Result<Option<[String; 4]>, String> {
    let mut rules = policy_column(row, "transforms")?;
    let mut media = policy_column(row, "media_policy_json")?;
    let mut wire = policy_column(row, "downstream_wire_json")?;
    let mut caps = policy_column(row, "capability_overrides_json")?;
    if !lower_legacy_transform_rules(&mut rules, &mut media, &mut wire, &mut caps)? {
        return Ok(None);
    }
    Ok(Some([
        serde_json::to_string(&rules).map_err(|e| e.to_string())?,
        serde_json::to_string(&media).map_err(|e| e.to_string())?,
        serde_json::to_string(&wire).map_err(|e| e.to_string())?,
        serde_json::to_string(&caps).map_err(|e| e.to_string())?,
    ]))
}

/// Both stores run this before serving reads, when their caches are still empty.
pub(crate) async fn migrate_transform_rows(
    db: &DbPool,
    table: &'static str,
    marker: &str,
    obsolete: &str,
) -> Result<(), String> {
    // Five bindings per row fit the older SQLite limit of 999.
    const BATCH: usize = 199;
    if db
        .read()
        .query_one_raw(db.stmt(
            "SELECT 1 FROM system_settings WHERE key = $1 AND value = 'complete'",
            vec![marker.into()],
        ))
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Ok(());
    }
    let lock = if db.is_postgres() { " FOR UPDATE" } else { "" };
    let query = format!(
        "SELECT id, transforms, media_policy_json, downstream_wire_json, capability_overrides_json
         FROM {table} WHERE transforms <> '[]' AND id > $1 ORDER BY id LIMIT {BATCH}{lock}"
    );
    let mut cursor = String::new();
    loop {
        let tx = db.begin_write().await.map_err(|e| e.to_string())?;
        let rows = tx
            .query_all_raw(db.stmt(&query, vec![cursor.into()]))
            .await
            .map_err(|e| e.to_string())?;
        let has_more = rows.len() == BATCH;
        let mut values: Vec<sea_orm::Value> = Vec::new();
        let mut bindings = Vec::new();
        cursor = String::new();
        for row in rows {
            cursor = row.try_get("", "id").map_err(|e| e.to_string())?;
            let columns = match migrate_row(&row) {
                Ok(Some(columns)) => columns,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(table, id = %cursor, %error, "skipping invalid transform policies during migration");
                    continue;
                }
            };
            let i = values.len();
            bindings.push(format!(
                "(${}, ${}, ${}, ${}, ${})",
                i + 1,
                i + 2,
                i + 3,
                i + 4,
                i + 5
            ));
            values.push(cursor.clone().into());
            values.extend(columns.map(sea_orm::Value::from));
        }
        if !bindings.is_empty() {
            let sql = format!(
                "WITH updates(id, rules, media, wire, caps) AS (VALUES {})
                 UPDATE {table} SET transforms = u.rules, media_policy_json = u.media,
                     downstream_wire_json = u.wire, capability_overrides_json = u.caps
                 FROM updates u WHERE {table}.id = u.id",
                bindings.join(", ")
            );
            tx.execute_raw(db.stmt(&sql, values))
                .await
                .map_err(|e| e.to_string())?;
        }
        tx.commit().await.map_err(|e| e.to_string())?;
        if !has_more {
            break;
        }
    }
    db.finish_transform_migration(marker, obsolete).await
}
