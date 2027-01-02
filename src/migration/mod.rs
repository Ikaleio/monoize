mod columns;
use sea_orm_migration::prelude::*;
use std::collections::BTreeSet;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20250101_000001_create_tables::Migration),
            Box::new(m20260229_000002_pg_request_logs_native_shadow::Migration),
            Box::new(m20260307_000003_drop_pg_request_logs_shadow::Migration),
            Box::new(m20260314_000004_request_log_retention_indexes::Migration),
            Box::new(m20260322_000005_retry_breaker_refactor::Migration),
            Box::new(m20260322_000006_provider_retry_interval_and_breaker_toggle::Migration),
            Box::new(m20260323_000007_channel_group_system::Migration),
            Box::new(m20260326_000008_provider_extra_fields_whitelist::Migration),
            Box::new(m20260326_000009_move_groups_to_providers::Migration),
            Box::new(m20260327_000010_api_key_model_redirects::Migration),
            Box::new(m20260328_000011_api_key_sub_account_billing::Migration),
            Box::new(m20260402_000012_provider_strip_cross_protocol_nested_extra::Migration),
            Box::new(m20260403_000013_drop_orphan_channel_override_columns::Migration),
            Box::new(m20260404_000014_api_key_reasoning_envelope_switch::Migration),
            Box::new(m20260501_000015_api_key_request_capture_switch::Migration),
            Box::new(m20260509_000016_api_key_request_capture_mode::Migration),
            Box::new(m20260618_000017_channel_model_affinity_schema::Migration),
            Box::new(m20260619_000018_request_log_visible_tps::Migration),
            Box::new(m20260619_000019_billing_rate_records::Migration),
            Box::new(m20260619_000020_default_pricing_profile::Migration),
            Box::new(m20260620_000021_pricing_profile_pattern_defaults::Migration),
            Box::new(m20260718_000022_move_models_to_channels::Migration),
            Box::new(m20260718_000023_channel_model_multiplier_float8::Migration),
            Box::new(m20260729_000024_channel_affinity_overrides::Migration),
            Box::new(m20260809_000025_storage_ledger_integrity::Migration),
            Box::new(m20260809_000026_exact_multiplier_text::Migration),
            Box::new(m20260809_000027_request_log_legacy_time_index::Migration),
            Box::new(m20260809_000028_channel_model_name_index::Migration),
            Box::new(m20260809_000029_sessions_expires_at_index::Migration),
            Box::new(m20260809_000030_normalize_billing_json_nulls::Migration),
            Box::new(m20260809_000031_request_logs_without_user_fk::Migration),
            Box::new(m20260823_000032_billing_plan_subscriptions::Migration),
            Box::new(m20260823_000033_billing_ledger_delta_dedupe::Migration),
            Box::new(m20260823_000034_channel_egress_proxy::Migration),
            Box::new(m20260823_000035_channel_extra_headers::Migration),
            Box::new(m20260823_000036_channel_session_affinity_auto::Migration),
            Box::new(m20260823_000037_billing_plan_cron_schedule::Migration),
            Box::new(m20260824_000038_request_log_session_affinity::Migration),
            Box::new(m20260824_000039_api_keys_plaintext_only::Migration),
            Box::new(m20260824_000040_drop_request_log_visible_tps::Migration),
            Box::new(m20260824_000041_request_capture_records::Migration),
            Box::new(m20260825_000042_groups_registry::Migration),
            Box::new(m20260825_000043_channel_allow_missing_usage::Migration),
            Box::new(m20260825_000044_request_capture_retention::Migration),
            Box::new(m20260825_000045_custom_transforms::Migration),
            Box::new(m20260826_000046_channel_allow_unpriced_server_tools::Migration),
            Box::new(m20260826_000047_request_logs_pending_status_index::Migration),
            Box::new(m20260826_000048_model_prices::Migration),
            Box::new(m20260901_000049_model_prices_cutover::Migration),
            Box::new(m20260910_000050_recharge_system::Migration),
            Box::new(m20260911_000051_billing_plan_sliding_windows::Migration),
            Box::new(m20260912_000052_billing_plan_subscription_revocation::Migration),
            Box::new(m20260913_000053_billing_plan_admin_grants::Migration),
            Box::new(m20260914_000054_channel_websocket_supported::Migration),
            Box::new(m20260924_000055_request_log_upstream_response_model::Migration),
            Box::new(m20260930_000056_billing_plan_usage_cumulative::Migration),
            Box::new(m20261009_000057_system_one_channel_type::Migration),
            Box::new(m20261030_000058_drop_dead_settings::Migration),
            Box::new(m20261031_000059_channel_chat_dialect::Migration),
            Box::new(m20261101_000060_request_log_page_indexes::Migration),
            Box::new(m20261118_000061_cache_write_prices::Migration),
            Box::new(m20261119_000062_channel_health_three_state::Migration),
            Box::new(m20261206_000063_model_capability_rules::Migration),
            Box::new(m20261206_000064_channel_dialect_capabilities::Migration),
            Box::new(m20261207_000065_channel_model_overrides::Migration),
            Box::new(m20261214_000066_announcements::Migration),
            Box::new(m20261216_000067_request_log_sessions::Migration),
            Box::new(m20261217_000068_channel_responses::Migration),
            Box::new(m20261217_000069_log_search::Migration),
            Box::new(m20261217_000070_log_short_terms::Migration),
            Box::new(m20261217_000071_two_factor::Migration),
            Box::new(m20261217_000072_passkeys::Migration),
            Box::new(m20261218_000073_hot_path_indexes::Migration),
            Box::new(m20261218_000074_retire_model_registry::Migration),
            Box::new(m20261219_000075_api_key_responses_ws_mode::Migration),
            Box::new(m20261219_000076_unified_group_access_and_multiplier_cleanup::Migration),
            Box::new(m20261220_000077_request_log_upstream_dispatch::Migration),
            Box::new(m20261220_000078_request_log_ttft::Migration),
            Box::new(m20261220_000079_typed_media_wire_capabilities::Migration),
            Box::new(m20261221_000080_auto_prefix_budget::Migration),
            Box::new(m20261224_000081_provider_forwarding::Migration),
            Box::new(m20261225_000082_price_sheets::Migration),
            Box::new(m20261225_000083_forwarding_from_whitelist::Migration),
            Box::new(m20261227_000084_channel_ip_version::Migration),
            Box::new(m20261227_000085_request_capture_files::Migration),
            Box::new(m20261230_000086_recharge_queries::Migration),
            Box::new(m20261230_000088_request_log_arrived_at_once::Migration),
            Box::new(m20261230_000089_access_tokens::Migration),
            Box::new(m20261230_000090_codes::Migration),
            Box::new(m20261230_000091_email::Migration),
            Box::new(m20261231_000092_auto_groups::Migration),
            Box::new(m20270103_000093_site_public_origin::Migration),
            Box::new(m20270103_000094_user_identities::Migration),
        ]
    }
}

#[derive(Debug, PartialEq, Eq)]
enum StartupMigrationDecision {
    RunEmbedded,
    FullyApplied,
    AcceptNewerApplied {
        newest_embedded: String,
        newer_applied: Vec<String>,
    },
}

fn startup_migration_decision(
    embedded: &[String],
    applied: &[String],
) -> Result<StartupMigrationDecision, DbErr> {
    if embedded.is_empty() {
        return Err(DbErr::Custom(
            "embedded migration list must not be empty".to_string(),
        ));
    }
    for versions in embedded.windows(2) {
        if versions[0] >= versions[1] {
            return Err(DbErr::Custom(format!(
                "embedded migration versions must be strictly ordered: '{}' is not before '{}'",
                versions[0], versions[1]
            )));
        }
    }

    let embedded_set = embedded.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let applied_set = applied.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let newer_applied = applied_set
        .difference(&embedded_set)
        .map(|version| (*version).to_string())
        .collect::<Vec<_>>();
    if newer_applied.is_empty() {
        let missing_embedded = embedded_set.difference(&applied_set).count();
        if missing_embedded == 0 {
            return Ok(StartupMigrationDecision::FullyApplied);
        }
        return Ok(StartupMigrationDecision::RunEmbedded);
    }

    let missing_embedded = embedded_set
        .difference(&applied_set)
        .map(|version| (*version).to_string())
        .collect::<Vec<_>>();
    let newest_embedded = embedded
        .last()
        .expect("non-empty embedded migration list")
        .clone();
    let non_later_applied = newer_applied
        .iter()
        .filter(|version| version.as_str() <= newest_embedded.as_str())
        .cloned()
        .collect::<Vec<_>>();

    if !missing_embedded.is_empty() || !non_later_applied.is_empty() {
        return Err(DbErr::Custom(format!(
            "database migration history is incompatible with this binary: missing embedded versions [{}]; non-embedded versions not later than '{}' [{}]",
            missing_embedded.join(", "),
            newest_embedded,
            non_later_applied.join(", ")
        )));
    }

    Ok(StartupMigrationDecision::AcceptNewerApplied {
        newest_embedded,
        newer_applied,
    })
}

/// PRP10 (`primary-replica-deployment.spec.md`): read-only schema currency check for
/// replicas. Returns Err only when embedded migrations are still pending (the database
/// must first be migrated by the primary); never writes.
pub async fn verify_schema_current(db: &sea_orm::DatabaseConnection) -> Result<(), DbErr> {
    use sea_orm::EntityTrait;
    let embedded = Migrator::migrations()
        .into_iter()
        .map(|migration| migration.name().to_string())
        .collect::<Vec<_>>();
    // get_migration_models installs the tracking table even for a read.
    // Read the raw versions to also allow a strictly newer primary schema.
    if !SchemaManager::new(db).has_table("seaql_migrations").await? {
        return Err(DbErr::Custom("replica_schema_pending".to_owned()));
    }
    let applied = sea_orm_migration::seaql_migrations::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .map(|migration| migration.version)
        .collect::<Vec<_>>();
    match startup_migration_decision(&embedded, &applied)? {
        StartupMigrationDecision::RunEmbedded => {
            Err(DbErr::Custom("replica_schema_pending".to_string()))
        }
        StartupMigrationDecision::FullyApplied => Ok(()),
        StartupMigrationDecision::AcceptNewerApplied {
            newest_embedded,
            newer_applied,
        } => {
            tracing::warn!(
                newest_embedded_version = %newest_embedded,
                newer_applied_versions = ?newer_applied,
                "replica accepting strictly newer applied migrations (rollback binary)"
            );
            Ok(())
        }
    }
}

pub async fn run_startup_migrations(db: &sea_orm::DatabaseConnection) -> Result<(), DbErr> {
    let embedded = Migrator::migrations()
        .into_iter()
        .map(|migration| migration.name().to_string())
        .collect::<Vec<_>>();
    let applied = Migrator::get_migration_models(db)
        .await?
        .into_iter()
        .map(|migration| migration.version)
        .collect::<Vec<_>>();

    match startup_migration_decision(&embedded, &applied)? {
        StartupMigrationDecision::RunEmbedded | StartupMigrationDecision::FullyApplied => {
            Migrator::up(db, None).await
        }
        StartupMigrationDecision::AcceptNewerApplied {
            newest_embedded,
            newer_applied,
        } => {
            tracing::warn!(
                newest_embedded_version = %newest_embedded,
                newer_applied_versions = ?newer_applied,
                "skipping startup migration because the database contains only strictly newer applied migrations"
            );
            Ok(())
        }
    }
}

mod m20250101_000001_create_tables;
mod m20260229_000002_pg_request_logs_native_shadow;
mod m20260307_000003_drop_pg_request_logs_shadow;
mod m20260314_000004_request_log_retention_indexes;
mod m20260322_000005_retry_breaker_refactor;
mod m20260322_000006_provider_retry_interval_and_breaker_toggle;
mod m20260323_000007_channel_group_system;
mod m20260326_000008_provider_extra_fields_whitelist;
mod m20260326_000009_move_groups_to_providers;
mod m20260327_000010_api_key_model_redirects;
mod m20260328_000011_api_key_sub_account_billing;
mod m20260402_000012_provider_strip_cross_protocol_nested_extra;
mod m20260403_000013_drop_orphan_channel_override_columns;
mod m20260404_000014_api_key_reasoning_envelope_switch;
mod m20260501_000015_api_key_request_capture_switch;
mod m20260509_000016_api_key_request_capture_mode;
mod m20260618_000017_channel_model_affinity_schema;
mod m20260619_000018_request_log_visible_tps;
mod m20260619_000019_billing_rate_records;
mod m20260619_000020_default_pricing_profile;
mod m20260620_000021_pricing_profile_pattern_defaults;
mod m20260718_000022_move_models_to_channels;
mod m20260718_000023_channel_model_multiplier_float8;
mod m20260729_000024_channel_affinity_overrides;
mod m20260809_000025_storage_ledger_integrity;
mod m20260809_000026_exact_multiplier_text;
mod m20260809_000027_request_log_legacy_time_index;
mod m20260809_000028_channel_model_name_index;
mod m20260809_000029_sessions_expires_at_index;
mod m20260809_000030_normalize_billing_json_nulls;
mod m20260809_000031_request_logs_without_user_fk;
mod m20260823_000032_billing_plan_subscriptions;
mod m20260823_000033_billing_ledger_delta_dedupe;
mod m20260823_000034_channel_egress_proxy;
mod m20260823_000035_channel_extra_headers;
mod m20260823_000036_channel_session_affinity_auto;
mod m20260823_000037_billing_plan_cron_schedule;
mod m20260824_000038_request_log_session_affinity;
mod m20260824_000039_api_keys_plaintext_only;
mod m20260824_000040_drop_request_log_visible_tps;
mod m20260824_000041_request_capture_records;
mod m20260825_000042_groups_registry;
mod m20260825_000043_channel_allow_missing_usage;
mod m20260825_000044_request_capture_retention;
mod m20260825_000045_custom_transforms;
mod m20260826_000046_channel_allow_unpriced_server_tools;
mod m20260826_000047_request_logs_pending_status_index;
mod m20260826_000048_model_prices;
mod m20260901_000049_model_prices_cutover;
mod m20260910_000050_recharge_system;
mod m20260911_000051_billing_plan_sliding_windows;
mod m20260912_000052_billing_plan_subscription_revocation;
mod m20260913_000053_billing_plan_admin_grants;
mod m20260914_000054_channel_websocket_supported;
mod m20260924_000055_request_log_upstream_response_model;
mod m20260930_000056_billing_plan_usage_cumulative;
mod m20261009_000057_system_one_channel_type;
mod m20261030_000058_drop_dead_settings;
mod m20261031_000059_channel_chat_dialect;
mod m20261101_000060_request_log_page_indexes;
mod m20261118_000061_cache_write_prices;
mod m20261119_000062_channel_health_three_state;
mod m20261206_000063_model_capability_rules;
mod m20261206_000064_channel_dialect_capabilities;
mod m20261207_000065_channel_model_overrides;
mod m20261214_000066_announcements;
mod m20261216_000067_request_log_sessions;
mod m20261217_000068_channel_responses;
mod m20261217_000069_log_search;
mod m20261217_000070_log_short_terms;
mod m20261217_000071_two_factor;
mod m20261217_000072_passkeys;
mod m20261218_000073_hot_path_indexes;
mod m20261218_000074_retire_model_registry;
mod m20261219_000075_api_key_responses_ws_mode;
mod m20261219_000076_unified_group_access_and_multiplier_cleanup;
mod m20261220_000077_request_log_upstream_dispatch;
mod m20261220_000078_request_log_ttft;
mod m20261220_000079_typed_media_wire_capabilities;
mod m20261221_000080_auto_prefix_budget;
mod m20261224_000081_provider_forwarding;
mod m20261225_000082_price_sheets;
mod m20261225_000083_forwarding_from_whitelist;
mod m20261227_000084_channel_ip_version;
mod m20261227_000085_request_capture_files;
mod m20261230_000086_recharge_queries;
mod m20261230_000088_request_log_arrived_at_once;
mod m20261230_000089_access_tokens;
mod m20261230_000090_codes;
mod m20261230_000091_email;
mod m20261231_000092_auto_groups;
mod m20270103_000093_site_public_origin;
mod m20270103_000094_user_identities;
