use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use rand::RngExt;
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;

use super::fetcher::{FeedFetcher, FetchError, FetchResult};
use crate::config::{PollingConfig, RetentionConfig};
use crate::domain::{PollOutcome, Watchlist};
use crate::metrics::MetricsRegistry;
use crate::storage::Store;

#[derive(Clone)]
pub struct PollerHandle {
    wake: Arc<Notify>,
    metrics: MetricsRegistry,
}

impl PollerHandle {
    pub fn new() -> Self {
        Self {
            wake: Arc::new(Notify::new()),
            metrics: MetricsRegistry::new(),
        }
    }

    pub fn trigger_now(&self) {
        self.wake.notify_one();
    }

    pub fn metrics(&self) -> &MetricsRegistry {
        &self.metrics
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
    let handle = PollerHandle::new();

    if polling_cfg.enabled {
        let poll_store = store.clone();
        let poll_fetcher = fetcher;
        let wake = handle.wake.clone();
        let poll_metrics = handle.metrics.clone();
        tokio::spawn(async move {
            run_poller_loop(poll_store, poll_fetcher, polling_cfg, wake, poll_metrics).await;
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
    wake: Arc<Notify>,
    metrics: MetricsRegistry,
) {
    let semaphore = Arc::new(Semaphore::new(cfg.concurrency));
    let mut ticker = tokio::time::interval(Duration::from_secs(cfg.tick_secs));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    tracing::info!(
        default_interval_secs = cfg.default_interval_secs,
        tick_secs = cfg.tick_secs,
        concurrency = cfg.concurrency,
        "started feed poller"
    );

    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = wake.notified() => {}
        }

        if let Err(err) =
            poll_due_batch_with_metrics(&store, &fetcher, &cfg, &semaphore, Some(&metrics)).await
        {
            tracing::error!(error = %err, "error while polling due watchlists");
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
    let batch_limit = (cfg.concurrency as u64).saturating_mul(4).max(8);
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
            poll_single_watchlist_with_metrics(&st, &ft, &c, &wl, m.as_ref()).await;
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
    wl: &Watchlist,
) {
    poll_single_watchlist_with_metrics(store, fetcher, cfg, wl, None).await;
}

async fn poll_single_watchlist_with_metrics(
    store: &Store,
    fetcher: &FeedFetcher,
    cfg: &PollingConfig,
    wl: &Watchlist,
    metrics: Option<&MetricsRegistry>,
) {
    let started = Instant::now();
    let polled_at = Utc::now();
    let base_interval = i64::from(wl.effective_poll_interval_secs.as_secs());

    let res = fetcher
        .fetch(
            wl.feed_url.expose_secret(),
            wl.etag.as_deref(),
            wl.last_modified.as_deref(),
        )
        .await;
    let elapsed = started.elapsed();

    let (outcome, kind) = match res {
        Ok(FetchResult::NotModified) => {
            let next_poll_at = polled_at + jittered_delta(base_interval, cfg.jitter_ratio);
            tracing::debug!(watchlist_id = wl.id, title = %wl.title, "feed not modified (304)");
            (
                PollOutcome::NotModified {
                    polled_at,
                    next_poll_at,
                },
                "not_modified",
            )
        }
        Ok(FetchResult::Fetched {
            feed,
            etag,
            last_modified,
        }) => {
            let next_poll_at = polled_at + jittered_delta(base_interval, cfg.jitter_ratio);
            (
                PollOutcome::Success {
                    discovered_title: feed.title,
                    site_url: feed.site_url,
                    etag,
                    last_modified,
                    entries: feed.entries,
                    polled_at,
                    next_poll_at,
                },
                "fetched",
            )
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
                cfg.max_backoff_secs,
                retry_hint,
            );
            let next_poll_at = polled_at + jittered_delta(backoff_secs, cfg.jitter_ratio);
            tracing::warn!(
                watchlist_id = wl.id,
                title = %wl.title,
                error = %err,
                backoff_secs,
                "feed poll failed"
            );
            (
                PollOutcome::Failure {
                    error: err.to_string(),
                    polled_at,
                    next_poll_at,
                },
                "error",
            )
        }
    };

    match store.record_poll_outcome(wl.id, outcome).await {
        Ok(inserted) => {
            if let Some(m) = metrics {
                match kind {
                    "fetched" => m.record_poll_fetched(elapsed, inserted as u64),
                    "not_modified" => m.record_poll_not_modified(elapsed),
                    _ => m.record_poll_error(elapsed),
                }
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
                m.record_poll_error(elapsed);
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
    let mut ticker = tokio::time::interval(Duration::from_secs(cfg.sweep_interval_secs));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        ticker.tick().await;
        match store
            .prune_excess_entries(cfg.max_entries_per_watchlist)
            .await
        {
            Ok(report) if report.entries_pruned > 0 || report.tombstones_pruned > 0 => {
                if report.entries_pruned > 0 {
                    metrics.record_retention_pruned(report.entries_pruned);
                }
                tracing::info!(
                    entries_pruned = report.entries_pruned,
                    tombstones_pruned = report.tombstones_pruned,
                    max_entries_per_watchlist = cfg.max_entries_per_watchlist,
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
