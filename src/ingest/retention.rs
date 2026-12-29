use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::worker::{PeriodicTask, WorkerSet};
use crate::config::RetentionConfig;
use crate::metrics::MetricsRegistry;
use crate::storage::Store;

pub struct RetentionWorker {
    store: Store,
    cfg: RetentionConfig,
    metrics: MetricsRegistry,
}

impl RetentionWorker {
    pub fn new(store: Store, cfg: RetentionConfig, metrics: MetricsRegistry) -> Self {
        Self {
            store,
            cfg,
            metrics,
        }
    }

    pub fn spawn(self, workers: &WorkerSet) {
        if !self.cfg.enabled {
            return;
        }
        let interval = Duration::from_secs(self.cfg.sweep_interval_secs.into_inner());
        workers.periodic("retention", interval).spawn(self);
    }

    pub async fn sweep_once(&self) {
        let max_entries = self.cfg.max_entries_per_watchlist.into_inner();
        match self.store.prune_excess_entries(max_entries).await {
            Ok(report) if report.entries_pruned > 0 || report.tombstones_pruned > 0 => {
                if report.entries_pruned > 0 {
                    self.metrics.record_retention_pruned(report.entries_pruned);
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

impl PeriodicTask for RetentionWorker {
    async fn run_tick(&mut self, _cancel: &CancellationToken) {
        self.sweep_once().await;
    }
}
