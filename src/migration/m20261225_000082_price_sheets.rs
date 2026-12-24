use crate::price_sheet::{self, Flat};
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, DbBackend, QueryResult, Statement, TransactionTrait,
};
use sea_orm_migration::prelude::*;
use serde_json::{Map, Value, json};

#[derive(DeriveMigrationName)]
pub struct Migration;

// `price_sheets` replaces `model_prices`, which had a form of its own for flat prices, for tiers and
// for the prices of models.dev. The old table stays although nothing reads it: a deployment that
// fails puts the previous binary back without undoing this migration, and that one needs it.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let tx = manager.get_connection().begin().await?;
        create(&tx, backend).await?;
        let rows = tx
            .query_all_raw(Statement::from_string(
                backend,
                "SELECT * FROM model_prices ORDER BY model_id",
            ))
            .await?;
        for row in &rows {
            copy(&tx, backend, row).await?;
        }
        tx.commit().await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let drop = "DROP TABLE price_sheets".to_owned();
        let drop = Statement::from_string(manager.get_database_backend(), drop);
        manager.get_connection().execute_raw(drop).await?;
        Ok(())
    }
}

async fn create(tx: &DatabaseTransaction, backend: DbBackend) -> Result<(), DbErr> {
    let sql = "CREATE TABLE price_sheets (\
        model_id TEXT NOT NULL PRIMARY KEY, \
        official TEXT NULL, \
        source TEXT NULL, \
        origin TEXT NOT NULL DEFAULT '{}', \
        retired INTEGER NOT NULL DEFAULT 0, \
        custom TEXT NULL, \
        basis TEXT NULL, \
        enabled INTEGER NOT NULL DEFAULT 1, \
        updated_at TEXT NOT NULL)";
    tx.execute_raw(Statement::from_string(backend, sql)).await?;
    Ok(())
}

async fn copy(
    tx: &DatabaseTransaction,
    backend: DbBackend,
    row: &QueryResult,
) -> Result<(), DbErr> {
    let model_id: String = row.try_get("", "model_id")?;
    let Some(sheet) = sheet_of(row)? else {
        // Such a row had no complete price, and the model counted as unpriced.
        tracing::warn!(model_id, "left an incomplete model price behind");
        return Ok(());
    };
    let source: String = row.try_get("", "source")?;
    let locked: Vec<String> = parse(&row.try_get::<String>("", "locked_fields")?)?;
    let mut origin: Value = parse(&row.try_get::<String>("", "raw_json")?)?;
    let retired = origin["retired_by_catalog"] == true;
    if let Some(origin) = origin.as_object_mut() {
        origin.remove("retired_by_catalog");
    }
    let enabled = row.try_get::<i32>("", "enabled")? != 0;
    let updated_at: String = row.try_get("", "updated_at")?;
    let sheet = sheet.to_string();
    // A lock on any price means that an operator changed it.
    let is_custom = source == "manual" || locked.iter().any(|field| field != "enabled");
    let values: [sea_orm::Value; 8] = if is_custom {
        [
            model_id.into(),
            None::<String>.into(),
            None::<String>.into(),
            "{}".into(),
            0.into(),
            Some(sheet).into(),
            i32::from(enabled).into(),
            updated_at.into(),
        ]
    } else {
        [
            model_id.into(),
            Some(sheet).into(),
            Some(source).into(),
            origin.to_string().into(),
            i32::from(retired).into(),
            None::<String>.into(),
            // The old sync disabled a model that its source no longer listed.
            i32::from(enabled || retired).into(),
            updated_at.into(),
        ]
    };
    tx.execute_raw(Statement::from_sql_and_values(
        backend,
        "INSERT INTO price_sheets \
         (model_id, official, source, origin, retired, custom, enabled, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        values,
    ))
    .await?;
    Ok(())
}

fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, DbErr> {
    serde_json::from_str(raw).map_err(|error| DbErr::Custom(error.to_string()))
}

fn sheet_of(row: &QueryResult) -> Result<Option<Value>, DbErr> {
    let expr: Option<String> = row.try_get("", "billing_expr")?;
    let expr: Option<Value> = expr.as_deref().map(parse).transpose()?;
    let mode: String = row.try_get("", "billing_mode")?;
    Ok(match mode.as_str() {
        "per_request" => {
            let price: Option<String> = row.try_get("", "per_request_usd")?;
            price.map(|price| json!({ price_sheet::PER_REQUEST: price }))
        }
        "tiered_expr" => expr.as_ref().and_then(tiered),
        "catalog" => expr,
        _ => {
            let mut prices = Map::new();
            for field in FIELDS {
                if let Some(price) = row.try_get::<Option<String>>("", field)? {
                    prices.insert(field.to_owned(), Value::String(price));
                }
            }
            flat(&Value::Object(prices)).map(Flat::sheet)
        }
    })
}

const FIELDS: [&str; 8] = [
    "input_usd_per_1m",
    "output_usd_per_1m",
    "reasoning_usd_per_1m",
    "cache_read_usd_per_1m",
    "cache_write_usd_per_1m",
    "cache_write_30m_usd_per_1m",
    "cache_write_1h_usd_per_1m",
    "cache_write_12h_usd_per_1m",
];

fn flat(prices: &Value) -> Option<Flat> {
    let [
        input,
        output,
        reasoning,
        read,
        write,
        write_30m,
        write_1h,
        write_12h,
    ] = FIELDS.map(|field| prices[field].as_str().map(str::to_owned));
    Some(Flat {
        input: input?,
        output,
        reasoning,
        cache_read: read,
        cache_write: write,
        cache_write_30m: write_30m,
        cache_write_1h: write_1h,
        cache_write_12h: write_12h,
    })
}

/// The first tier becomes the base, and each further one an override above the bound of the tier
/// before it. The tables of the service tiers follow, so that they win.
fn tiered(expr: &Value) -> Option<Value> {
    let mut rules = tiers(&expr["tiers"], &Map::new())?.into_iter();
    let (_, input, output) = rules.next()?;
    let mut rest: Vec<_> = rules.collect();
    for (name, table) in expr["service_tiers"].as_object().into_iter().flatten() {
        let tier = Map::from_iter([("service_tier".to_owned(), json!({ "equals": name }))]);
        rest.extend(tiers(&table["tiers"], &tier)?);
    }
    let mut sheet = json!({ "text": { "input": input, "output": output } });
    if !rest.is_empty() {
        let mut overrides = (Vec::new(), Vec::new());
        for (when, mut input, mut output) in rest {
            input["when"] = Value::Object(when.clone());
            output["when"] = Value::Object(when);
            overrides.0.push(input);
            overrides.1.push(output);
        }
        sheet["text"]["input"]["overrides"] = Value::Array(overrides.0);
        sheet["text"]["output"]["overrides"] = Value::Array(overrides.1);
    }
    let regions = expr["geo_multipliers"].as_object().into_iter().flatten();
    let regions: Vec<_> = regions
        .map(|(region, factor)| json!({ "when": { "region": { "equals": region } }, "factor": factor }))
        .collect();
    if !regions.is_empty() {
        sheet["multipliers"] = Value::Array(regions);
    }
    Some(sheet)
}

type Rule = (Map<String, Value>, Value, Value);

fn tiers(table: &Value, condition: &Map<String, Value>) -> Option<Vec<Rule>> {
    let mut bound = None;
    let mut rules = Vec::new();
    for tier in table.as_array()? {
        let mut when = condition.clone();
        if let Some(bound) = bound {
            when.insert("context".to_owned(), json!({ "gt": bound }));
        }
        bound = tier["when_input_tokens_lte"].as_u64();
        let (input, output) = flat(tier)?.filled().sides();
        rules.push((when, input, output));
    }
    Some(rules)
}
