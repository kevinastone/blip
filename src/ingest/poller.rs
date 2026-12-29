use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::Serialize;
use tokio::sync::{Notify, Semaphore, broadcast};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::fetcher::FeedFetcher;
use super::schedule::build_poll_record;
use super::worker::{PeriodicTask, WorkerSet};
use crate::config::PollingConfig;
use crate::domain::{DueWatchlist, PollOutcomeKind};
use crate::metrics::MetricsRegistry;
use crate::storage::Store;

#[derive(Debug, Clone, Serialize)]
pub struct PollEvent {
    pub polled: usize,
}

#[derive(Clone)]
pub struct PollerHandle {
    wake: Arc<Notify>,
    events: broadcast::Sender<PollEvent>,
}

impl PollerHandle {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(32);
        Self {
            wake: Arc::new(Notify::new()),
            events,
        }
    }

    pub fn trigger_now(&self) {
        self.wake.notify_one();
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

#[derive(Clone)]
pub struct Poller {
    store: Store,
    fetcher: FeedFetcher,
    cfg: PollingConfig,
    semaphore: Arc<Semaphore>,
    metrics: MetricsRegistry,
}

impl Poller {
    pub fn new(
        store: Store,
        fetcher: FeedFetcher,
        cfg: PollingConfig,
        metrics: MetricsRegistry,
    ) -> Self {
        let semaphore = Arc::new(Semaphore::new(cfg.concurrency.into_inner()));
        Self {
            store,
            fetcher,
            cfg,
            semaphore,
            metrics,
        }
    }

    pub fn spawn(self, workers: &WorkerSet) -> PollerHandle {
        let handle = PollerHandle::new();
        if self.cfg.enabled {
            tracing::info!(
                default_interval_secs = self.cfg.default_interval_secs.as_secs(),
                tick_secs = self.cfg.tick_secs.into_inner(),
                concurrency = self.cfg.concurrency.into_inner(),
                "started feed poller"
            );
            let interval = Duration::from_secs(self.cfg.tick_secs.into_inner());
            workers
                .periodic("poller", interval)
                .wake_on(Arc::clone(&handle.wake))
                .spawn(PollerWorker {
                    poller: self,
                    handle: handle.clone(),
                });
        } else {
            tracing::info!("background feed polling disabled by configuration");
        }
        handle
    }

    pub async fn poll_due_batch(&self) -> anyhow::Result<usize> {
        self.poll_due_batch_until(&CancellationToken::new()).await
    }

    async fn poll_due_batch_until(&self, cancel: &CancellationToken) -> anyhow::Result<usize> {
        let batch_limit = (self.cfg.concurrency.into_inner() as u64)
            .saturating_mul(4)
            .max(8);
        let due = self
            .store
            .list_due_watchlists(Utc::now(), batch_limit)
            .await?;
        if due.is_empty() {
            return Ok(0);
        }

        let mut tasks = JoinSet::new();
        let mut spawned = 0;

        for wl in due {
            if cancel.is_cancelled() {
                break;
            }
            let permit = tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                res = self.semaphore.clone().acquire_owned() => res?,
            };
            let poller = self.clone();
            spawned += 1;
            tasks.spawn(async move {
                let _permit = permit;
                poller.poll_watchlist(&wl).await;
            });
        }

        while let Some(join_res) = tasks.join_next().await {
            if let Err(err) = join_res {
                tracing::error!(error = %err, "poller task panicked");
            }
        }

        Ok(spawned)
    }

    pub async fn poll_watchlist(&self, wl: &DueWatchlist) {
        let started = Instant::now();
        let polled_at = Utc::now();
        let result = self.fetcher.fetch(wl.url.expose_secret(), &wl.cache).await;
        let elapsed = started.elapsed();

        let record = build_poll_record(wl, &self.cfg, polled_at, result);
        let kind = record.outcome.kind();

        match self.store.record_poll_outcome(wl.id, record).await {
            Ok(inserted) => {
                self.metrics.record_poll(kind, elapsed, inserted as u64);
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
                self.metrics.record_poll(PollOutcomeKind::Error, elapsed, 0);
                tracing::error!(
                    watchlist_id = wl.id,
                    title = %wl.title,
                    error = %err,
                    "failed to persist poll outcome"
                );
            }
        }
    }
}

struct PollerWorker {
    poller: Poller,
    handle: PollerHandle,
}

impl PeriodicTask for PollerWorker {
    async fn run_tick(&mut self, cancel: &CancellationToken) {
        match self.poller.poll_due_batch_until(cancel).await {
            Ok(polled) if polled > 0 => self.handle.notify_polled(polled),
            Ok(_) => {}
            Err(err) => tracing::error!(error = %err, "error while polling due watchlists"),
        }
    }
}
