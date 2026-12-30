use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};
use tokio_util::task::TaskTracker;

/// A unit of periodic work executed on each timer interval until graceful cancellation is signaled.
pub trait PeriodicTask: Send + 'static {
    fn run_tick(&mut self) -> impl Future<Output = ()> + Send;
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

    pub fn child_token(&self) -> CancellationToken {
        self.cancel.child_token()
    }

    /// Spawns a tracked background task on this set's [`TaskTracker`].
    pub fn spawn<F>(&self, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.tracker.spawn(future);
    }

    /// Spawns a periodic background worker that executes `task.run_tick()` every `interval`
    /// (waiting one full interval before the first tick) until cancelled.
    pub fn spawn_periodic(
        &self,
        name: &'static str,
        interval: Duration,
        mut task: impl PeriodicTask,
    ) {
        let cancel = self.cancel.clone();
        self.tracker.spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;

            while cancel.run_until_cancelled(ticker.tick()).await.is_some() {
                task.run_tick().await;
            }
            tracing::info!(worker = name, "stopped background worker");
        });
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct CounterTask {
        ticks: Arc<AtomicUsize>,
    }

    impl PeriodicTask for CounterTask {
        async fn run_tick(&mut self) {
            self.ticks.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn periodic_worker_ticks_on_interval_and_drains_on_cancel() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let shutdown = CancellationToken::new();
        let workers = WorkerSet::new(shutdown.clone());

        workers.spawn_periodic(
            "test-counter",
            Duration::from_millis(15),
            CounterTask {
                ticks: Arc::clone(&ticks),
            },
        );

        tokio::time::timeout(Duration::from_secs(1), async {
            while ticks.load(Ordering::SeqCst) < 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("periodic worker should execute after interval");

        shutdown.cancel();
        workers.wait(Duration::from_secs(1)).await;
    }
}
