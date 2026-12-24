use sea_orm::DeriveRelation;
use sea_orm::entity::prelude::*;

/// The prices of one model, see [`ModelPriceRecord`](crate::model_price_store::ModelPriceRecord).
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "price_sheets")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_type = "Text")]
    pub model_id: String,
    #[sea_orm(column_type = "Text")]
    pub official: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub source: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub origin: String,
    pub retired: i32,
    #[sea_orm(column_type = "Text")]
    pub custom: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub basis: Option<String>,
    pub enabled: i32,
    #[sea_orm(column_type = "Text")]
    pub updated_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl sea_orm::ActiveModelBehavior for ActiveModel {}
