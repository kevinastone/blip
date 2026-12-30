use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::prelude::Expr;
use sea_orm::sea_query::{Func, Query};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, DbBackend, DbErr, EntityTrait, ExprTrait, FromQueryResult, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set, Statement, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;

use super::entities::{entries, seen_guids, watchlists};
use super::migrator::Migrator;
use crate::config::{DatabaseConfig, ReconcileMode};
use crate::domain::{
    BulkMarkReadInput, CacheValidators, Entry, EntryContent, EntryCounts, EntryFilter,
    EntryListPage, EntryScope, EntrySortOrder, EntryStatusFilter, HttpUrl, NonEmptyString,
    PageInfo, PayloadKind, PayloadUrl, PollInterval, PollOutcome, PollRecord, PollableWatchlist,
    ReconcileReport, SecretFeedUrl, UpdateEntryInput, UpdateWatchlistInput, Watchlist,
    WatchlistCounts, WatchlistPollState, WatchlistRef, WatchlistSpec, clean_opt_str,
};
use crate::error::{AppError, AppResult};

const GUID_LOOKUP_CHUNK_SIZE: usize = 500;
const TOMBSTONE_INSERT_CHUNK_SIZE: usize = 250;
const ENTRY_INSERT_CHUNK_SIZE: usize = 100;
const TOMBSTONE_TOUCH_INTERVAL_HOURS: i64 = 24;
const MIN_TOMBSTONE_WINDOW_PER_WATCHLIST: usize = 1000;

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

#[derive(Debug, FromQueryResult)]
struct ExistingEntryDiffRow {
    id: i64,
    guid: String,
    title: String,
    entry_url: Option<String>,
    seeders: Option<i32>,
    peers: Option<i32>,
    summary: Option<String>,
    summary_format: Option<entries::SummaryFormat>,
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
                let mut changed = false;

                if let Some(ref t) = spec.title
                    && found.title != t.as_str()
                {
                    active.title = Set(t.to_string());
                    changed = true;
                }
                if found.tag.as_deref() != spec.tag.as_deref() {
                    active.tag = Set(spec.tag.as_ref().map(ToString::to_string));
                    changed = true;
                }
                if found.poll_interval_secs != desired_interval {
                    active.poll_interval_secs = Set(desired_interval);
                    changed = true;
                }
                if found.enabled != spec.enabled {
                    active.enabled = Set(spec.enabled);
                    changed = true;
                }
                if !found.managed_by_config {
                    active.managed_by_config = Set(true);
                    changed = true;
                }

                if changed {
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
                self.map_watchlist(m, wl_counts)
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

        Ok(Some(self.map_watchlist(model, counts)))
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
        Ok(self.map_watchlist(model, WatchlistCounts::default()))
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

        let _ = active.update(&self.db).await?;
        self.get_watchlist(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("watchlist {id} not found")))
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
        Ok(row.map(|m| self.model_to_pollable_watchlist(m)))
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
            .map(|m| self.model_to_pollable_watchlist(m))
            .collect())
    }

    fn model_to_pollable_watchlist(&self, m: watchlists::Model) -> PollableWatchlist {
        let effective_poll_interval = m
            .poll_interval_secs
            .map(PollInterval::from_secs_clamped)
            .unwrap_or(self.default_poll_interval);

        PollableWatchlist {
            id: m.id,
            title: m.title,
            url: SecretFeedUrl::from_stored(m.url),
            effective_poll_interval,
            next_poll_at: m.next_poll_at,
            cache: CacheValidators {
                etag: m.etag,
                last_modified: m.last_modified,
            },
            consecutive_failures: m.consecutive_failures,
        }
    }

    pub async fn schedule_immediate_poll(&self, id: Option<i64>) -> AppResult<u64> {
        let now = Utc::now();
        let mut q = watchlists::Entity::update_many()
            .col_expr(watchlists::Column::NextPollAt, Expr::value(now));
        if let Some(wl_id) = id {
            q = q.filter(watchlists::Column::Id.eq(wl_id));
        } else {
            q = q.filter(watchlists::Column::Enabled.eq(true));
        }
        let res = q.exec(&self.db).await?;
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

        let Some(wl) = watchlists::Entity::find_by_id(watchlist_id)
            .one(&txn)
            .await?
        else {
            return Ok(0);
        };

        let polled_at = record.polled_at;
        let mut active: watchlists::ActiveModel = wl.clone().into();
        active.last_polled_at = Set(Some(polled_at));
        active.next_poll_at = Set(record.next_poll_at);

        let incoming_entries = match record.outcome {
            PollOutcome::NotModified => {
                active.last_error = Set(None);
                active.consecutive_failures = Set(0);
                None
            }
            PollOutcome::Failed { error } => {
                active.last_error = Set(Some(error));
                active.consecutive_failures = Set(wl.consecutive_failures.saturating_add(1));
                None
            }
            PollOutcome::Fetched { feed, cache } => {
                if !wl.managed_by_config
                    && let Some(disc) = clean_opt_str(feed.title.as_deref())
                {
                    let stored_url = SecretFeedUrl::from_stored(wl.url.clone());
                    if wl.title == stored_url.fallback_title() {
                        active.title = Set(disc);
                    }
                }
                active.etag = Set(cache.etag);
                active.last_modified = Set(cache.last_modified);
                active.last_error = Set(None);
                active.consecutive_failures = Set(0);
                Some(feed.entries)
            }
        };

        active.update(&txn).await?;

        let mut inserted_count = 0usize;
        if let Some(incoming) = incoming_entries
            && !incoming.is_empty()
        {
            let mut batch_seen = HashSet::with_capacity(incoming.len());
            let unique_incoming: Vec<EntryContent> = incoming
                .into_iter()
                .filter(|item| batch_seen.insert(item.guid.clone()))
                .collect();

            let all_guids: Vec<String> = unique_incoming.iter().map(|e| e.guid.clone()).collect();
            let mut existing_seen: HashMap<String, DateTime<Utc>> =
                HashMap::with_capacity(all_guids.len());

            for chunk in all_guids.chunks(GUID_LOOKUP_CHUNK_SIZE) {
                let rows: Vec<(String, DateTime<Utc>)> = seen_guids::Entity::find()
                    .select_only()
                    .column(seen_guids::Column::Guid)
                    .column(seen_guids::Column::LastSeenAt)
                    .filter(seen_guids::Column::WatchlistId.eq(watchlist_id))
                    .filter(seen_guids::Column::Guid.is_in(chunk.iter().cloned()))
                    .into_tuple()
                    .all(&txn)
                    .await?;
                existing_seen.extend(rows);
            }

            let stale_cutoff = polled_at - TimeDelta::hours(TOMBSTONE_TOUCH_INTERVAL_HOURS);
            let mut new_items = Vec::new();
            let mut repoll_items = Vec::new();
            let mut stale_seen_guids = Vec::new();

            for item in unique_incoming {
                if let Some(&last_seen) = existing_seen.get(&item.guid) {
                    if last_seen < stale_cutoff {
                        stale_seen_guids.push(item.guid.clone());
                    }
                    repoll_items.push(item);
                } else {
                    new_items.push(item);
                }
            }

            if !new_items.is_empty() {
                for chunk in new_items.chunks(TOMBSTONE_INSERT_CHUNK_SIZE) {
                    let tombstones: Vec<seen_guids::ActiveModel> = chunk
                        .iter()
                        .map(|item| seen_guids::ActiveModel {
                            watchlist_id: Set(watchlist_id),
                            guid: Set(item.guid.clone()),
                            first_seen_at: Set(polled_at),
                            last_seen_at: Set(polled_at),
                        })
                        .collect();
                    seen_guids::Entity::insert_many(tombstones)
                        .on_conflict_do_nothing_on([
                            seen_guids::Column::WatchlistId,
                            seen_guids::Column::Guid,
                        ])
                        .exec(&txn)
                        .await?;
                }

                inserted_count = new_items.len();

                for chunk in new_items.chunks(ENTRY_INSERT_CHUNK_SIZE) {
                    let entry_rows: Vec<entries::ActiveModel> = chunk
                        .iter()
                        .map(|item| {
                            let sort_at = item.published_at.unwrap_or(polled_at);
                            entries::ActiveModel {
                                watchlist_id: Set(watchlist_id),
                                guid: Set(item.guid.clone()),
                                title: Set(item.title.clone()),
                                entry_url: Set(item
                                    .entry_url
                                    .as_ref()
                                    .map(|u| u.as_str().to_string())),
                                download_url: Set(item
                                    .download_url
                                    .as_ref()
                                    .map(|u| u.as_str().to_string())),
                                payload_kind: Set(item.payload_kind.as_str().to_string()),
                                size_bytes: Set(item.size_bytes),
                                seeders: Set(item.seeders),
                                peers: Set(item.peers),
                                category: Set(item.category.clone()),
                                infohash: Set(item.infohash.clone()),
                                summary: Set(item.summary.as_ref().map(|s| s.as_str().to_string())),
                                summary_format: Set(item
                                    .summary
                                    .as_ref()
                                    .map(entries::SummaryFormat::from_summary)),
                                published_at: Set(item.published_at),
                                discovered_at: Set(polled_at),
                                sort_at: Set(sort_at),
                                is_read: Set(false),
                                is_starred: Set(false),
                                ..Default::default()
                            }
                        })
                        .collect();
                    entries::Entity::insert_many(entry_rows)
                        .on_conflict_do_nothing_on([
                            entries::Column::WatchlistId,
                            entries::Column::Guid,
                        ])
                        .exec(&txn)
                        .await?;
                }
            }

            // Coarsely refresh `last_seen_at` at most once per 24h so steady-state polls do zero tombstone writes
            for chunk in stale_seen_guids.chunks(GUID_LOOKUP_CHUNK_SIZE) {
                seen_guids::Entity::update_many()
                    .col_expr(seen_guids::Column::LastSeenAt, Expr::value(polled_at))
                    .filter(seen_guids::Column::WatchlistId.eq(watchlist_id))
                    .filter(seen_guids::Column::Guid.is_in(chunk.iter().cloned()))
                    .exec(&txn)
                    .await?;
            }

            // Diff-guarded metadata refresh for active entries: zero UPDATEs when nothing changed
            if !repoll_items.is_empty() {
                let repoll_guids: Vec<String> =
                    repoll_items.iter().map(|e| e.guid.clone()).collect();
                let mut active_by_guid: HashMap<String, ExistingEntryDiffRow> =
                    HashMap::with_capacity(repoll_guids.len());

                for chunk in repoll_guids.chunks(GUID_LOOKUP_CHUNK_SIZE) {
                    let rows: Vec<ExistingEntryDiffRow> = entries::Entity::find()
                        .select_only()
                        .column(entries::Column::Id)
                        .column(entries::Column::Guid)
                        .column(entries::Column::Title)
                        .column(entries::Column::EntryUrl)
                        .column(entries::Column::Seeders)
                        .column(entries::Column::Peers)
                        .column(entries::Column::Summary)
                        .column(entries::Column::SummaryFormat)
                        .filter(entries::Column::WatchlistId.eq(watchlist_id))
                        .filter(entries::Column::Guid.is_in(chunk.iter().cloned()))
                        .into_model::<ExistingEntryDiffRow>()
                        .all(&txn)
                        .await?;
                    for row in rows {
                        active_by_guid.insert(row.guid.clone(), row);
                    }
                }

                for item in repoll_items {
                    let Some(existing) = active_by_guid.get(&item.guid) else {
                        continue;
                    };

                    let next_title = (item.title != existing.title).then_some(item.title);
                    let next_seeders = item.seeders.filter(|&s| Some(s) != existing.seeders);
                    let next_peers = item.peers.filter(|&p| Some(p) != existing.peers);
                    let backfill_entry_url = if existing.entry_url.is_none() {
                        item.entry_url.as_ref().map(|u| u.as_str().to_string())
                    } else {
                        None
                    };
                    let next_summary = item
                        .summary
                        .as_ref()
                        .filter(|s| {
                            let fmt = entries::SummaryFormat::from_summary(s);
                            existing.summary.as_deref() != Some(s.as_str())
                                || existing.summary_format != Some(fmt)
                        })
                        .map(|s| {
                            (
                                s.as_str().to_string(),
                                entries::SummaryFormat::from_summary(s),
                            )
                        });

                    if next_title.is_none()
                        && next_seeders.is_none()
                        && next_peers.is_none()
                        && backfill_entry_url.is_none()
                        && next_summary.is_none()
                    {
                        continue;
                    }

                    let mut upd =
                        entries::Entity::update_many().filter(entries::Column::Id.eq(existing.id));
                    if let Some(title) = next_title {
                        upd = upd.col_expr(entries::Column::Title, Expr::value(title));
                    }
                    if let Some(s) = next_seeders {
                        upd = upd.col_expr(entries::Column::Seeders, Expr::value(Some(s)));
                    }
                    if let Some(p) = next_peers {
                        upd = upd.col_expr(entries::Column::Peers, Expr::value(Some(p)));
                    }
                    if let Some(url) = backfill_entry_url {
                        upd = upd.col_expr(entries::Column::EntryUrl, Expr::value(Some(url)));
                    }
                    if let Some((summary, format)) = next_summary {
                        upd = upd
                            .col_expr(entries::Column::Summary, Expr::value(Some(summary)))
                            .col_expr(entries::Column::SummaryFormat, Expr::value(Some(format)));
                    }
                    upd.exec(&txn).await?;
                }
            }
        }

        txn.commit().await?;
        Ok(inserted_count)
    }

    pub async fn list_entries(&self, filter: &EntryFilter) -> AppResult<EntryListPage> {
        let cond = entry_filter_condition(filter);

        let base_query = entries::Entity::find()
            .find_also_related(watchlists::Entity)
            .filter(cond.clone());

        let total_matching = entries::Entity::find().filter(cond).count(&self.db).await?;

        let ordered_query = match filter.sort {
            EntrySortOrder::Newest => base_query
                .order_by_desc(entries::Column::SortAt)
                .order_by_desc(entries::Column::Id),
            EntrySortOrder::Oldest => base_query
                .order_by_asc(entries::Column::SortAt)
                .order_by_asc(entries::Column::Id),
            EntrySortOrder::DiscoveredNewest => base_query
                .order_by_desc(entries::Column::DiscoveredAt)
                .order_by_desc(entries::Column::Id),
            EntrySortOrder::DiscoveredOldest => base_query
                .order_by_asc(entries::Column::DiscoveredAt)
                .order_by_asc(entries::Column::Id),
        };

        let rows = ordered_query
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
        let mut cond = Condition::all().add(entries::Column::IsRead.eq(false));

        if let Some(ref ids) = input.entry_ids {
            if ids.is_empty() {
                return Ok(0);
            }
            cond = cond.add(entries::Column::Id.is_in(ids.clone()));
        }
        cond = add_common_entry_predicates(cond, &input.scope);
        if let Some(before_id) = input.before_id {
            cond = cond.add(entries::Column::Id.lte(before_id));
        }

        let res = entries::Entity::update_many()
            .col_expr(entries::Column::IsRead, Expr::value(true))
            .filter(cond)
            .exec(&self.db)
            .await?;
        Ok(res.rows_affected)
    }

    pub async fn entry_counts(&self) -> AppResult<EntryCounts> {
        let agg = entries::Entity::find()
            .select_only()
            .column_as(entries::Column::Id.count(), "total")
            .column_as(
                Expr::cust("COUNT(CASE WHEN is_read = FALSE THEN 1 END)"),
                "unread",
            )
            .column_as(
                Expr::cust("COUNT(CASE WHEN is_starred = TRUE THEN 1 END)"),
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
        let max_entries = (max_per_watchlist.max(1)) as i64;
        let max_tombstones = (max_per_watchlist
            .saturating_mul(2)
            .max(MIN_TOMBSTONE_WINDOW_PER_WATCHLIST)) as i64;

        let backend = self.db.get_database_backend();
        let placeholder = match backend {
            DbBackend::Postgres => "$1",
            _ => "?",
        };

        let entries_sql = format!(
            "DELETE FROM entries \
             WHERE id IN ( \
                 SELECT id FROM ( \
                     SELECT id, is_read, is_starred, \
                            ROW_NUMBER() OVER ( \
                                PARTITION BY watchlist_id \
                                ORDER BY sort_at DESC, id DESC \
                            ) AS rn \
                     FROM entries \
                 ) ranked \
                 WHERE ranked.rn > {placeholder} \
                   AND ranked.is_read = TRUE \
                   AND ranked.is_starred = FALSE \
             )"
        );
        let entries_res = self
            .db
            .execute_raw(Statement::from_sql_and_values(
                backend,
                entries_sql,
                [max_entries.into()],
            ))
            .await?;

        let tombstones_sql = format!(
            "DELETE FROM seen_guids \
             WHERE (watchlist_id, guid) IN ( \
                 SELECT watchlist_id, guid FROM ( \
                     SELECT sg.watchlist_id, sg.guid, \
                            ROW_NUMBER() OVER ( \
                                PARTITION BY sg.watchlist_id \
                                ORDER BY sg.last_seen_at DESC, sg.first_seen_at DESC, sg.guid DESC \
                            ) AS rn \
                     FROM seen_guids sg \
                 ) ranked \
                 WHERE ranked.rn > {placeholder} \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM entries e \
                       WHERE e.watchlist_id = ranked.watchlist_id \
                         AND e.guid = ranked.guid \
                   ) \
             )"
        );
        let tombstones_res = self
            .db
            .execute_raw(Statement::from_sql_and_values(
                backend,
                tombstones_sql,
                [max_tombstones.into()],
            ))
            .await?;

        Ok(PruneReport {
            entries_pruned: entries_res.rows_affected(),
            tombstones_pruned: tombstones_res.rows_affected(),
        })
    }

    async fn watchlist_entry_counts(
        &self,
        watchlist_id: Option<i64>,
    ) -> Result<HashMap<i64, WatchlistCounts>, DbErr> {
        let mut query = entries::Entity::find()
            .select_only()
            .column(entries::Column::WatchlistId)
            .column_as(entries::Column::Id.count(), "total_count")
            .column_as(
                Expr::cust("COUNT(CASE WHEN is_read = FALSE THEN 1 END)"),
                "unread_count",
            );

        if let Some(id) = watchlist_id {
            query = query.filter(entries::Column::WatchlistId.eq(id));
        }

        let aggs: Vec<WatchlistCountAgg> = query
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

    fn map_watchlist(&self, m: watchlists::Model, counts: WatchlistCounts) -> Watchlist {
        let poll_interval_secs = m.poll_interval_secs.map(PollInterval::from_secs_clamped);
        let effective_poll_interval_secs = poll_interval_secs.unwrap_or(self.default_poll_interval);

        Watchlist {
            id: m.id,
            title: m.title,
            url: SecretFeedUrl::from_stored(m.url),
            tag: m.tag,
            poll_interval_secs,
            effective_poll_interval_secs,
            enabled: m.enabled,
            managed_by_config: m.managed_by_config,
            created_at: m.created_at,
            poll: WatchlistPollState {
                last_polled_at: m.last_polled_at,
                next_poll_at: m.next_poll_at,
                last_error: m.last_error,
                consecutive_failures: m.consecutive_failures,
            },
            counts,
        }
    }
}

fn new_watchlist_active_model(
    spec: &WatchlistSpec,
    managed_by_config: bool,
    now: DateTime<Utc>,
) -> watchlists::ActiveModel {
    watchlists::ActiveModel {
        title: Set(spec.resolved_title()),
        url: Set(spec.url.expose_secret().to_string()),
        tag: Set(spec.tag.as_ref().map(ToString::to_string)),
        poll_interval_secs: Set(spec.poll_interval_secs.map(PollInterval::as_secs)),
        enabled: Set(spec.enabled),
        managed_by_config: Set(managed_by_config),
        etag: Set(None),
        last_modified: Set(None),
        last_polled_at: Set(None),
        next_poll_at: Set(now),
        last_error: Set(None),
        consecutive_failures: Set(0),
        created_at: Set(now),
        ..Default::default()
    }
}

fn entry_filter_condition(filter: &EntryFilter) -> Condition {
    let mut cond = Condition::all();
    match filter.status {
        EntryStatusFilter::Unread => {
            cond = cond.add(entries::Column::IsRead.eq(false));
        }
        EntryStatusFilter::Read => {
            cond = cond.add(entries::Column::IsRead.eq(true));
        }
        EntryStatusFilter::All => {}
    }
    if filter.starred_only {
        cond = cond.add(entries::Column::IsStarred.eq(true));
    }
    add_common_entry_predicates(cond, &filter.scope)
}

fn add_common_entry_predicates(mut cond: Condition, scope: &EntryScope) -> Condition {
    if let Some(wl_id) = scope.watchlist_id {
        cond = cond.add(entries::Column::WatchlistId.eq(wl_id));
    }
    if let Some(ref tag) = scope.tag {
        let subq = Query::select()
            .column(watchlists::Column::Id)
            .from(watchlists::Entity)
            .and_where(ExprTrait::eq(
                Expr::col(watchlists::Column::Tag),
                tag.as_str(),
            ))
            .to_owned();
        cond = cond.add(entries::Column::WatchlistId.in_subquery(subq));
    }
    if let Some(ref q) = scope.q {
        let pattern = format!("%{}%", q.to_lowercase());
        cond = cond.add(
            Expr::expr(Func::lower(Expr::col((
                entries::Entity,
                entries::Column::Title,
            ))))
            .like(pattern),
        );
    }
    cond
}

fn map_entry(e: entries::Model, wl: &watchlists::Model) -> Entry {
    Entry {
        id: e.id,
        watchlist: WatchlistRef {
            id: e.watchlist_id,
            title: wl.title.clone(),
            tag: wl.tag.clone(),
        },
        content: EntryContent {
            guid: e.guid,
            title: e.title,
            entry_url: e.entry_url.as_deref().and_then(HttpUrl::parse),
            download_url: e.download_url.as_deref().and_then(PayloadUrl::parse),
            payload_kind: PayloadKind::from_db(&e.payload_kind),
            size_bytes: e.size_bytes,
            seeders: e.seeders,
            peers: e.peers,
            category: e.category,
            infohash: e.infohash,
            summary: e.summary.and_then(|s| {
                e.summary_format
                    .unwrap_or(entries::SummaryFormat::Html)
                    .into_summary(s)
            }),
            published_at: e.published_at,
        },
        discovered_at: e.discovered_at,
        is_read: e.is_read,
        is_starred: e.is_starred,
    }
}
