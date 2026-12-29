use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Entries::Table)
                    .add_column(ColumnDef::new(Entries::SummaryFormat).string().null())
                    .to_owned(),
            )
            .await?;

        let backfill = Query::update()
            .table(Entries::Table)
            .value(Entries::SummaryFormat, "html")
            .and_where(Expr::col(Entries::Summary).is_not_null())
            .and_where(Expr::col(Entries::SummaryFormat).is_null())
            .to_owned();
        manager.exec_stmt(backfill).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Entries::Table)
                    .drop_column(Entries::SummaryFormat)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Entries {
    Table,
    Summary,
    SummaryFormat,
}
