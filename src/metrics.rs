use std::sync::{Arc, RwLock};
use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, MeterProvider as _, ObservableGauge};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use prometheus::{Registry, TextEncoder};

use crate::domain::{EntryCounts, PollOutcomeKind, Watchlist};

const POLL_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 25.0];
const HTTP_BUCKETS: &[f64] = &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5];

#[derive(Debug, Default)]
struct DbSnapshot {
    backend_name: Option<&'static str>,
    watchlists: Vec<Watchlist>,
    counts: EntryCounts,
}

struct MetricsInner {
    provider: SdkMeterProvider,
    prometheus_registry: Registry,
    db_snapshot: Arc<RwLock<DbSnapshot>>,
    poll_runs: Counter<u64>,
    poll_entries_discovered: Counter<u64>,
    retention_pruned_entries: Counter<u64>,
    poll_duration: Histogram<f64>,
    dispatch_total: Counter<u64>,
    http_requests: Counter<u64>,
    http_duration: Histogram<f64>,
    // Keep observable gauge registrations alive for the lifetime of the registry.
    _observable_gauges: Vec<ObservableGauge<u64>>,
    _observable_i64_gauges: Vec<ObservableGauge<i64>>,
}

#[derive(Clone)]
pub struct MetricsRegistry {
    inner: Arc<MetricsInner>,
}

impl Default for MetricsRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsRegistry {
    /// Creates an in-process OpenTelemetry meter provider backed by a Prometheus pull exporter.
    pub fn new() -> Self {
        Self::build(None).expect("in-memory Prometheus metrics registry should initialize")
    }

    /// Creates an OpenTelemetry meter provider with database backend resource metadata.
    pub fn with_backend(backend_name: &'static str) -> anyhow::Result<Self> {
        Self::build(Some(backend_name))
    }

    fn build(backend_name: Option<&'static str>) -> anyhow::Result<Self> {
        let prometheus_registry = Registry::new();
        let prometheus_exporter = opentelemetry_prometheus::exporter()
            .with_registry(prometheus_registry.clone())
            .scope_info_enabled(false)
            .without_target_info()
            .build()?;

        let mut resource_attrs = vec![
            KeyValue::new("service.name", "blip"),
            KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
        ];
        if let Some(backend) = backend_name {
            resource_attrs.push(KeyValue::new("database.backend", backend));
        }
        let resource = Resource::builder_empty()
            .with_attributes(resource_attrs)
            .build();

        let provider = SdkMeterProvider::builder()
            .with_resource(resource)
            .with_reader(prometheus_exporter)
            .build();
        let meter = provider.meter("blip");

        let poll_runs = meter
            .u64_counter("blip.poll.runs")
            .with_description("Total feed poll attempts by outcome.")
            .build();
        for kind in [
            PollOutcomeKind::Fetched,
            PollOutcomeKind::NotModified,
            PollOutcomeKind::Error,
        ] {
            poll_runs.add(0, &[KeyValue::new("outcome", kind.as_str())]);
        }

        let poll_entries_discovered = meter
            .u64_counter("blip.poll.entries_discovered")
            .with_description("Total new feed entries discovered across polls.")
            .build();
        poll_entries_discovered.add(0, &[]);

        let retention_pruned_entries = meter
            .u64_counter("blip.retention.pruned_entries")
            .with_description("Total excess read entries removed by window retention sweeps.")
            .build();
        retention_pruned_entries.add(0, &[]);

        let poll_duration = meter
            .f64_histogram("blip.poll.duration")
            .with_unit("s")
            .with_description("Feed poll fetch and parse duration in seconds.")
            .with_boundaries(POLL_BUCKETS.to_vec())
            .build();

        let dispatch_total = meter
            .u64_counter("blip.dispatch")
            .with_description("Total download target dispatch attempts by target and outcome.")
            .build();

        let http_requests = meter
            .u64_counter("blip.http.requests")
            .with_description("Total HTTP requests handled by method, route, and status.")
            .build();

        let http_duration = meter
            .f64_histogram("blip.http.request.duration")
            .with_unit("s")
            .with_description("HTTP request handling duration in seconds.")
            .with_boundaries(HTTP_BUCKETS.to_vec())
            .build();

        let db_snapshot = Arc::new(RwLock::new(DbSnapshot {
            backend_name,
            watchlists: Vec::new(),
            counts: EntryCounts::default(),
        }));

        let build_info = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.build.info")
                .with_description("Build and runtime information for blip.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read()
                        && let Some(backend) = guard.backend_name
                    {
                        observer.observe(
                            1,
                            &[
                                KeyValue::new("version", env!("CARGO_PKG_VERSION")),
                                KeyValue::new("database_backend", backend),
                            ],
                        );
                    }
                })
                .build()
        };

        let watchlists_total = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.watchlists.total")
                .with_description("Total number of configured watchlists.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        observer.observe(guard.watchlists.len() as u64, &[]);
                    }
                })
                .build()
        };

        let watchlists_enabled = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.watchlists.enabled")
                .with_description("Number of enabled watchlists.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        let count = guard.watchlists.iter().filter(|w| w.enabled).count() as u64;
                        observer.observe(count, &[]);
                    }
                })
                .build()
        };

        let watchlists_failing = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.watchlists.failing")
                .with_description("Number of enabled watchlists currently in an error state.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        let count = guard
                            .watchlists
                            .iter()
                            .filter(|w| w.enabled && w.poll.consecutive_failures > 0)
                            .count() as u64;
                        observer.observe(count, &[]);
                    }
                })
                .build()
        };

        let watchlist_consecutive_failures = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.watchlist.consecutive_failures")
                .with_description("Consecutive poll failures per watchlist.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        for wl in &guard.watchlists {
                            observer.observe(
                                wl.poll.consecutive_failures.max(0) as u64,
                                &[
                                    KeyValue::new("watchlist_id", wl.id.to_string()),
                                    KeyValue::new("title", wl.title.clone()),
                                    KeyValue::new("tag", wl.tag.clone().unwrap_or_default()),
                                ],
                            );
                        }
                    }
                })
                .build()
        };

        let watchlist_last_poll_timestamp = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .i64_observable_gauge("blip.watchlist.last_poll_timestamp")
                .with_unit("s")
                .with_description("Unix timestamp of the last completed poll per watchlist.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        for wl in &guard.watchlists {
                            if let Some(ts) = wl.poll.last_polled_at {
                                observer.observe(
                                    ts.timestamp(),
                                    &[
                                        KeyValue::new("watchlist_id", wl.id.to_string()),
                                        KeyValue::new("title", wl.title.clone()),
                                        KeyValue::new("tag", wl.tag.clone().unwrap_or_default()),
                                    ],
                                );
                            }
                        }
                    }
                })
                .build()
        };

        let entries_total = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.entries.total")
                .with_description("Number of stored feed entries by read status.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        let read_entries = guard.counts.total.saturating_sub(guard.counts.unread);
                        observer.observe(guard.counts.unread, &[KeyValue::new("status", "unread")]);
                        observer.observe(read_entries, &[KeyValue::new("status", "read")]);
                    }
                })
                .build()
        };

        let entries_starred = {
            let snap = Arc::clone(&db_snapshot);
            meter
                .u64_observable_gauge("blip.entries.starred")
                .with_description("Number of starred feed entries.")
                .with_callback(move |observer| {
                    if let Ok(guard) = snap.read() {
                        observer.observe(guard.counts.starred, &[]);
                    }
                })
                .build()
        };

        Ok(Self {
            inner: Arc::new(MetricsInner {
                provider,
                prometheus_registry,
                db_snapshot,
                poll_runs,
                poll_entries_discovered,
                retention_pruned_entries,
                poll_duration,
                dispatch_total,
                http_requests,
                http_duration,
                _observable_gauges: vec![
                    build_info,
                    watchlists_total,
                    watchlists_enabled,
                    watchlists_failing,
                    watchlist_consecutive_failures,
                    entries_total,
                    entries_starred,
                ],
                _observable_i64_gauges: vec![watchlist_last_poll_timestamp],
            }),
        })
    }

    /// Registers this registry's underlying `SdkMeterProvider` as the process-wide OpenTelemetry
    /// global meter provider.
    pub fn install_global(&self) {
        opentelemetry::global::set_meter_provider(self.inner.provider.clone());
    }

    /// Flushes and shuts down the underlying OpenTelemetry meter provider (important when OTLP
    /// push export is enabled).
    pub fn shutdown(&self) {
        if let Err(err) = self.inner.provider.shutdown() {
            tracing::warn!(error = %err, "failed to cleanly shut down OpenTelemetry meter provider");
        }
    }

    pub fn record_poll(&self, kind: PollOutcomeKind, duration: Duration, new_entries: u64) {
        let attrs = [KeyValue::new("outcome", kind.as_str())];
        self.inner.poll_runs.add(1, &attrs);
        if new_entries > 0 {
            self.inner.poll_entries_discovered.add(new_entries, &[]);
        }
        self.inner
            .poll_duration
            .record(duration.as_secs_f64(), &attrs);
    }

    pub fn record_retention_pruned(&self, pruned: u64) {
        if pruned > 0 {
            self.inner.retention_pruned_entries.add(pruned, &[]);
        }
    }

    pub fn record_dispatch(&self, target_id: &str, target_kind: &str, success: bool) {
        let outcome = if success { "success" } else { "error" };
        self.inner.dispatch_total.add(
            1,
            &[
                KeyValue::new("target_id", target_id.to_owned()),
                KeyValue::new("target_kind", target_kind.to_owned()),
                KeyValue::new("outcome", outcome),
            ],
        );
    }

    pub fn record_http_request(&self, method: &str, route: &str, status: u16, duration: Duration) {
        let attrs = [
            KeyValue::new("method", method.to_owned()),
            KeyValue::new("route", route.to_owned()),
            KeyValue::new("status", status.to_string()),
        ];
        self.inner.http_requests.add(1, &attrs);
        self.inner
            .http_duration
            .record(duration.as_secs_f64(), &attrs);
    }

    /// Updates the cached database state observed by OpenTelemetry `ObservableGauge` callbacks
    /// (used for both Prometheus scrapes and periodic OTLP exports).
    pub fn update_db_snapshot(
        &self,
        backend_name: &'static str,
        watchlists: Vec<Watchlist>,
        counts: EntryCounts,
    ) {
        if let Ok(mut guard) = self.inner.db_snapshot.write() {
            guard.backend_name = Some(backend_name);
            guard.watchlists = watchlists;
            guard.counts = counts;
        }
    }

    /// Refreshes the database gauge snapshot and renders all metrics in Prometheus text exposition
    /// format (`0.0.4`).
    pub fn render_prometheus(
        &self,
        backend_name: &'static str,
        watchlists: Vec<Watchlist>,
        counts: EntryCounts,
    ) -> anyhow::Result<String> {
        self.update_db_snapshot(backend_name, watchlists, counts);
        let metric_families = self.inner.prometheus_registry.gather();
        let encoder = TextEncoder::new();
        Ok(encoder.encode_to_string(&metric_families)?)
    }
}
