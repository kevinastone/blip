use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::Serialize;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

use super::fetcher::FeedFetcher;
use super::schedule::build_poll_record;
use super::worker::WorkerSet;
use crate::config::PollingConfig;
use crate::domain::{PollOutcomeKind, PollableWatchlist};
use crate::error::AppResult;
use crate::metrics::MetricsRegistry;
use crate::storage::Store;

const DB_RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
pub struct PollEvent {
    pub polled: usize,
}

/// Per-watchlist task control channels encapsulating scheduled sleeps, manual wakeups,
/// transient retry backoffs, and task cancellation.
struct TaskSlot {
    wake: Notify,
    cancel: CancellationToken,
}

impl TaskSlot {
    fn new(cancel: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            wake: Notify::new(),
            cancel,
        })
    }

    fn wake(&self) {
        self.wake.notify_one();
    }

    fn stop(&self) {
        self.cancel.cancel();
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Sleeps until `delay` elapses or [`Self::wake`] is signaled, returning `None` if cancelled.
    async fn sleep_until_due(&self, delay: Duration) -> Option<()> {
        self.cancel
            .run_until_cancelled(async {
                tokio::select! {
                    () = self.wake.notified() => {}
                    () = tokio::time::sleep(delay) => {}
                }
            })
            .await
    }

    /// Waits for a transient retry backoff to elapse, returning `None` if cancelled.
    async fn retry_backoff(&self, delay: Duration) -> Option<()> {
        self.cancel
            .run_until_cancelled(tokio::time::sleep(delay))
            .await
    }
}

/// RAII guard that removes a finished task's slot from [`Supervisor`] unless a newer slot has
/// already taken its place.
struct SlotGuard {
    supervisor: Arc<Supervisor>,
    watchlist_id: i64,
    slot: Arc<TaskSlot>,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        if let Ok(mut tasks) = self.supervisor.tasks.lock()
            && tasks
                .get(&self.watchlist_id)
                .is_some_and(|current| Arc::ptr_eq(current, &self.slot))
        {
            tasks.remove(&self.watchlist_id);
        }
    }
}

struct Supervisor {
    poller: Poller,
    workers: WorkerSet,
    events: broadcast::Sender<PollEvent>,
    tasks: Mutex<HashMap<i64, Arc<TaskSlot>>>,
}

impl Supervisor {
    fn wake_or_spawn(self: &Arc<Self>, watchlist_id: i64) {
        let mut tasks = self.tasks.lock().expect("poller task map poisoned");
        if let Some(existing) = tasks.get(&watchlist_id) {
            existing.wake();
            return;
        }

        let slot = TaskSlot::new(self.workers.child_token());
        tasks.insert(watchlist_id, Arc::clone(&slot));
        drop(tasks);

        let guard = SlotGuard {
            supervisor: Arc::clone(self),
            watchlist_id,
            slot: Arc::clone(&slot),
        };
        let poller = self.poller.clone();
        let events = self.events.clone();

        self.workers.spawn(async move {
            let _guard = guard;
            let _ = run_watchlist_task(poller, watchlist_id, slot, events).await;
        });
    }

    fn stop(&self, watchlist_id: i64) {
        let removed = self
            .tasks
            .lock()
            .expect("poller task map poisoned")
            .remove(&watchlist_id);
        if let Some(slot) = removed {
            slot.stop();
        }
    }

    fn wake_all(&self) {
        let tasks = self.tasks.lock().expect("poller task map poisoned");
        for slot in tasks.values() {
            slot.wake();
        }
    }
}

#[derive(Clone)]
pub struct PollerHandle {
    events: broadcast::Sender<PollEvent>,
    supervisor: Option<Arc<Supervisor>>,
}

impl PollerHandle {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(32);
        Self {
            events,
            supervisor: None,
        }
    }

    /// Reconciles a watchlist's background task with its `enabled` state.
    pub fn sync_watchlist(&self, id: i64, enabled: bool) {
        if enabled {
            self.wake_watchlist(id);
        } else {
            self.stop_watchlist(id);
        }
    }

    /// Spawns or wakes a watchlist's background task so it immediately checks `next_poll_at`.
    pub fn wake_watchlist(&self, id: i64) {
        if let Some(supervisor) = &self.supervisor {
            supervisor.wake_or_spawn(id);
        }
    }

    /// Cancels and removes a watchlist's background task (on disable or delete).
    pub fn stop_watchlist(&self, id: i64) {
        if let Some(supervisor) = &self.supervisor {
            supervisor.stop(id);
        }
    }

    /// Wakes all active watchlist tasks so they immediately re-check `next_poll_at`.
    pub fn wake_all(&self) {
        if let Some(supervisor) = &self.supervisor {
            supervisor.wake_all();
        }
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

    /// Spawns one supervised background task per enabled watchlist on `workers`.
    pub async fn spawn(self, workers: &WorkerSet) -> anyhow::Result<PollerHandle> {
        let (events, _) = broadcast::channel(32);
        if !self.cfg.enabled {
            tracing::info!("background feed polling disabled by configuration");
            return Ok(PollerHandle {
                events,
                supervisor: None,
            });
        }

        let enabled_ids = self.store.list_enabled_watchlist_ids().await?;
        tracing::info!(
            watchlists = enabled_ids.len(),
            default_interval_secs = self.cfg.default_interval_secs.as_secs(),
            concurrency = self.cfg.concurrency.into_inner(),
            "started feed poller supervisor"
        );

        let supervisor = Arc::new(Supervisor {
            poller: self,
            workers: workers.clone(),
            events: events.clone(),
            tasks: Mutex::new(HashMap::with_capacity(enabled_ids.len())),
        });

        for id in enabled_ids {
            supervisor.wake_or_spawn(id);
        }

        Ok(PollerHandle {
            events,
            supervisor: Some(supervisor),
        })
    }

    /// Polls all currently due watchlists once (useful for deterministic tests).
    pub async fn poll_due_batch(&self) -> anyhow::Result<usize> {
        let due = self.store.list_due_watchlists(Utc::now()).await?;
        let count = due.len();
        for wl in &due {
            self.poll_watchlist(wl).await?;
        }
        Ok(count)
    }

    /// Fetches, parses, and persists a single watchlist poll outcome, returning the number of
    /// newly inserted entries.
    pub async fn poll_watchlist(&self, wl: &PollableWatchlist) -> AppResult<usize> {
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
                Ok(inserted)
            }
            Err(err) => {
                self.metrics.record_poll(PollOutcomeKind::Error, elapsed, 0);
                tracing::error!(
                    watchlist_id = wl.id,
                    title = %wl.title,
                    error = %err,
                    "failed to persist poll outcome"
                );
                Err(err)
            }
        }
    }

    async fn acquire_permit(&self, cancel: &CancellationToken) -> Option<OwnedSemaphorePermit> {
        cancel
            .run_until_cancelled(self.semaphore.clone().acquire_owned())
            .await?
            .ok()
    }
}

async fn run_watchlist_task(
    poller: Poller,
    watchlist_id: i64,
    slot: Arc<TaskSlot>,
    events: broadcast::Sender<PollEvent>,
) -> Option<()> {
    while !slot.is_cancelled() {
        let wl = match poller.store.get_pollable_watchlist(watchlist_id).await {
            Ok(Some(wl)) => wl,
            Ok(None) => return None,
            Err(err) => {
                tracing::warn!(
                    watchlist_id,
                    error = %err,
                    "failed to load watchlist state for polling; retrying"
                );
                slot.retry_backoff(DB_RETRY_DELAY).await?;
                continue;
            }
        };

        if let Some(delay) = wl.delay_until_due(Utc::now()) {
            slot.sleep_until_due(delay).await?;
            continue;
        }

        let permit = poller.acquire_permit(&slot.cancel).await?;
        let res = poller.poll_watchlist(&wl).await;
        drop(permit);

        match res {
            Ok(_) => {
                let _ = events.send(PollEvent { polled: 1 });
            }
            Err(_) => {
                slot.retry_backoff(DB_RETRY_DELAY).await?;
            }
        }
    }

    None
}
