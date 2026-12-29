use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use rand::RngExt;
use serde::Serialize;
use tokio::sync::{Notify, Semaphore, broadcast};
use tokio::task::JoinSet;

use super::fetcher::{FeedFetcher, FetchError, FetchResult};
use crate::config::{PollingConfig, RetentionConfig};
use crate::domain::{DueWatchlist, PollOutcome, PollOutcomeKind, PollRecord};
use crate::metrics::MetricsRegistry;
use crate::storage::Store;

#[derive(Debug, Clone, Serialize)]
pub struct PollEvent {
    pub polled: usize,
}

#[derive(Clone)]
pub struct PollerHandle {
    wake: Arc<Notify>,
    metrics: MetricsRegistry,
    events: broadcast::Sender<PollEvent>,
}

impl PollerHandle {
    pub fn new() -> Self {
        Self::with_metrics(MetricsRegistry::new())
    }

    pub fn with_metrics(metrics: MetricsRegistry) -> Self {
        let (events, _) = broadcast::channel(32);
        Self {
            wake: Arc::new(Notify::new()),
            metrics,
            events,
        }
    }

    pub fn trigger_now(&self) {
        self.wake.notify_one();
    }

    pub fn metrics(&self) -> &MetricsRegistry {
        &self.metrics
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PollEvent> {
        self.events.subscribe()
    }

    pub fn notify_polled(&self, polled: usize) {
        let _ = self.events.send(PollEvent { polled });
    }
}

impl Default for PollerHandle {
    fn default() -> Self {
        Self::new()
    }
}

pub fn spawn_background_workers(
    store: Store,
    fetcher: FeedFetcher,
    polling_cfg: PollingConfig,
    retention_cfg: RetentionConfig,
) -> PollerHandle {
    spawn_background_workers_with_metrics(
        store,
        fetcher,
        polling_cfg,
        retention_cfg,
        MetricsRegistry::new(),
    )
}

pub fn spawn_background_workers_with_metrics(
    store: Store,
    fetcher: FeedFetcher,
    polling_cfg: PollingConfig,
    retention_cfg: RetentionConfig,
    metrics: MetricsRegistry,
) -> PollerHandle {
    let handle = PollerHandle::with_metrics(metrics);

    if polling_cfg.enabled {
        let poll_store = store.clone();
        let poll_fetcher = fetcher;
        let poll_handle = handle.clone();
        tokio::spawn(async move {
            run_poller_loop(poll_store, poll_fetcher, polling_cfg, poll_handle).await;
        });
    } else {
        tracing::info!("background feed polling disabled by configuration");
    }

    if retention_cfg.enabled {
        let ret_store = store;
        let ret_metrics = handle.metrics.clone();
        tokio::spawn(async move {
            run_retention_loop(ret_store, retention_cfg, ret_metrics).await;
        });
    }

    handle
}

async fn run_poller_loop(
    store: Store,
    fetcher: FeedFetcher,
    cfg: PollingConfig,
    handle: PollerHandle,
) {
    let semaphore = Arc::new(Semaphore::new(cfg.concurrency.into_inner()));
    let mut ticker = tokio::time::interval(Duration::from_secs(cfg.tick_secs.into_inner()));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    tracing::info!(
        default_interval_secs = cfg.default_interval_secs.as_secs(),
        tick_secs = cfg.tick_secs.into_inner(),
        concurrency = cfg.concurrency.into_inner(),
        "started feed poller"
    );

    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = handle.wake.notified() => {}
        }

        match poll_due_batch_with_metrics(
            &store,
            &fetcher,
            &cfg,
            &semaphore,
            Some(handle.metrics()),
        )
        .await
        {
            Ok(polled) if polled > 0 => {
                refresh_db_metrics_snapshot(&store, handle.metrics()).await;
                handle.notify_polled(polled);
            }
            Ok(_) => {}
            Err(err) => tracing::error!(error = %err, "error while polling due watchlists"),
        }
    }
}

async fn refresh_db_metrics_snapshot(store: &Store, metrics: &MetricsRegistry) {
    match tokio::try_join!(store.list_watchlists(), store.entry_counts()) {
        Ok((watchlists, counts)) => {
            metrics.update_db_snapshot(store.backend_name(), watchlists, counts);
        }
        Err(err) => {
            tracing::warn!(error = %err, "failed to refresh database metrics snapshot");
        }
    }
}

pub async fn poll_due_batch(
    store: &Store,
    fetcher: &FeedFetcher,
    cfg: &PollingConfig,
    semaphore: &Arc<Semaphore>,
) -> anyhow::Result<usize> {
    poll_due_batch_with_metrics(store, fetcher, cfg, semaphore, None).await
}

pub async fn poll_due_batch_with_metrics(
    store: &Store,
    fetcher: &FeedFetcher,
    cfg: &PollingConfig,
    semaphore: &Arc<Semaphore>,
    metrics: Option<&MetricsRegistry>,
) -> anyhow::Result<usize> {
    let batch_limit = (cfg.concurrency.into_inner() as u64)
        .saturating_mul(4)
        .max(8);
    let due = store.list_due_watchlists(Utc::now(), batch_limit).await?;
    if due.is_empty() {
        return Ok(0);
    }

    let count = due.len();
    let mut tasks = JoinSet::new();

    for wl in due {
        let permit = semaphore.clone().acquire_owned().await?;
        let st = store.clone();
        let ft = fetcher.clone();
        let c = cfg.clone();
        let m = metrics.cloned();

        tasks.spawn(async move {
            let _permit = permit;
            poll_single_watchlist(&st, &ft, &c, &wl, m.as_ref()).await;
        });
    }

    while let Some(join_res) = tasks.join_next().await {
        if let Err(err) = join_res {
            tracing::error!(error = %err, "poller task panicked");
        }
    }

    Ok(count)
}

pub async fn poll_single_watchlist(
    store: &Store,
    fetcher: &FeedFetcher,
    cfg: &PollingConfig,
    wl: &DueWatchlist,
    metrics: Option<&MetricsRegistry>,
) {
    let started = Instant::now();
    let polled_at = Utc::now();
    let base_interval = i64::from(wl.effective_poll_interval.as_secs());

    let res = fetcher.fetch(wl.url.expose_secret(), &wl.cache).await;
    let elapsed = started.elapsed();

    let (next_delay_secs, outcome) = match res {
        Ok(FetchResult::NotModified) => {
            tracing::debug!(watchlist_id = wl.id, title = %wl.title, "feed not modified (304)");
            (base_interval, PollOutcome::NotModified)
        }
        Ok(FetchResult::Fetched { feed, cache }) => {
            (base_interval, PollOutcome::Fetched { feed, cache })
        }
        Err(err) => {
            let retry_hint = match &err {
                FetchError::HttpStatus {
                    retry_after_secs, ..
                } => *retry_after_secs,
                _ => None,
            };
            let backoff_secs = compute_backoff_secs(
                base_interval,
                wl.consecutive_failures.saturating_add(1),
                cfg.max_backoff_secs.into_inner(),
                retry_hint,
            );
            tracing::warn!(
                watchlist_id = wl.id,
                title = %wl.title,
                error = %err,
                backoff_secs,
                "feed poll failed"
            );
            (
                backoff_secs,
                PollOutcome::Failed {
                    error: err.to_string(),
                },
            )
        }
    };

    let record = PollRecord {
        polled_at,
        next_poll_at: polled_at + jittered_delta(next_delay_secs, cfg.jitter_ratio.into_inner()),
        outcome,
    };
    let kind = record.outcome.kind();

    match store.record_poll_outcome(wl.id, record).await {
        Ok(inserted) => {
            if let Some(m) = metrics {
                m.record_poll(kind, elapsed, inserted as u64);
            }
            if inserted > 0 {
                tracing::info!(
                    watchlist_id = wl.id,
                    title = %wl.title,
                    new_entries = inserted,
                    "imported new feed entries"
                );
            }
        }
        Err(err) => {
            if let Some(m) = metrics {
                m.record_poll(PollOutcomeKind::Error, elapsed, 0);
            }
            tracing::error!(
                watchlist_id = wl.id,
                title = %wl.title,
                error = %err,
                "failed to persist poll outcome"
            );
        }
    }
}

fn jittered_delta(base_secs: i64, jitter_ratio: f64) -> TimeDelta {
    if jitter_ratio <= 0.0 {
        return TimeDelta::seconds(base_secs.max(1));
    }
    let factor = rand::rng().random_range((1.0 - jitter_ratio)..=(1.0 + jitter_ratio));
    let secs = ((base_secs as f64) * factor).round() as i64;
    TimeDelta::seconds(secs.max(1))
}

fn compute_backoff_secs(
    base_interval: i64,
    failures: i32,
    max_backoff_secs: i64,
    retry_after_secs: Option<i64>,
) -> i64 {
    let shift = (failures.saturating_sub(1)).clamp(0, 8) as u32;
    let exp = base_interval.saturating_mul(1_i64 << shift);
    let capped = exp.min(max_backoff_secs.max(base_interval));
    match retry_after_secs {
        Some(ra) => capped.max(ra).min(max_backoff_secs.max(ra)),
        None => capped,
    }
}

async fn run_retention_loop(store: Store, cfg: RetentionConfig, metrics: MetricsRegistry) {
    let mut ticker =
        tokio::time::interval(Duration::from_secs(cfg.sweep_interval_secs.into_inner()));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        ticker.tick().await;
        let max_entries = cfg.max_entries_per_watchlist.into_inner();
        match store.prune_excess_entries(max_entries).await {
            Ok(report) if report.entries_pruned > 0 || report.tombstones_pruned > 0 => {
                if report.entries_pruned > 0 {
                    metrics.record_retention_pruned(report.entries_pruned);
                    refresh_db_metrics_snapshot(&store, &metrics).await;
                }
                tracing::info!(
                    entries_pruned = report.entries_pruned,
                    tombstones_pruned = report.tombstones_pruned,
                    max_entries_per_watchlist = max_entries,
                    "pruned excess watchlist entries and tombstones"
                );
            }
            Ok(_) => {}
            Err(err) => {
                tracing::error!(error = %err, "retention prune sweep failed");
            }
        }
    }
}
