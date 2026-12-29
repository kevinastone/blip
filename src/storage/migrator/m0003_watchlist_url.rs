use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Watchlists::Table)
                    .drop_column(Watchlists::SiteUrl)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Watchlists::Table)
                    .rename_column(Watchlists::FeedUrl, Watchlists::Url)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Watchlists::Table)
                    .rename_column(Watchlists::Url, Watchlists::FeedUrl)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Watchlists::Table)
                    .add_column(ColumnDef::new(Watchlists::SiteUrl).string().null())
                    .to_owned(),
            )
            .await?;

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Watchlists {
    Table,
    FeedUrl,
    Url,
    SiteUrl,
}
