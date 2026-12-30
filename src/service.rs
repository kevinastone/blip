use std::sync::Arc;

use crate::config::{AppConfig, ReconcileMode};
use crate::dispatch::{DispatchReceipt, Dispatcher, TargetSummary};
use crate::domain::{
    BulkMarkReadInput, Entry, EntryCounts, EntryFilter, EntryListPage, ParsedFeed,
    UpdateEntryInput, UpdateWatchlistInput, Watchlist, WatchlistSpec,
};
use crate::error::{AppError, AppResult};
use tokio_util::sync::CancellationToken;

use crate::ingest::{FeedFetcher, PollEvent, PollerHandle};
use crate::metrics::MetricsRegistry;
use crate::storage::Store;

#[derive(Clone)]
pub struct AppService {
    store: Store,
    fetcher: FeedFetcher,
    dispatcher: Dispatcher,
    poller: PollerHandle,
    metrics: MetricsRegistry,
    shutdown: CancellationToken,
    config: Arc<AppConfig>,
}

impl AppService {
    pub fn new(
        store: Store,
        fetcher: FeedFetcher,
        dispatcher: Dispatcher,
        poller: PollerHandle,
        metrics: MetricsRegistry,
        config: Arc<AppConfig>,
    ) -> Self {
        Self {
            store,
            fetcher,
            dispatcher,
            poller,
            metrics,
            shutdown: CancellationToken::new(),
            config,
        }
    }

    pub fn with_shutdown(mut self, shutdown: CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn metrics(&self) -> &MetricsRegistry {
        &self.metrics
    }

    pub fn subscribe_poll_events(&self) -> tokio::sync::broadcast::Receiver<PollEvent> {
        self.poller.subscribe()
    }

    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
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

    pub async fn preview_feed(&self, url: &str) -> AppResult<ParsedFeed> {
        self.fetcher.preview(url).await
    }

    pub async fn create_watchlist(&self, spec: WatchlistSpec) -> AppResult<Watchlist> {
        self.ensure_mutable_watchlists()?;

        let wl = self.store.create_watchlist(spec, false).await?;
        self.poller.sync_watchlist(wl.id, wl.enabled);
        Ok(wl)
    }

    pub async fn update_watchlist(
        &self,
        id: i64,
        input: UpdateWatchlistInput,
    ) -> AppResult<Watchlist> {
        self.ensure_mutable_watchlists()?;

        if input.modifies_config_fields() {
            let existing = self.get_watchlist(id).await?;
            if existing.managed_by_config {
                return Err(AppError::Conflict(
                    "watchlist is managed by declarative config; update it in your config file instead"
                        .to_string(),
                ));
            }
        }

        let updated = self.store.update_watchlist(id, input).await?;
        self.poller.sync_watchlist(updated.id, updated.enabled);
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
        self.poller.stop_watchlist(id);
        Ok(())
    }

    pub async fn refresh_watchlist(&self, id: i64) -> AppResult<()> {
        let wl = self.get_watchlist(id).await?;
        self.store.schedule_immediate_poll(Some(id)).await?;
        if wl.enabled {
            self.poller.wake_watchlist(id);
        }
        Ok(())
    }

    pub async fn refresh_all_watchlists(&self) -> AppResult<u64> {
        let affected = self.store.schedule_immediate_poll(None).await?;
        self.poller.wake_all();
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
        let target_kind = target.kind().as_str();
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
        if target.routing.auto_mark_read && !entry.is_read {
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
            target_id: target.id.into_inner(),
            target_name: target.name.into_inner(),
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
