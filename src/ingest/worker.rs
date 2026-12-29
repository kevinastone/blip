use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::sync::Notify;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};
use tokio_util::task::TaskTracker;

/// A unit of periodic work executed on each timer tick (or explicit wake notification) until
/// graceful cancellation is signaled.
pub trait PeriodicTask: Send + 'static {
    fn run_tick(&mut self, cancel: &CancellationToken) -> impl Future<Output = ()> + Send;
}

pub struct PeriodicBuilder<'a> {
    workers: &'a WorkerSet,
    name: &'static str,
    interval: Duration,
    wake: Option<Arc<Notify>>,
    immediate_first_tick: bool,
}

impl<'a> PeriodicBuilder<'a> {
    /// Wakes the worker out-of-band whenever `wake.notify_one()` is called, in addition to the
    /// periodic timer interval.
    pub fn wake_on(mut self, wake: Arc<Notify>) -> Self {
        self.wake = Some(wake);
        self
    }

    /// Runs an immediate tick on startup before waiting for the first `interval` to elapse.
    pub fn immediate_first_tick(mut self) -> Self {
        self.immediate_first_tick = true;
        self
    }

    pub fn spawn<T: PeriodicTask>(self, task: T) {
        let cancel = self.workers.cancel.clone();
        let name = self.name;
        let interval = self.interval;
        let wake = self.wake;
        let immediate_first_tick = self.immediate_first_tick;

        self.workers.tracker.spawn(run_periodic_loop(
            name,
            interval,
            wake,
            immediate_first_tick,
            cancel,
            task,
        ));
    }
}

async fn run_periodic_loop<T: PeriodicTask>(
    name: &'static str,
    interval: Duration,
    wake: Option<Arc<Notify>>,
    immediate_first_tick: bool,
    cancel: CancellationToken,
    mut task: T,
) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    if !immediate_first_tick {
        ticker.tick().await;
    }

    loop {
        tokio::select! {
            biased;
            () = cancel.cancelled() => {
                tracing::info!(worker = name, "stopping background worker");
                break;
            }
            _ = ticker.tick() => {}
            () = notified_or_pending(wake.as_deref()) => {}
        }

        task.run_tick(&cancel).await;

        if cancel.is_cancelled() {
            tracing::info!(
                worker = name,
                "stopping background worker after draining tick"
            );
            break;
        }
    }
}

async fn notified_or_pending(wake: Option<&Notify>) {
    match wake {
        Some(notify) => notify.notified().await,
        None => std::future::pending().await,
    }
}

/// Tracks spawned background workers tied to a shared [`CancellationToken`].
#[derive(Clone)]
pub struct WorkerSet {
    tracker: TaskTracker,
    cancel: CancellationToken,
}

impl WorkerSet {
    pub fn new(cancel: CancellationToken) -> Self {
        Self {
            tracker: TaskTracker::new(),
            cancel,
        }
    }

    /// Configures and spawns a periodic background worker tracked by this [`TaskTracker`].
    ///
    /// By default, the worker waits one `interval` before running its first timer tick (unless
    /// woken earlier via [`PeriodicBuilder::wake_on`] or opted into
    /// [`PeriodicBuilder::immediate_first_tick`]).
    pub fn periodic(&self, name: &'static str, interval: Duration) -> PeriodicBuilder<'_> {
        PeriodicBuilder {
            workers: self,
            name,
            interval,
            wake: None,
            immediate_first_tick: false,
        }
    }

    /// Waits for the shared [`CancellationToken`] to fire, closes the [`TaskTracker`], and waits
    /// up to `drain_timeout` for all tracked workers to finish cleanly.
    pub async fn wait(&self, drain_timeout: Duration) {
        self.cancel.cancelled().await;
        self.tracker.close();
        if self.tracker.is_empty() {
            return;
        }

        if tokio::time::timeout(drain_timeout, self.tracker.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                remaining_workers = self.tracker.len(),
                timeout_secs = drain_timeout.as_secs(),
                "background workers exceeded drain timeout"
            );
        }
    }
}

/// Adapts a [`CancellationToken`] into a single-item [`tokio_stream::Stream`] so long-lived HTTP
/// streams (such as `/api/v1/events` SSE) can terminate cleanly on shutdown.
pub(crate) struct CancelStream(Option<Pin<Box<WaitForCancellationFutureOwned>>>);

impl CancelStream {
    pub(crate) fn new(token: CancellationToken) -> Self {
        Self(Some(Box::pin(token.cancelled_owned())))
    }
}

impl tokio_stream::Stream for CancelStream {
    type Item = ();

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(fut) = self.0.as_mut() else {
            return Poll::Ready(None);
        };
        match fut.as_mut().poll(cx) {
            Poll::Ready(()) => {
                self.0 = None;
                Poll::Ready(Some(()))
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct CounterTask {
        ticks: Arc<AtomicUsize>,
    }

    impl PeriodicTask for CounterTask {
        async fn run_tick(&mut self, _cancel: &CancellationToken) {
            self.ticks.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn periodic_worker_runs_on_wake_and_drains_on_cancel() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let wake = Arc::new(Notify::new());
        let shutdown = CancellationToken::new();
        let workers = WorkerSet::new(shutdown.clone());

        workers
            .periodic("test-counter", Duration::from_secs(3600))
            .wake_on(Arc::clone(&wake))
            .spawn(CounterTask {
                ticks: Arc::clone(&ticks),
            });

        // No immediate first tick by default.
        tokio::task::yield_now().await;
        assert_eq!(ticks.load(Ordering::SeqCst), 0);

        wake.notify_one();
        tokio::time::timeout(Duration::from_secs(1), async {
            while ticks.load(Ordering::SeqCst) < 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("worker should run on wake notification");

        shutdown.cancel();
        workers.wait(Duration::from_secs(1)).await;
        assert_eq!(ticks.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn periodic_worker_supports_immediate_first_tick() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let shutdown = CancellationToken::new();
        let workers = WorkerSet::new(shutdown.clone());

        workers
            .periodic("test-immediate", Duration::from_secs(3600))
            .immediate_first_tick()
            .spawn(CounterTask {
                ticks: Arc::clone(&ticks),
            });

        tokio::time::timeout(Duration::from_secs(1), async {
            while ticks.load(Ordering::SeqCst) < 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("worker should run immediate first tick");

        shutdown.cancel();
        workers.wait(Duration::from_secs(1)).await;
    }
}
