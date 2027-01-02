use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE system_settings SET key = 'site_public_origin'
                 WHERE key = 'recharge_public_origin'
                 AND NOT EXISTS (SELECT 1 FROM system_settings WHERE key = 'site_public_origin')",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE system_settings SET key = 'recharge_public_origin'
                 WHERE key = 'site_public_origin'
                 AND NOT EXISTS (SELECT 1 FROM system_settings WHERE key = 'recharge_public_origin')",
            )
            .await?;
        Ok(())
    }
}
