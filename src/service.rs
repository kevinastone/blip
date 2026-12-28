use std::sync::Arc;

use crate::config::{AppConfig, ReconcileMode, TargetKind};
use crate::dispatch::{DispatchReceipt, Dispatcher, TargetSummary};
use crate::domain::{
    BulkMarkReadInput, CreateWatchlistInput, Entry, EntryCounts, EntryFilter, EntryListPage,
    UpdateEntryInput, UpdateWatchlistInput, Watchlist,
};
use crate::error::{AppError, AppResult};
use crate::feeds::{FeedFetcher, ParsedFeed};
use crate::metrics::MetricsRegistry;
use crate::poller::PollerHandle;
use crate::store::{NewWatchlistRow, Store, fallback_title_for_url, normalize_url_str};

#[derive(Clone)]
pub struct AppService {
    store: Store,
    fetcher: FeedFetcher,
    dispatcher: Dispatcher,
    poller: PollerHandle,
    metrics: MetricsRegistry,
    config: Arc<AppConfig>,
}

impl AppService {
    pub fn new(
        store: Store,
        fetcher: FeedFetcher,
        dispatcher: Dispatcher,
        poller: PollerHandle,
        config: Arc<AppConfig>,
    ) -> Self {
        let metrics = poller.metrics().clone();
        Self {
            store,
            fetcher,
            dispatcher,
            poller,
            metrics,
            config,
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn metrics(&self) -> &MetricsRegistry {
        &self.metrics
    }

    pub fn backend_name(&self) -> &'static str {
        self.store.backend_name()
    }

    pub async fn ping_db(&self) -> AppResult<()> {
        self.store.ping().await
    }

    // --- Watchlists ---

    pub async fn list_watchlists(&self) -> AppResult<Vec<Watchlist>> {
        self.store.list_watchlists().await
    }

    pub async fn list_tags(&self) -> AppResult<Vec<String>> {
        self.store.list_tags().await
    }

    pub async fn get_watchlist(&self, id: i64) -> AppResult<Watchlist> {
        self.store
            .get_watchlist(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("watchlist {id} not found")))
    }

    pub async fn preview_feed(&self, feed_url: &str) -> AppResult<ParsedFeed> {
        self.fetcher.preview(feed_url).await
    }

    pub async fn create_watchlist(&self, input: CreateWatchlistInput) -> AppResult<Watchlist> {
        self.ensure_mutable_watchlists()?;

        let parsed = validate_http_url(&input.feed_url)?;
        if let Some(secs) = input.poll_interval_secs
            && secs < 30
        {
            return Err(AppError::Validation(
                "poll_interval_secs must be >= 30 (or omitted to inherit default)".to_string(),
            ));
        }

        let normalized_url = normalize_url_str(parsed.as_str());
        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| fallback_title_for_url(&normalized_url));

        let wl = self
            .store
            .create_watchlist(NewWatchlistRow {
                title,
                feed_url: normalized_url,
                site_url: input.site_url,
                tag: input.tag,
                poll_interval_secs: input.poll_interval_secs,
                enabled: input.enabled.unwrap_or(true),
                managed_by_config: false,
            })
            .await?;

        if wl.enabled {
            self.poller.trigger_now();
        }

        Ok(wl)
    }

    pub async fn update_watchlist(
        &self,
        id: i64,
        mut input: UpdateWatchlistInput,
    ) -> AppResult<Watchlist> {
        self.ensure_mutable_watchlists()?;

        if let Some(ref url_str) = input.feed_url {
            let parsed = validate_http_url(url_str)?;
            input.feed_url = Some(parsed.into());
        }

        let updated = self.store.update_watchlist(id, input).await?;
        if updated.enabled {
            self.poller.trigger_now();
        }
        Ok(updated)
    }

    pub async fn delete_watchlist(&self, id: i64) -> AppResult<()> {
        self.ensure_mutable_watchlists()?;

        let existing = self.get_watchlist(id).await?;
        if existing.managed_by_config {
            return Err(AppError::Conflict(
                "watchlist is managed by declarative config; remove it from your config file instead"
                    .to_string(),
            ));
        }

        if !self.store.delete_watchlist(id).await? {
            return Err(AppError::NotFound(format!("watchlist {id} not found")));
        }
        Ok(())
    }

    pub async fn refresh_watchlist(&self, id: i64) -> AppResult<()> {
        let _ = self.get_watchlist(id).await?;
        self.store.schedule_immediate_poll(Some(id)).await?;
        self.poller.trigger_now();
        Ok(())
    }

    pub async fn refresh_all_watchlists(&self) -> AppResult<u64> {
        let affected = self.store.schedule_immediate_poll(None).await?;
        self.poller.trigger_now();
        Ok(affected)
    }

    // --- Entries ---

    pub async fn list_entries(&self, filter: &EntryFilter) -> AppResult<EntryListPage> {
        self.store.list_entries(filter).await
    }

    pub async fn get_entry(&self, id: i64) -> AppResult<Entry> {
        self.store
            .get_entry(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("entry {id} not found")))
    }

    pub async fn update_entry(&self, id: i64, input: UpdateEntryInput) -> AppResult<Entry> {
        if input.is_read.is_none() && input.is_starred.is_none() {
            return self.get_entry(id).await;
        }
        self.store.update_entry(id, input).await
    }

    pub async fn bulk_mark_read(&self, input: &BulkMarkReadInput) -> AppResult<u64> {
        self.store.bulk_mark_read(input).await
    }

    pub async fn entry_counts(&self) -> AppResult<EntryCounts> {
        self.store.entry_counts().await
    }

    // --- Dispatch Targets ---

    pub fn list_targets(&self) -> Vec<TargetSummary> {
        self.dispatcher.list_targets()
    }

    pub fn matching_targets_for_entry(&self, entry: &Entry) -> Vec<TargetSummary> {
        self.dispatcher.matching_targets(entry)
    }

    pub async fn dispatch_entry(
        &self,
        entry_id: i64,
        target_id: &str,
    ) -> AppResult<(DispatchReceipt, Entry)> {
        let target = self
            .dispatcher
            .find_target(target_id.trim())
            .ok_or_else(|| AppError::NotFound(format!("dispatch target '{target_id}' not found")))?
            .clone();

        let mut entry = self.get_entry(entry_id).await?;
        let target_kind = match target.kind {
            TargetKind::Sabnzbd => "sabnzbd",
            TargetKind::Qbittorrent => "qbittorrent",
            TargetKind::Webhook => "webhook",
        };
        let message = match self.dispatcher.dispatch(&target, &entry).await {
            Ok(msg) => {
                self.metrics.record_dispatch(&target.id, target_kind, true);
                msg
            }
            Err(err) => {
                self.metrics.record_dispatch(&target.id, target_kind, false);
                return Err(err);
            }
        };

        let mut auto_marked_read = false;
        if target.auto_mark_read && !entry.is_read {
            entry = self
                .store
                .update_entry(
                    entry.id,
                    UpdateEntryInput {
                        is_read: Some(true),
                        is_starred: None,
                    },
                )
                .await?;
            auto_marked_read = true;
        }

        let receipt = DispatchReceipt {
            target_id: target.id,
            target_name: target.name,
            message,
            auto_marked_read,
        };
        Ok((receipt, entry))
    }

    fn ensure_mutable_watchlists(&self) -> AppResult<()> {
        if self.config.reconcile.mode == ReconcileMode::Strict {
            return Err(AppError::Conflict(
                "watchlists are read-only while reconcile.mode is 'strict'; update your declarative config file"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

fn validate_http_url(raw: &str) -> AppResult<url::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("feed_url cannot be empty".to_string()));
    }
    let parsed =
        url::Url::parse(trimmed).map_err(|e| AppError::Validation(format!("invalid URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::Validation(
            "URL must start with http:// or https://".to_string(),
        ));
    }
    Ok(parsed)
}
