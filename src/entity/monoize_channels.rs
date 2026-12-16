use sea_orm::DeriveRelation;
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "monoize_channels")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_type = "Text")]
    pub id: String,
    #[sea_orm(column_type = "Text")]
    pub provider_id: String,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub provider_type: String,
    #[sea_orm(column_type = "Text")]
    pub base_url: String,
    #[sea_orm(column_type = "Text")]
    pub api_key: String,
    pub weight: i32,
    pub enabled: i32,
    pub passive_failure_count_threshold_override: Option<i32>,
    pub passive_cooldown_seconds_override: Option<i32>,
    pub passive_window_seconds_override: Option<i32>,
    pub passive_rate_limit_cooldown_seconds_override: Option<i32>,
    pub honor_rate_limit_override: Option<i32>,
    pub active_probe_interval_seconds_override: Option<i32>,
    pub active_probe_success_threshold_override: Option<i32>,
    #[sea_orm(column_type = "Text")]
    pub active_probe_model_override: Option<String>,
    pub active_probe_stream_override: Option<i32>,
    pub affinity_enabled_override: Option<i32>,
    pub affinity_idle_ttl_seconds_override: Option<i32>,
    #[sea_orm(column_type = "Text")]
    pub affinity_failback_mode_override: Option<String>,
    pub affinity_failback_delay_seconds_override: Option<i32>,
    #[sea_orm(column_type = "Text")]
    pub responses_json: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub model_overrides_json: String,
    #[sea_orm(column_type = "Text")]
    pub created_at: String,
    #[sea_orm(column_type = "Text")]
    pub updated_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::monoize_providers::Entity",
        from = "Column::ProviderId",
        to = "super::monoize_providers::Column::Id",
        on_delete = "Cascade"
    )]
    MonoizeProviders,
}

impl sea_orm::ActiveModelBehavior for ActiveModel {}
