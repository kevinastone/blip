mod filters;
mod mapping;
mod polling;
mod retention;

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sea_orm::prelude::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection,
    DbBackend, DbErr, EntityTrait, ExprTrait, FromQueryResult, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, Set, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;

use super::entities::{entries, watchlists};
use super::migrator::Migrator;
use crate::config::{DatabaseConfig, ReconcileMode};
use crate::domain::{
    BulkMarkReadInput, Entry, EntryCounts, EntryFilter, EntryListPage, NonEmptyString, PageInfo,
    PollInterval, PollRecord, PollableWatchlist, ReconcileReport, UpdateEntryInput,
    UpdateWatchlistInput, Watchlist, WatchlistCounts, WatchlistSpec,
};
use crate::error::{AppError, AppResult};

use self::mapping::{
    map_entry, map_pollable_watchlist, map_watchlist, new_watchlist_active_model, set_if_changed,
};

#[derive(Clone)]
pub struct Store {
    db: DatabaseConnection,
    default_poll_interval: PollInterval,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub entries_pruned: u64,
    pub tombstones_pruned: u64,
}

#[derive(Debug, FromQueryResult)]
struct WatchlistCountAgg {
    watchlist_id: i64,
    total_count: i64,
    unread_count: i64,
}

#[derive(Debug, FromQueryResult)]
struct GlobalEntryCountsAgg {
    total: i64,
    unread: i64,
    starred: i64,
}

impl Store {
    pub async fn connect_and_migrate(
        db_cfg: &DatabaseConfig,
        default_poll_interval: PollInterval,
    ) -> anyhow::Result<Self> {
        let opt = ConnectOptions::try_from(db_cfg)?;
        let db = Database::connect(opt).await?;

        if db.get_database_backend() == DbBackend::Sqlite {
            db.execute_unprepared("PRAGMA foreign_keys = ON;").await?;
            if !db_cfg.is_memory() {
                let _ = db.execute_unprepared("PRAGMA journal_mode = WAL;").await;
                let _ = db.execute_unprepared("PRAGMA busy_timeout = 5000;").await;
            }
        }

        Migrator::up(&db, None).await?;

        Ok(Self {
            db,
            default_poll_interval,
        })
    }

    pub fn backend_name(&self) -> &'static str {
        match self.db.get_database_backend() {
            DbBackend::Postgres => "postgres",
            DbBackend::Sqlite => "sqlite",
            DbBackend::MySql => "mysql",
            _ => "unknown",
        }
    }

    pub fn default_poll_interval(&self) -> PollInterval {
        self.default_poll_interval
    }

    pub async fn ping(&self) -> AppResult<()> {
        self.db.execute_unprepared("SELECT 1").await?;
        Ok(())
    }

    pub async fn close(&self) {
        if let Err(err) = self.db.close_by_ref().await {
            tracing::warn!(error = %err, "failed to cleanly close database connection pool");
        }
    }

    /// Reconciles declarative watchlists from config into the database.
    pub async fn reconcile_watchlists(
        &self,
        declared: &[WatchlistSpec],
        mode: ReconcileMode,
    ) -> AppResult<ReconcileReport> {
        let mut report = ReconcileReport::default();
        let now = Utc::now();

        let existing = watchlists::Entity::find().all(&self.db).await?;
        let mut by_url: HashMap<String, watchlists::Model> =
            existing.into_iter().map(|m| (m.url.clone(), m)).collect();

        for spec in declared {
            let url = spec.url.expose_secret().to_string();
            let desired_interval = spec.poll_interval_secs.map(PollInterval::as_secs);

            if let Some(found) = by_url.remove(&url) {
                let mut active: watchlists::ActiveModel = found.clone().into();
                if let Some(ref t) = spec.title {
                    set_if_changed(&mut active.title, &found.title, t.to_string());
                }
                set_if_changed(
                    &mut active.tag,
                    &found.tag,
                    spec.tag.as_ref().map(ToString::to_string),
                );
                set_if_changed(
                    &mut active.poll_interval_secs,
                    &found.poll_interval_secs,
                    desired_interval,
                );
                set_if_changed(&mut active.enabled, &found.enabled, spec.enabled);
                set_if_changed(
                    &mut active.managed_by_config,
                    &found.managed_by_config,
                    true,
                );

                if active.is_changed() {
                    active.update(&self.db).await?;
                    report.updated += 1;
                }
            } else {
                new_watchlist_active_model(spec, true, now)
                    .insert(&self.db)
                    .await?;
                report.created += 1;
            }
        }

        // Remaining items in `by_url` were not present in declarative config
        for (_url, leftover) in by_url {
            match mode {
                ReconcileMode::Strict => {
                    watchlists::Entity::delete_by_id(leftover.id)
                        .exec(&self.db)
                        .await?;
                    report.pruned += 1;
                }
                ReconcileMode::Merge => {
                    if leftover.managed_by_config {
                        let mut active: watchlists::ActiveModel = leftover.into();
                        active.managed_by_config = Set(false);
                        active.update(&self.db).await?;
                    }
                }
            }
        }

        Ok(report)
    }

    pub async fn list_watchlists(&self) -> AppResult<Vec<Watchlist>> {
        let rows = watchlists::Entity::find()
            .order_by_asc(watchlists::Column::Title)
            .order_by_asc(watchlists::Column::Id)
            .all(&self.db)
            .await?;

        let counts = self.watchlist_entry_counts(None).await?;
        Ok(rows
            .into_iter()
            .map(|m| {
                let wl_counts = counts.get(&m.id).copied().unwrap_or_default();
                map_watchlist(m, self.default_poll_interval, wl_counts)
            })
            .collect())
    }

    pub async fn list_tags(&self) -> AppResult<Vec<String>> {
        let tags: Vec<Option<String>> = watchlists::Entity::find()
            .select_only()
            .column(watchlists::Column::Tag)
            .filter(watchlists::Column::Tag.is_not_null())
            .distinct()
            .order_by_asc(watchlists::Column::Tag)
            .into_tuple()
            .all(&self.db)
            .await?;

        Ok(tags
            .into_iter()
            .flatten()
            .filter(|t| !t.is_empty())
            .collect())
    }

    pub async fn get_watchlist(&self, id: i64) -> AppResult<Option<Watchlist>> {
        let Some(model) = watchlists::Entity::find_by_id(id).one(&self.db).await? else {
            return Ok(None);
        };
        let counts = self
            .watchlist_entry_counts(Some(id))
            .await?
            .remove(&id)
            .unwrap_or_default();

        Ok(Some(map_watchlist(
            model,
            self.default_poll_interval,
            counts,
        )))
    }

    pub async fn create_watchlist(
        &self,
        spec: WatchlistSpec,
        managed_by_config: bool,
    ) -> AppResult<Watchlist> {
        let url = spec.url.expose_secret();
        let existing = watchlists::Entity::find()
            .filter(watchlists::Column::Url.eq(url))
            .one(&self.db)
            .await?;
        if existing.is_some() {
            return Err(AppError::Conflict(format!(
                "watchlist with URL '{}' already exists",
                spec.url.masked()
            )));
        }

        let model = new_watchlist_active_model(&spec, managed_by_config, Utc::now())
            .insert(&self.db)
            .await?;
        Ok(map_watchlist(
            model,
            self.default_poll_interval,
            WatchlistCounts::default(),
        ))
    }

    pub async fn update_watchlist(
        &self,
        id: i64,
        input: UpdateWatchlistInput,
    ) -> AppResult<Watchlist> {
        let model = watchlists::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("watchlist {id} not found")))?;

        let mut active: watchlists::ActiveModel = model.clone().into();

        if let Some(title) = input.title {
            active.title = Set(title.into_inner());
        }

        if let Some(parsed_url) = input.url {
            let normalized = parsed_url.expose_secret().to_string();
            if normalized != model.url {
                let conflict = watchlists::Entity::find()
                    .filter(watchlists::Column::Url.eq(&normalized))
                    .one(&self.db)
                    .await?;
                if conflict.is_some() {
                    return Err(AppError::Conflict(
                        "another watchlist already uses this URL".to_string(),
                    ));
                }
                active.url = Set(normalized);
                // Reset conditional cache headers when feed URL changes
                active.etag = Set(None);
                active.last_modified = Set(None);
                active.next_poll_at = Set(Utc::now());
            }
        }

        if let Some(tag) = input.tag {
            active.tag = Set(tag.map(NonEmptyString::into_inner));
        }

        if let Some(interval_opt) = input.poll_interval_secs {
            active.poll_interval_secs = Set(interval_opt.map(PollInterval::as_secs));
        }

        if let Some(enabled) = input.enabled {
            active.enabled = Set(enabled);
            if enabled && !model.enabled {
                active.next_poll_at = Set(Utc::now());
            }
        }

        let updated = active.update(&self.db).await?;
        let counts = self
            .watchlist_entry_counts(Some(id))
            .await?
            .remove(&id)
            .unwrap_or_default();
        Ok(map_watchlist(updated, self.default_poll_interval, counts))
    }

    pub async fn delete_watchlist(&self, id: i64) -> AppResult<bool> {
        let res = watchlists::Entity::delete_by_id(id).exec(&self.db).await?;
        Ok(res.rows_affected > 0)
    }

    pub async fn list_enabled_watchlist_ids(&self) -> AppResult<Vec<i64>> {
        let ids = watchlists::Entity::find()
            .select_only()
            .column(watchlists::Column::Id)
            .filter(watchlists::Column::Enabled.eq(true))
            .order_by_asc(watchlists::Column::NextPollAt)
            .into_tuple::<i64>()
            .all(&self.db)
            .await?;
        Ok(ids)
    }

    pub async fn get_pollable_watchlist(&self, id: i64) -> AppResult<Option<PollableWatchlist>> {
        let row = watchlists::Entity::find_by_id(id)
            .filter(watchlists::Column::Enabled.eq(true))
            .one(&self.db)
            .await?;
        Ok(row.map(|m| map_pollable_watchlist(m, self.default_poll_interval)))
    }

    pub async fn list_due_watchlists(
        &self,
        now: DateTime<Utc>,
    ) -> AppResult<Vec<PollableWatchlist>> {
        let rows = watchlists::Entity::find()
            .filter(watchlists::Column::Enabled.eq(true))
            .filter(watchlists::Column::NextPollAt.lte(now))
            .order_by_asc(watchlists::Column::NextPollAt)
            .all(&self.db)
            .await?;

        Ok(rows
            .into_iter()
            .map(|m| map_pollable_watchlist(m, self.default_poll_interval))
            .collect())
    }

    pub async fn schedule_immediate_poll(&self, id: Option<i64>) -> AppResult<u64> {
        let res = watchlists::Entity::update_many()
            .col_expr(watchlists::Column::NextPollAt, Expr::value(Utc::now()))
            .filter(match id {
                Some(wl_id) => watchlists::Column::Id.eq(wl_id),
                None => watchlists::Column::Enabled.eq(true),
            })
            .exec(&self.db)
            .await?;
        Ok(res.rows_affected)
    }

    /// Records a poll result atomically, batch-inserting genuinely new entries and tombstones
    /// while diff-refreshing live seeder/peer/backfill metadata on already-seen entries.
    pub async fn record_poll_outcome(
        &self,
        watchlist_id: i64,
        record: PollRecord,
    ) -> AppResult<usize> {
        let txn = self.db.begin().await?;
        let inserted = polling::record_poll_outcome_in_txn(&txn, watchlist_id, record).await?;
        txn.commit().await?;
        Ok(inserted)
    }

    pub async fn list_entries(&self, filter: &EntryFilter) -> AppResult<EntryListPage> {
        let total_matching = entries::Entity::find()
            .filter(filter)
            .count(&self.db)
            .await?;

        let (sort_col, dir) = filter.sort.order_spec();
        let rows = entries::Entity::find()
            .find_also_related(watchlists::Entity)
            .filter(filter)
            .order_by(sort_col, dir.clone())
            .order_by(entries::Column::Id, dir)
            .limit(filter.page.limit)
            .offset(filter.page.offset)
            .all(&self.db)
            .await?;

        let entries = rows
            .into_iter()
            .filter_map(|(e, wl)| wl.map(|w| map_entry(e, &w)))
            .collect();

        let counts = self.entry_counts().await?;

        Ok(EntryListPage {
            entries,
            pagination: PageInfo::from_pagination(filter.page, total_matching),
            counts,
        })
    }

    pub async fn get_entry(&self, id: i64) -> AppResult<Option<Entry>> {
        let row = entries::Entity::find_by_id(id)
            .find_also_related(watchlists::Entity)
            .one(&self.db)
            .await?;

        Ok(row.and_then(|(e, wl)| wl.map(|w| map_entry(e, &w))))
    }

    pub async fn update_entry(&self, id: i64, input: UpdateEntryInput) -> AppResult<Entry> {
        let model = entries::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("entry {id} not found")))?;

        let mut active: entries::ActiveModel = model.into();
        if let Some(is_read) = input.is_read {
            active.is_read = Set(is_read);
        }
        if let Some(is_starred) = input.is_starred {
            active.is_starred = Set(is_starred);
        }
        active.update(&self.db).await?;

        self.get_entry(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("entry {id} not found")))
    }

    pub async fn bulk_mark_read(&self, input: &BulkMarkReadInput) -> AppResult<u64> {
        if input.entry_ids.as_ref().is_some_and(Vec::is_empty) {
            return Ok(0);
        }

        let res = entries::Entity::update_many()
            .col_expr(entries::Column::IsRead, Expr::value(true))
            .filter(input)
            .exec(&self.db)
            .await?;
        Ok(res.rows_affected)
    }

    pub async fn entry_counts(&self) -> AppResult<EntryCounts> {
        let agg = entries::Entity::find()
            .select_only()
            .column_as(entries::Column::Id.count(), "total")
            .column_as(
                Expr::expr(Expr::case(entries::Column::IsRead.eq(false), 1)).count(),
                "unread",
            )
            .column_as(
                Expr::expr(Expr::case(entries::Column::IsStarred.eq(true), 1)).count(),
                "starred",
            )
            .into_model::<GlobalEntryCountsAgg>()
            .one(&self.db)
            .await?
            .unwrap_or(GlobalEntryCountsAgg {
                total: 0,
                unread: 0,
                starred: 0,
            });

        Ok(EntryCounts {
            unread: u64::try_from(agg.unread).unwrap_or(0),
            starred: u64::try_from(agg.starred).unwrap_or(0),
            total: u64::try_from(agg.total).unwrap_or(0),
        })
    }

    /// Per-watchlist window retention:
    /// - Keeps the newest `max_per_watchlist` entries per watchlist (ordered by `sort_at DESC, id DESC`),
    ///   plus ALL unread (`is_read = FALSE`) and starred (`is_starred = TRUE`) entries regardless of rank.
    /// - Bounds `seen_guids` tombstones per watchlist to `max(max_per_watchlist * 2, 1000)` most recently
    ///   seen GUIDs (never pruning tombstones for GUIDs still present in `entries`), so low-frequency feeds
    ///   never lose history while high-frequency feeds remain strictly bounded.
    pub async fn prune_excess_entries(&self, max_per_watchlist: usize) -> AppResult<PruneReport> {
        retention::prune_excess_entries(&self.db, max_per_watchlist).await
    }

    async fn watchlist_entry_counts(
        &self,
        watchlist_id: Option<i64>,
    ) -> Result<HashMap<i64, WatchlistCounts>, DbErr> {
        let aggs: Vec<WatchlistCountAgg> = entries::Entity::find()
            .select_only()
            .column(entries::Column::WatchlistId)
            .column_as(entries::Column::Id.count(), "total_count")
            .column_as(
                Expr::expr(Expr::case(entries::Column::IsRead.eq(false), 1)).count(),
                "unread_count",
            )
            .apply_if(watchlist_id, |q, id| {
                q.filter(entries::Column::WatchlistId.eq(id))
            })
            .group_by(entries::Column::WatchlistId)
            .into_model::<WatchlistCountAgg>()
            .all(&self.db)
            .await?;

        Ok(aggs
            .into_iter()
            .map(|a| {
                (
                    a.watchlist_id,
                    WatchlistCounts {
                        unread: u64::try_from(a.unread_count).unwrap_or(0),
                        total: u64::try_from(a.total_count).unwrap_or(0),
                    },
                )
            })
            .collect())
    }
}
