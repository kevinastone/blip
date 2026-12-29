use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::DbBackend;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let backend = manager.get_database_backend();

        // 1. Add materialized `sort_at` column (`COALESCE(published_at, discovered_at)`)
        // Added nullable first so existing rows in SQLite/PostgreSQL can be backfilled without a SQL DEFAULT.
        manager
            .alter_table(
                Table::alter()
                    .table(Entries::Table)
                    .add_column(
                        ColumnDef::new(Entries::SortAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .to_owned(),
            )
            .await?;

        db.execute_unprepared(
            "UPDATE entries SET sort_at = COALESCE(published_at, discovered_at) WHERE sort_at IS NULL",
        )
        .await?;

        if backend == DbBackend::Postgres {
            db.execute_unprepared("ALTER TABLE entries ALTER COLUMN sort_at SET NOT NULL")
                .await?;
        }

        // Replace `id DESC` indexes with composite `sort_at DESC, id DESC` indexes matching default queries
        // and per-watchlist window retention (`PARTITION BY watchlist_id ORDER BY sort_at DESC, id DESC`).
        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name("idx_entries_read_id")
                    .table(Entries::Table)
                    .to_owned(),
            )
            .await?;

        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name("idx_entries_watchlist_read")
                    .table(Entries::Table)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_read_sort")
                    .table(Entries::Table)
                    .col(Entries::IsRead)
                    .col((Entries::SortAt, IndexOrder::Desc))
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_watchlist_read_sort")
                    .table(Entries::Table)
                    .col(Entries::WatchlistId)
                    .col(Entries::IsRead)
                    .col((Entries::SortAt, IndexOrder::Desc))
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_watchlist_sort")
                    .table(Entries::Table)
                    .col(Entries::WatchlistId)
                    .col((Entries::SortAt, IndexOrder::Desc))
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_entries_discovered")
                    .table(Entries::Table)
                    .col((Entries::DiscoveredAt, IndexOrder::Desc))
                    .col((Entries::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        // 2. Add `last_seen_at` to `seen_guids` for per-watchlist window tombstone pruning
        manager
            .alter_table(
                Table::alter()
                    .table(SeenGuids::Table)
                    .add_column(
                        ColumnDef::new(SeenGuids::LastSeenAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .to_owned(),
            )
            .await?;

        db.execute_unprepared(
            "UPDATE seen_guids SET last_seen_at = first_seen_at WHERE last_seen_at IS NULL",
        )
        .await?;

        if backend == DbBackend::Postgres {
            db.execute_unprepared("ALTER TABLE seen_guids ALTER COLUMN last_seen_at SET NOT NULL")
                .await?;
        }

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_seen_guids_watchlist_last_seen")
                    .table(SeenGuids::Table)
                    .col(SeenGuids::WatchlistId)
                    .col((SeenGuids::LastSeenAt, IndexOrder::Desc))
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .if_exists()
                    .name("idx_seen_guids_watchlist_last_seen")
                    .table(SeenGuids::Table)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(SeenGuids::Table)
                    .drop_column(SeenGuids::LastSeenAt)
                    .to_owned(),
            )
            .await?;

        for idx in [
            "idx_entries_discovered",
            "idx_entries_watchlist_sort",
            "idx_entries_watchlist_read_sort",
            "idx_entries_read_sort",
        ] {
            manager
                .drop_index(
                    Index::drop()
                        .if_exists()
                        .name(idx)
                        .table(Entries::Table)
                        .to_owned(),
                )
                .await?;
        }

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
            .alter_table(
                Table::alter()
                    .table(Entries::Table)
                    .drop_column(Entries::SortAt)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Entries {
    Table,
    Id,
    WatchlistId,
    DiscoveredAt,
    SortAt,
    IsRead,
}

#[derive(DeriveIden)]
enum SeenGuids {
    Table,
    WatchlistId,
    LastSeenAt,
}
