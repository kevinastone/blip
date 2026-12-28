use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::prelude::Expr;
use sea_orm::sea_query::{Func, Query};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection,
    DbBackend, DbErr, EntityTrait, ExprTrait, FromQueryResult, JoinType, Order, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, RelationTrait, Set, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;

use crate::config::{DatabaseConfig, DeclarativeWatchlist, ReconcileMode};
use crate::domain::{
    BulkMarkReadInput, Entry, EntryCounts, EntryFilter, EntryListPage, EntrySortOrder,
    EntryStatusFilter, PayloadKind, PollOutcome, ReconcileReport, UpdateEntryInput,
    UpdateWatchlistInput, Watchlist,
};
use crate::entities::{entries, seen_guids, watchlists};
use crate::error::{AppError, AppResult};
use crate::migrator::Migrator;

#[derive(Clone)]
pub struct Store {
    db: DatabaseConnection,
    default_poll_interval_secs: i32,
}

#[derive(Debug, Clone)]
pub struct NewWatchlistRow {
    pub title: String,
    pub feed_url: String,
    pub site_url: Option<String>,
    pub tag: Option<String>,
    pub poll_interval_secs: Option<i32>,
    pub enabled: bool,
    pub managed_by_config: bool,
}

#[derive(Debug, FromQueryResult)]
struct WatchlistCountAgg {
    watchlist_id: i64,
    total_count: i64,
    unread_count: i64,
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
        let total = entries::Entity::find()
            .filter(entries::Column::WatchlistId.eq(id))
            .count(&self.db)
            .await? as i64;
        let unread = entries::Entity::find()
            .filter(entries::Column::WatchlistId.eq(id))
            .filter(entries::Column::IsRead.eq(false))
            .count(&self.db)
            .await? as i64;

        Ok(Some(self.map_watchlist(model, unread, total)))
    }

    pub async fn create_watchlist(&self, row: NewWatchlistRow) -> AppResult<Watchlist> {
        let feed_url = normalize_url_str(&row.feed_url);
        let existing = watchlists::Entity::find()
            .filter(watchlists::Column::FeedUrl.eq(&feed_url))
            .one(&self.db)
            .await?;
        if existing.is_some() {
            return Err(AppError::Conflict(format!(
                "watchlist with feed URL '{}' already exists",
                crate::domain::mask_sensitive_url(&feed_url)
            )));
        }

        let now = Utc::now();
        let active = watchlists::ActiveModel {
            title: Set(row.title),
            feed_url: Set(feed_url),
            site_url: Set(clean_opt_str(row.site_url.as_deref())),
            tag: Set(clean_opt_str(row.tag.as_deref())),
            poll_interval_secs: Set(row.poll_interval_secs),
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
            let normalized = normalize_url_str(&feed_url);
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
            active.site_url = Set(clean_opt_str(site_url.as_deref()));
        }

        if let Some(tag) = input.tag {
            active.tag = Set(clean_opt_str(tag.as_deref()));
        }

        if let Some(interval_opt) = input.poll_interval_secs {
            if let Some(secs) = interval_opt
                && secs < 30
            {
                return Err(AppError::Validation(
                    "poll_interval_secs must be >= 30 (or null to inherit default)".to_string(),
                ));
            }
            active.poll_interval_secs = Set(interval_opt);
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
                    && let Some(site) = clean_opt_str(site_url.as_deref())
                {
                    active.site_url = Set(Some(site));
                }
                active.etag = Set(etag);
                active.last_modified = Set(last_modified);
                active.last_polled_at = Set(Some(polled_at));
                active.next_poll_at = Set(next_poll_at);
                active.last_error = Set(None);
                active.consecutive_failures = Set(0);
                active.update(&txn).await?;

                if !incoming.is_empty() {
                    let guids: Vec<String> = incoming.iter().map(|e| e.guid.clone()).collect();
                    let existing_seen: Vec<String> = seen_guids::Entity::find()
                        .select_only()
                        .column(seen_guids::Column::Guid)
                        .filter(seen_guids::Column::WatchlistId.eq(watchlist_id))
                        .filter(seen_guids::Column::Guid.is_in(guids))
                        .into_tuple()
                        .all(&txn)
                        .await?;
                    let mut seen_set: HashSet<String> = existing_seen.into_iter().collect();

                    for item in incoming {
                        if seen_set.insert(item.guid.clone()) {
                            let tombstone = seen_guids::ActiveModel {
                                watchlist_id: Set(watchlist_id),
                                guid: Set(item.guid.clone()),
                                first_seen_at: Set(polled_at),
                            };
                            seen_guids::Entity::insert(tombstone)
                                .on_conflict_do_nothing_on([
                                    seen_guids::Column::WatchlistId,
                                    seen_guids::Column::Guid,
                                ])
                                .exec(&txn)
                                .await?;

                            let entry_row = entries::ActiveModel {
                                watchlist_id: Set(watchlist_id),
                                guid: Set(item.guid),
                                title: Set(item.title),
                                entry_url: Set(item.entry_url),
                                download_url: Set(item.download_url),
                                payload_kind: Set(item.payload_kind.as_str().to_string()),
                                size_bytes: Set(item.size_bytes),
                                seeders: Set(item.seeders),
                                peers: Set(item.peers),
                                category: Set(item.category),
                                infohash: Set(item.infohash),
                                summary: Set(item.summary),
                                published_at: Set(item.published_at),
                                discovered_at: Set(polled_at),
                                is_read: Set(false),
                                is_starred: Set(false),
                                ..Default::default()
                            };
                            entries::Entity::insert(entry_row)
                                .on_conflict_do_nothing_on([
                                    entries::Column::WatchlistId,
                                    entries::Column::Guid,
                                ])
                                .exec(&txn)
                                .await?;

                            inserted_count += 1;
                        } else {
                            if item.seeders.is_some() || item.peers.is_some() {
                                // Refresh swarm metadata for active entries without disturbing read status
                                let mut upd = entries::Entity::update_many()
                                    .filter(entries::Column::WatchlistId.eq(watchlist_id))
                                    .filter(entries::Column::Guid.eq(&item.guid));
                                if let Some(s) = item.seeders {
                                    upd = upd
                                        .col_expr(entries::Column::Seeders, Expr::value(Some(s)));
                                }
                                if let Some(p) = item.peers {
                                    upd =
                                        upd.col_expr(entries::Column::Peers, Expr::value(Some(p)));
                                }
                                upd.exec(&txn).await?;
                            }

                            if let Some(ref entry_url) = item.entry_url {
                                entries::Entity::update_many()
                                    .filter(entries::Column::WatchlistId.eq(watchlist_id))
                                    .filter(entries::Column::Guid.eq(&item.guid))
                                    .filter(entries::Column::EntryUrl.is_null())
                                    .col_expr(
                                        entries::Column::EntryUrl,
                                        Expr::value(Some(entry_url.clone())),
                                    )
                                    .exec(&txn)
                                    .await?;
                            }

                            if let Some(ref summary) = item.summary {
                                entries::Entity::update_many()
                                    .filter(entries::Column::WatchlistId.eq(watchlist_id))
                                    .filter(entries::Column::Guid.eq(&item.guid))
                                    .filter(entries::Column::Summary.is_null())
                                    .col_expr(
                                        entries::Column::Summary,
                                        Expr::value(Some(summary.clone())),
                                    )
                                    .exec(&txn)
                                    .await?;
                            }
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

        let base_query = self.apply_entry_filters(
            entries::Entity::find().find_also_related(watchlists::Entity),
            filter,
        );

        let count_query = self.apply_entry_filters_single(entries::Entity::find(), filter);
        let total_matching = count_query.count(&self.db).await?;

        let ordered_query = match filter.sort {
            EntrySortOrder::Newest => base_query
                .order_by(
                    Expr::cust("COALESCE(entries.published_at, entries.discovered_at)"),
                    Order::Desc,
                )
                .order_by_desc(entries::Column::Id),
            EntrySortOrder::Oldest => base_query
                .order_by(
                    Expr::cust("COALESCE(entries.published_at, entries.discovered_at)"),
                    Order::Asc,
                )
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
        let mut upd = entries::Entity::update_many()
            .col_expr(entries::Column::IsRead, Expr::value(true))
            .filter(entries::Column::IsRead.eq(false));

        if let Some(ref ids) = input.entry_ids {
            if ids.is_empty() {
                return Ok(0);
            }
            upd = upd.filter(entries::Column::Id.is_in(ids.clone()));
        }
        if let Some(wl_id) = input.watchlist_id {
            upd = upd.filter(entries::Column::WatchlistId.eq(wl_id));
        }
        if let Some(ref tag) = input.tag {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                let subq = Query::select()
                    .column(watchlists::Column::Id)
                    .from(watchlists::Entity)
                    .and_where(ExprTrait::eq(Expr::col(watchlists::Column::Tag), trimmed))
                    .to_owned();
                upd = upd.filter(entries::Column::WatchlistId.in_subquery(subq));
            }
        }
        if let Some(ref q) = input.query {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{}%", trimmed.to_lowercase());
                upd = upd.filter(
                    Expr::expr(Func::lower(Expr::col((
                        entries::Entity,
                        entries::Column::Title,
                    ))))
                    .like(pattern),
                );
            }
        }
        if let Some(before_id) = input.before_id {
            upd = upd.filter(entries::Column::Id.lte(before_id));
        }

        let res = upd.exec(&self.db).await?;
        Ok(res.rows_affected)
    }

    pub async fn entry_counts(&self) -> AppResult<EntryCounts> {
        let total = entries::Entity::find().count(&self.db).await?;
        let unread = entries::Entity::find()
            .filter(entries::Column::IsRead.eq(false))
            .count(&self.db)
            .await?;
        let starred = entries::Entity::find()
            .filter(entries::Column::IsStarred.eq(true))
            .count(&self.db)
            .await?;

        Ok(EntryCounts {
            unread,
            starred,
            total,
        })
    }

    /// Prunes old `read` and `unstarred` entries while keeping `seen_guids` tombstones intact.
    pub async fn prune_old_entries(&self, older_than: DateTime<Utc>) -> AppResult<u64> {
        let res = entries::Entity::delete_many()
            .filter(entries::Column::IsRead.eq(true))
            .filter(entries::Column::IsStarred.eq(false))
            .filter(entries::Column::DiscoveredAt.lt(older_than))
            .exec(&self.db)
            .await?;
        Ok(res.rows_affected)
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

    fn apply_entry_filters(
        &self,
        mut q: sea_orm::SelectTwo<entries::Entity, watchlists::Entity>,
        filter: &EntryFilter,
    ) -> sea_orm::SelectTwo<entries::Entity, watchlists::Entity> {
        match filter.status {
            EntryStatusFilter::Unread => {
                q = q.filter(entries::Column::IsRead.eq(false));
            }
            EntryStatusFilter::Read => {
                q = q.filter(entries::Column::IsRead.eq(true));
            }
            EntryStatusFilter::All => {}
        }
        if filter.starred_only {
            q = q.filter(entries::Column::IsStarred.eq(true));
        }
        if let Some(wl_id) = filter.watchlist_id {
            q = q.filter(entries::Column::WatchlistId.eq(wl_id));
        }
        if let Some(ref tag) = filter.tag {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                q = q.filter(watchlists::Column::Tag.eq(trimmed));
            }
        }
        if let Some(ref query) = filter.query {
            let trimmed = query.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{}%", trimmed.to_lowercase());
                q = q.filter(
                    Expr::expr(Func::lower(Expr::col((
                        entries::Entity,
                        entries::Column::Title,
                    ))))
                    .like(pattern),
                );
            }
        }
        q
    }

    fn apply_entry_filters_single(
        &self,
        mut q: sea_orm::Select<entries::Entity>,
        filter: &EntryFilter,
    ) -> sea_orm::Select<entries::Entity> {
        match filter.status {
            EntryStatusFilter::Unread => {
                q = q.filter(entries::Column::IsRead.eq(false));
            }
            EntryStatusFilter::Read => {
                q = q.filter(entries::Column::IsRead.eq(true));
            }
            EntryStatusFilter::All => {}
        }
        if filter.starred_only {
            q = q.filter(entries::Column::IsStarred.eq(true));
        }
        if let Some(wl_id) = filter.watchlist_id {
            q = q.filter(entries::Column::WatchlistId.eq(wl_id));
        }
        if let Some(ref tag) = filter.tag {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                q = q
                    .join(JoinType::InnerJoin, entries::Relation::Watchlists.def())
                    .filter(watchlists::Column::Tag.eq(trimmed));
            }
        }
        if let Some(ref query) = filter.query {
            let trimmed = query.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{}%", trimmed.to_lowercase());
                q = q.filter(
                    Expr::expr(Func::lower(Expr::col((
                        entries::Entity,
                        entries::Column::Title,
                    ))))
                    .like(pattern),
                );
            }
        }
        q
    }

    fn map_watchlist(
        &self,
        m: watchlists::Model,
        unread_count: i64,
        total_count: i64,
    ) -> Watchlist {
        let effective_poll_interval_secs = m
            .poll_interval_secs
            .unwrap_or(self.default_poll_interval_secs);

        Watchlist {
            id: m.id,
            title: m.title,
            feed_url: m.feed_url,
            site_url: m.site_url,
            tag: m.tag,
            poll_interval_secs: m.poll_interval_secs,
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

fn map_entry(e: entries::Model, wl: &watchlists::Model) -> Entry {
    Entry {
        id: e.id,
        watchlist_id: e.watchlist_id,
        watchlist_title: wl.title.clone(),
        watchlist_tag: wl.tag.clone(),
        guid: e.guid,
        title: e.title,
        entry_url: e.entry_url,
        download_url: e.download_url,
        payload_kind: PayloadKind::from_db(&e.payload_kind),
        size_bytes: e.size_bytes,
        seeders: e.seeders,
        peers: e.peers,
        category: e.category,
        infohash: e.infohash,
        summary: e.summary,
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
