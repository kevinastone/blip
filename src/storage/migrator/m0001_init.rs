use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Pure structural schema without policy/config `.default(...)` values baked into SQL DDL.
/// All defaults (such as polling intervals, retention windows, and initial states) are
/// controlled declaratively in application configuration.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Watchlists::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Watchlists::Id)
                            .big_integer()
                            .not_null()
                            .auto_increment()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Watchlists::Title).string().not_null())
                    .col(
                        ColumnDef::new(Watchlists::FeedUrl)
                            .string()
                            .not_null()
                            .unique_key(),
                    )
                    .col(ColumnDef::new(Watchlists::SiteUrl).string().null())
                    .col(ColumnDef::new(Watchlists::Tag).string().null())
                    .col(
                        ColumnDef::new(Watchlists::PollIntervalSecs)
                            .integer()
                            .null(),
                    )
                    .col(ColumnDef::new(Watchlists::Enabled).boolean().not_null())
                    .col(
                        ColumnDef::new(Watchlists::ManagedByConfig)
                            .boolean()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Watchlists::Etag).string().null())
                    .col(ColumnDef::new(Watchlists::LastModified).string().null())
                    .col(
                        ColumnDef::new(Watchlists::LastPolledAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .col(
                        ColumnDef::new(Watchlists::NextPollAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Watchlists::LastError).text().null())
                    .col(
                        ColumnDef::new(Watchlists::ConsecutiveFailures)
                            .integer()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Watchlists::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_watchlists_due")
                    .table(Watchlists::Table)
                    .col(Watchlists::Enabled)
                    .col(Watchlists::NextPollAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Entries::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Entries::Id)
                            .big_integer()
                            .not_null()
                            .auto_increment()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Entries::WatchlistId)
                            .big_integer()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Entries::Guid).string().not_null())
                    .col(ColumnDef::new(Entries::Title).string().not_null())
                    .col(ColumnDef::new(Entries::EntryUrl).text().null())
                    .col(ColumnDef::new(Entries::DownloadUrl).text().null())
                    .col(ColumnDef::new(Entries::PayloadKind).string().not_null())
                    .col(ColumnDef::new(Entries::SizeBytes).big_integer().null())
                    .col(ColumnDef::new(Entries::Seeders).integer().null())
                    .col(ColumnDef::new(Entries::Peers).integer().null())
                    .col(ColumnDef::new(Entries::Category).string().null())
                    .col(ColumnDef::new(Entries::Infohash).string().null())
                    .col(ColumnDef::new(Entries::Summary).text().null())
                    .col(
                        ColumnDef::new(Entries::PublishedAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .col(
                        ColumnDef::new(Entries::DiscoveredAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Entries::IsRead).boolean().not_null())
                    .col(ColumnDef::new(Entries::IsStarred).boolean().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_entries_watchlist")
                            .from(Entries::Table, Entries::WatchlistId)
                            .to(Watchlists::Table, Watchlists::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("uq_entries_watchlist_guid")
                    .table(Entries::Table)
                    .col(Entries::WatchlistId)
                    .col(Entries::Guid)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_read_id")
                    .table(Entries::Table)
                    .col(Entries::IsRead)
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_watchlist_read")
                    .table(Entries::Table)
                    .col(Entries::WatchlistId)
                    .col(Entries::IsRead)
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_starred")
                    .table(Entries::Table)
                    .col(Entries::IsStarred)
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(SeenGuids::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(SeenGuids::WatchlistId)
                            .big_integer()
                            .not_null(),
                    )
                    .col(ColumnDef::new(SeenGuids::Guid).string().not_null())
                    .col(
                        ColumnDef::new(SeenGuids::FirstSeenAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .primary_key(
                        Index::create()
                            .col(SeenGuids::WatchlistId)
                            .col(SeenGuids::Guid),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_seen_guids_watchlist")
                            .from(SeenGuids::Table, SeenGuids::WatchlistId)
                            .to(Watchlists::Table, Watchlists::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(SeenGuids::Table).if_exists().to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Entries::Table).if_exists().to_owned())
            .await?;
        manager
            .drop_table(
                Table::drop()
                    .table(Watchlists::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Watchlists {
    Table,
    Id,
    Title,
    FeedUrl,
    SiteUrl,
    Tag,
    PollIntervalSecs,
    Enabled,
    ManagedByConfig,
    Etag,
    LastModified,
    LastPolledAt,
    NextPollAt,
    LastError,
    ConsecutiveFailures,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Entries {
    Table,
    Id,
    WatchlistId,
    Guid,
    Title,
    EntryUrl,
    DownloadUrl,
    PayloadKind,
    SizeBytes,
    Seeders,
    Peers,
    Category,
    Infohash,
    Summary,
    PublishedAt,
    DiscoveredAt,
    IsRead,
    IsStarred,
}

#[derive(DeriveIden)]
enum SeenGuids {
    Table,
    WatchlistId,
    Guid,
    FirstSeenAt,
}
