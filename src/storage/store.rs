use std::collections::{HashMap, HashSet};
use std::time::Duration;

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
use crate::config::{DatabaseConfig, DeclarativeWatchlist, ReconcileMode};
use crate::domain::{
    BulkMarkReadInput, Entry, EntryCounts, EntryFilter, EntryListPage, EntrySortOrder,
    EntryStatusFilter, HttpUrl, NewEntry, PayloadKind, PayloadUrl, PollInterval, PollOutcome,
    ReconcileReport, SanitizedHtml, SecretFeedUrl, UpdateEntryInput, UpdateWatchlistInput,
    Watchlist,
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
    default_poll_interval_secs: i32,
}

#[derive(Debug, Clone)]
pub struct NewWatchlistRow {
    pub title: String,
    pub feed_url: SecretFeedUrl,
    pub site_url: Option<HttpUrl>,
    pub tag: Option<String>,
    pub poll_interval_secs: Option<PollInterval>,
    pub enabled: bool,
    pub managed_by_config: bool,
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
struct SingleWatchlistCountAgg {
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
    entry_url: Option<String>,
    seeders: Option<i32>,
    peers: Option<i32>,
    summary: Option<String>,
}

impl Store {
    pub async fn connect_and_migrate(
        db_cfg: &DatabaseConfig,
        default_poll_interval_secs: i32,
    ) -> anyhow::Result<Self> {
        let mut opt = ConnectOptions::new(&db_cfg.url);
        let is_memory = db_cfg.url.contains(":memory:");
        if is_memory {
            opt.max_connections(1)
                .min_connections(1)
                .idle_timeout(Duration::from_secs(3600))
                .max_lifetime(Duration::from_secs(3600));
        } else {
            let max_conns = std::cmp::max(db_cfg.max_connections, 1);
            let min_conns = std::cmp::min(db_cfg.min_connections, max_conns);
            opt.max_connections(max_conns).min_connections(min_conns);
        }
        opt.sqlx_logging(false);

        let db = Database::connect(opt).await?;

        if db.get_database_backend() == DbBackend::Sqlite {
            db.execute_unprepared("PRAGMA foreign_keys = ON;").await?;
            if !is_memory {
                let _ = db.execute_unprepared("PRAGMA journal_mode = WAL;").await;
                let _ = db.execute_unprepared("PRAGMA busy_timeout = 5000;").await;
            }
        }

        Migrator::up(&db, None).await?;

        Ok(Self {
            db,
            default_poll_interval_secs,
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

    pub fn default_poll_interval_secs(&self) -> i32 {
        self.default_poll_interval_secs
    }

    pub async fn ping(&self) -> AppResult<()> {
        self.db.execute_unprepared("SELECT 1").await?;
        Ok(())
    }

    /// Reconciles declarative watchlists from config file into the database.
    pub async fn reconcile_watchlists(
        &self,
        declared: &[DeclarativeWatchlist],
        mode: ReconcileMode,
    ) -> AppResult<ReconcileReport> {
        let mut report = ReconcileReport::default();
        let now = Utc::now();

        let existing = watchlists::Entity::find().all(&self.db).await?;
        let mut by_url: HashMap<String, watchlists::Model> = existing
            .into_iter()
            .map(|m| (m.feed_url.clone(), m))
            .collect();

        let mut declared_urls = HashSet::with_capacity(declared.len());

        for item in declared {
            let feed_url = normalize_url_str(&item.url);
            declared_urls.insert(feed_url.clone());

            let clean_tag = clean_opt_str(item.tag.as_deref());
            let clean_site = clean_opt_str(item.site_url.as_deref());
            let clean_title = clean_opt_str(item.title.as_deref());

            if let Some(found) = by_url.remove(&feed_url) {
                let mut active: watchlists::ActiveModel = found.clone().into();
                let mut changed = false;

                if let Some(ref t) = clean_title
                    && &found.title != t
                {
                    active.title = Set(t.clone());
                    changed = true;
                }
                if clean_site.is_some() && found.site_url != clean_site {
                    active.site_url = Set(clean_site);
                    changed = true;
                }
                if found.tag != clean_tag {
                    active.tag = Set(clean_tag);
                    changed = true;
                }
                if found.poll_interval_secs != item.poll_interval_secs {
                    active.poll_interval_secs = Set(item.poll_interval_secs);
                    changed = true;
                }
                if found.enabled != item.enabled {
                    active.enabled = Set(item.enabled);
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
                let title = clean_title.unwrap_or_else(|| fallback_title_for_url(&feed_url));
                let active = watchlists::ActiveModel {
                    title: Set(title),
                    feed_url: Set(feed_url),
                    site_url: Set(clean_site),
                    tag: Set(clean_tag),
                    poll_interval_secs: Set(item.poll_interval_secs),
                    enabled: Set(item.enabled),
                    managed_by_config: Set(true),
                    etag: Set(None),
                    last_modified: Set(None),
                    last_polled_at: Set(None),
                    next_poll_at: Set(now),
                    last_error: Set(None),
                    consecutive_failures: Set(0),
                    created_at: Set(now),
                    ..Default::default()
                };
                active.insert(&self.db).await?;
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

        let counts = self.watchlist_entry_counts().await?;
        Ok(rows
            .into_iter()
            .map(|m| {
                let (unread, total) = counts.get(&m.id).copied().unwrap_or((0, 0));
                self.map_watchlist(m, unread, total)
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
        let agg = entries::Entity::find()
            .select_only()
            .column_as(entries::Column::Id.count(), "total_count")
            .column_as(
                Expr::cust("COUNT(CASE WHEN is_read = FALSE THEN 1 END)"),
                "unread_count",
            )
            .filter(entries::Column::WatchlistId.eq(id))
            .into_model::<SingleWatchlistCountAgg>()
            .one(&self.db)
            .await?
            .unwrap_or(SingleWatchlistCountAgg {
                total_count: 0,
                unread_count: 0,
            });

        Ok(Some(self.map_watchlist(
            model,
            agg.unread_count,
            agg.total_count,
        )))
    }

    pub async fn create_watchlist(&self, row: NewWatchlistRow) -> AppResult<Watchlist> {
        let feed_url = row.feed_url.expose_secret().to_string();
        let existing = watchlists::Entity::find()
            .filter(watchlists::Column::FeedUrl.eq(&feed_url))
            .one(&self.db)
            .await?;
        if existing.is_some() {
            return Err(AppError::Conflict(format!(
                "watchlist with feed URL '{}' already exists",
                row.feed_url.masked()
            )));
        }

        let now = Utc::now();
        let active = watchlists::ActiveModel {
            title: Set(row.title),
            feed_url: Set(feed_url),
            site_url: Set(row.site_url.map(HttpUrl::into_inner)),
            tag: Set(clean_opt_str(row.tag.as_deref())),
            poll_interval_secs: Set(row.poll_interval_secs.map(PollInterval::as_secs)),
            enabled: Set(row.enabled),
            managed_by_config: Set(row.managed_by_config),
            etag: Set(None),
            last_modified: Set(None),
            last_polled_at: Set(None),
            next_poll_at: Set(now),
            last_error: Set(None),
            consecutive_failures: Set(0),
            created_at: Set(now),
            ..Default::default()
        };

        let model = active.insert(&self.db).await?;
        Ok(self.map_watchlist(model, 0, 0))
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
            let trimmed = title.trim();
            if trimmed.is_empty() {
                return Err(AppError::Validation("title cannot be empty".to_string()));
            }
            active.title = Set(trimmed.to_string());
        }

        if let Some(feed_url) = input.feed_url {
            let parsed = SecretFeedUrl::parse(&feed_url).map_err(AppError::Validation)?;
            let normalized = parsed.expose_secret().to_string();
            if normalized != model.feed_url {
                let conflict = watchlists::Entity::find()
                    .filter(watchlists::Column::FeedUrl.eq(&normalized))
                    .one(&self.db)
                    .await?;
                if conflict.is_some() {
                    return Err(AppError::Conflict(
                        "another watchlist already uses this feed URL".to_string(),
                    ));
                }
                active.feed_url = Set(normalized);
                // Reset conditional cache headers when feed URL changes
                active.etag = Set(None);
                active.last_modified = Set(None);
                active.next_poll_at = Set(Utc::now());
            }
        }

        if let Some(site_url) = input.site_url {
            let validated = match site_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Some(
                    HttpUrl::parse(raw)
                        .ok_or_else(|| {
                            AppError::Validation(
                                "site_url must start with http:// or https://".to_string(),
                            )
                        })?
                        .into_inner(),
                ),
                None => None,
            };
            active.site_url = Set(validated);
        }

        if let Some(tag) = input.tag {
            active.tag = Set(clean_opt_str(tag.as_deref()));
        }

        if let Some(interval_opt) = input.poll_interval_secs {
            let validated = match interval_opt {
                Some(secs) => Some(
                    PollInterval::try_new(secs)
                        .map_err(AppError::Validation)?
                        .as_secs(),
                ),
                None => None,
            };
            active.poll_interval_secs = Set(validated);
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

    pub async fn list_due_watchlists(
        &self,
        now: DateTime<Utc>,
        limit: u64,
    ) -> AppResult<Vec<Watchlist>> {
        let rows = watchlists::Entity::find()
            .filter(watchlists::Column::Enabled.eq(true))
            .filter(watchlists::Column::NextPollAt.lte(now))
            .order_by_asc(watchlists::Column::NextPollAt)
            .limit(limit)
            .all(&self.db)
            .await?;

        Ok(rows
            .into_iter()
            .map(|m| self.map_watchlist(m, 0, 0))
            .collect())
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

    /// Records a poll result atomically, inserting genuinely new entries and tombstones
    /// while refreshing live seeder/peer counts on already-seen entries.
    pub async fn record_poll_outcome(
        &self,
        watchlist_id: i64,
        outcome: PollOutcome,
    ) -> AppResult<usize> {
        let txn = self.db.begin().await?;

        let Some(wl) = watchlists::Entity::find_by_id(watchlist_id)
            .one(&txn)
            .await?
        else {
            return Ok(0);
        };

        let mut active: watchlists::ActiveModel = wl.clone().into();
        let mut inserted_count = 0usize;

        match outcome {
            PollOutcome::NotModified {
                polled_at,
                next_poll_at,
            } => {
                active.last_polled_at = Set(Some(polled_at));
                active.next_poll_at = Set(next_poll_at);
                active.last_error = Set(None);
                active.consecutive_failures = Set(0);
                active.update(&txn).await?;
            }
            PollOutcome::Failure {
                error,
                polled_at,
                next_poll_at,
            } => {
                active.last_polled_at = Set(Some(polled_at));
                active.next_poll_at = Set(next_poll_at);
                active.last_error = Set(Some(error));
                active.consecutive_failures = Set(wl.consecutive_failures.saturating_add(1));
                active.update(&txn).await?;
            }
            PollOutcome::Success {
                discovered_title,
                site_url,
                etag,
                last_modified,
                entries: incoming,
                polled_at,
                next_poll_at,
            } => {
                if !wl.managed_by_config
                    && let Some(ref disc) = discovered_title
                {
                    let trimmed = disc.trim();
                    if !trimmed.is_empty() && wl.title == fallback_title_for_url(&wl.feed_url) {
                        active.title = Set(trimmed.to_string());
                    }
                }
                if wl.site_url.is_none()
                    && let Some(site) = site_url
                {
                    active.site_url = Set(Some(site.into_inner()));
                }
                active.etag = Set(etag);
                active.last_modified = Set(last_modified);
                active.last_polled_at = Set(Some(polled_at));
                active.next_poll_at = Set(next_poll_at);
                active.last_error = Set(None);
                active.consecutive_failures = Set(0);
                active.update(&txn).await?;

                if !incoming.is_empty() {
                    let mut batch_seen = HashSet::with_capacity(incoming.len());
                    let unique_incoming: Vec<NewEntry> = incoming
                        .into_iter()
                        .filter(|item| batch_seen.insert(item.guid.clone()))
                        .collect();

                    let all_guids: Vec<String> =
                        unique_incoming.iter().map(|e| e.guid.clone()).collect();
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
                                        summary: Set(item
                                            .summary
                                            .as_ref()
                                            .map(|s| s.as_str().to_string())),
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
                                .column(entries::Column::EntryUrl)
                                .column(entries::Column::Seeders)
                                .column(entries::Column::Peers)
                                .column(entries::Column::Summary)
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

                            let next_seeders =
                                item.seeders.filter(|&s| Some(s) != existing.seeders);
                            let next_peers = item.peers.filter(|&p| Some(p) != existing.peers);
                            let backfill_entry_url = if existing.entry_url.is_none() {
                                item.entry_url.as_ref().map(|u| u.as_str().to_string())
                            } else {
                                None
                            };
                            let next_summary = item
                                .summary
                                .as_ref()
                                .filter(|s| existing.summary.as_deref() != Some(s.as_str()))
                                .map(|s| s.as_str().to_string());

                            if next_seeders.is_none()
                                && next_peers.is_none()
                                && backfill_entry_url.is_none()
                                && next_summary.is_none()
                            {
                                continue;
                            }

                            let mut upd = entries::Entity::update_many()
                                .filter(entries::Column::Id.eq(existing.id));
                            if let Some(s) = next_seeders {
                                upd = upd.col_expr(entries::Column::Seeders, Expr::value(Some(s)));
                            }
                            if let Some(p) = next_peers {
                                upd = upd.col_expr(entries::Column::Peers, Expr::value(Some(p)));
                            }
                            if let Some(url) = backfill_entry_url {
                                upd =
                                    upd.col_expr(entries::Column::EntryUrl, Expr::value(Some(url)));
                            }
                            if let Some(summary) = next_summary {
                                upd = upd
                                    .col_expr(entries::Column::Summary, Expr::value(Some(summary)));
                            }
                            upd.exec(&txn).await?;
                        }
                    }
                }
            }
        }

        txn.commit().await?;
        Ok(inserted_count)
    }

    pub async fn list_entries(&self, filter: &EntryFilter) -> AppResult<EntryListPage> {
        let limit = filter.limit.clamp(1, 500);
        let offset = filter.offset;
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
            .limit(limit)
            .offset(offset)
            .all(&self.db)
            .await?;

        let entries = rows
            .into_iter()
            .filter_map(|(e, wl)| wl.map(|w| map_entry(e, &w)))
            .collect();

        let counts = self.entry_counts().await?;

        Ok(EntryListPage {
            entries,
            total_matching,
            counts,
            limit,
            offset,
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
        cond = add_common_entry_predicates(
            cond,
            input.watchlist_id,
            input.tag.as_deref(),
            input.query.as_deref(),
        );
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

    async fn watchlist_entry_counts(&self) -> Result<HashMap<i64, (i64, i64)>, DbErr> {
        let aggs: Vec<WatchlistCountAgg> = entries::Entity::find()
            .select_only()
            .column(entries::Column::WatchlistId)
            .column_as(entries::Column::Id.count(), "total_count")
            .column_as(
                Expr::cust("COUNT(CASE WHEN is_read = FALSE THEN 1 END)"),
                "unread_count",
            )
            .group_by(entries::Column::WatchlistId)
            .into_model::<WatchlistCountAgg>()
            .all(&self.db)
            .await?;

        Ok(aggs
            .into_iter()
            .map(|a| (a.watchlist_id, (a.unread_count, a.total_count)))
            .collect())
    }

    fn map_watchlist(
        &self,
        m: watchlists::Model,
        unread_count: i64,
        total_count: i64,
    ) -> Watchlist {
        let poll_interval_secs = m.poll_interval_secs.map(PollInterval::from_secs_clamped);
        let effective_poll_interval_secs = poll_interval_secs
            .unwrap_or_else(|| PollInterval::from_secs_clamped(self.default_poll_interval_secs));

        Watchlist {
            id: m.id,
            title: m.title,
            feed_url: SecretFeedUrl::from_stored(m.feed_url),
            site_url: m.site_url.as_deref().and_then(HttpUrl::parse),
            tag: m.tag,
            poll_interval_secs,
            effective_poll_interval_secs,
            enabled: m.enabled,
            managed_by_config: m.managed_by_config,
            etag: m.etag,
            last_modified: m.last_modified,
            last_polled_at: m.last_polled_at,
            next_poll_at: m.next_poll_at,
            last_error: m.last_error,
            consecutive_failures: m.consecutive_failures,
            created_at: m.created_at,
            unread_count,
            total_count,
        }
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
    add_common_entry_predicates(
        cond,
        filter.watchlist_id,
        filter.tag.as_deref(),
        filter.query.as_deref(),
    )
}

fn add_common_entry_predicates(
    mut cond: Condition,
    watchlist_id: Option<i64>,
    tag: Option<&str>,
    query: Option<&str>,
) -> Condition {
    if let Some(wl_id) = watchlist_id {
        cond = cond.add(entries::Column::WatchlistId.eq(wl_id));
    }
    if let Some(trimmed) = tag.map(str::trim).filter(|s| !s.is_empty()) {
        let subq = Query::select()
            .column(watchlists::Column::Id)
            .from(watchlists::Entity)
            .and_where(ExprTrait::eq(Expr::col(watchlists::Column::Tag), trimmed))
            .to_owned();
        cond = cond.add(entries::Column::WatchlistId.in_subquery(subq));
    }
    if let Some(trimmed) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let pattern = format!("%{}%", trimmed.to_lowercase());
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
        watchlist_id: e.watchlist_id,
        watchlist_title: wl.title.clone(),
        watchlist_tag: wl.tag.clone(),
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
        summary: e.summary.and_then(SanitizedHtml::from_stored),
        published_at: e.published_at,
        discovered_at: e.discovered_at,
        is_read: e.is_read,
        is_starred: e.is_starred,
    }
}

pub fn normalize_url_str(raw: &str) -> String {
    let trimmed = raw.trim();
    url::Url::parse(trimmed)
        .map(Into::into)
        .unwrap_or_else(|_| trimmed.to_string())
}

pub fn fallback_title_for_url(raw: &str) -> String {
    if let Ok(parsed) = url::Url::parse(raw)
        && let Some(host) = parsed.host_str()
    {
        return host.to_string();
    }
    raw.to_string()
}

fn clean_opt_str(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}
