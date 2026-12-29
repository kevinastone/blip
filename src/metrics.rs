use std::collections::BTreeMap;
use std::fmt::{Display, Write as _};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::domain::{EntryCounts, PollOutcomeKind, Watchlist};

const POLL_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 25.0];
const HTTP_BUCKETS: &[f64] = &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5];

#[derive(Debug, Default)]
struct HistogramState {
    buckets: Vec<(f64, u64)>,
    count: u64,
    sum: f64,
}

impl HistogramState {
    fn new(bounds: &[f64]) -> Self {
        Self {
            buckets: bounds.iter().map(|&b| (b, 0)).collect(),
            count: 0,
            sum: 0.0,
        }
    }

    fn observe(&mut self, value: f64) {
        self.count += 1;
        self.sum += value;
        for (bound, count) in &mut self.buckets {
            if value <= *bound {
                *count += 1;
            }
        }
    }
}

struct MetricsInner {
    poll_fetched: AtomicU64,
    poll_not_modified: AtomicU64,
    poll_errors: AtomicU64,
    poll_entries_discovered: AtomicU64,
    retention_pruned: AtomicU64,
    poll_duration: Mutex<HistogramState>,
    http_duration: Mutex<HistogramState>,
    dispatch_counts: Mutex<BTreeMap<(String, String, &'static str), u64>>,
    http_requests: Mutex<BTreeMap<(String, String, u16), u64>>,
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
    pub fn new() -> Self {
        Self {
            inner: Arc::new(MetricsInner {
                poll_fetched: AtomicU64::new(0),
                poll_not_modified: AtomicU64::new(0),
                poll_errors: AtomicU64::new(0),
                poll_entries_discovered: AtomicU64::new(0),
                retention_pruned: AtomicU64::new(0),
                poll_duration: Mutex::new(HistogramState::new(POLL_BUCKETS)),
                http_duration: Mutex::new(HistogramState::new(HTTP_BUCKETS)),
                dispatch_counts: Mutex::new(BTreeMap::new()),
                http_requests: Mutex::new(BTreeMap::new()),
            }),
        }
    }

    pub fn record_poll(&self, kind: PollOutcomeKind, duration: Duration, new_entries: u64) {
        let counter = match kind {
            PollOutcomeKind::Fetched => &self.inner.poll_fetched,
            PollOutcomeKind::NotModified => &self.inner.poll_not_modified,
            PollOutcomeKind::Error => &self.inner.poll_errors,
        };
        counter.fetch_add(1, Ordering::Relaxed);

        if new_entries > 0 {
            self.inner
                .poll_entries_discovered
                .fetch_add(new_entries, Ordering::Relaxed);
        }
        if let Ok(mut hist) = self.inner.poll_duration.lock() {
            hist.observe(duration.as_secs_f64());
        }
    }

    pub fn record_retention_pruned(&self, pruned: u64) {
        if pruned > 0 {
            self.inner
                .retention_pruned
                .fetch_add(pruned, Ordering::Relaxed);
        }
    }

    pub fn record_dispatch(&self, target_id: &str, target_kind: &str, success: bool) {
        let outcome = if success { "success" } else { "error" };
        if let Ok(mut map) = self.inner.dispatch_counts.lock() {
            *map.entry((target_id.to_string(), target_kind.to_string(), outcome))
                .or_insert(0) += 1;
        }
    }

    pub fn record_http_request(&self, method: &str, route: &str, status: u16, duration: Duration) {
        if let Ok(mut map) = self.inner.http_requests.lock() {
            *map.entry((method.to_string(), route.to_string(), status))
                .or_insert(0) += 1;
        }
        if let Ok(mut hist) = self.inner.http_duration.lock() {
            hist.observe(duration.as_secs_f64());
        }
    }

    /// Renders all metrics in Prometheus text exposition format (`0.0.4`).
    pub fn render_prometheus(
        &self,
        backend_name: &str,
        watchlists: &[Watchlist],
        counts: &EntryCounts,
    ) -> String {
        let mut out = String::with_capacity(4096);

        write_metric_header(
            &mut out,
            "blip_build_info",
            "gauge",
            "Build and runtime information for blip.",
        );
        let _ = writeln!(
            out,
            "blip_build_info{{version=\"{}\",database_backend=\"{}\"}} 1",
            escape_label(env!("CARGO_PKG_VERSION")),
            escape_label(backend_name),
        );

        let total_watchlists = watchlists.len();
        let enabled_watchlists = watchlists.iter().filter(|w| w.enabled).count();
        let failing_watchlists = watchlists
            .iter()
            .filter(|w| w.enabled && w.poll.consecutive_failures > 0)
            .count();

        write_scalar_metric(
            &mut out,
            "blip_watchlists_total",
            "gauge",
            "Total number of configured watchlists.",
            total_watchlists,
        );
        write_scalar_metric(
            &mut out,
            "blip_watchlists_enabled",
            "gauge",
            "Number of enabled watchlists.",
            enabled_watchlists,
        );
        write_scalar_metric(
            &mut out,
            "blip_watchlists_failing",
            "gauge",
            "Number of enabled watchlists currently in an error state.",
            failing_watchlists,
        );

        if !watchlists.is_empty() {
            write_metric_header(
                &mut out,
                "blip_watchlist_consecutive_failures",
                "gauge",
                "Consecutive poll failures per watchlist.",
            );
            for wl in watchlists {
                write_watchlist_metric(
                    &mut out,
                    "blip_watchlist_consecutive_failures",
                    wl,
                    wl.poll.consecutive_failures,
                );
            }

            let polled: Vec<&Watchlist> = watchlists
                .iter()
                .filter(|w| w.poll.last_polled_at.is_some())
                .collect();
            if !polled.is_empty() {
                write_metric_header(
                    &mut out,
                    "blip_watchlist_last_poll_timestamp_seconds",
                    "gauge",
                    "Unix timestamp of the last completed poll per watchlist.",
                );
                for wl in polled {
                    if let Some(ts) = wl.poll.last_polled_at {
                        write_watchlist_metric(
                            &mut out,
                            "blip_watchlist_last_poll_timestamp_seconds",
                            wl,
                            ts.timestamp(),
                        );
                    }
                }
            }
        }

        let read_entries = counts.total.saturating_sub(counts.unread);
        write_metric_header(
            &mut out,
            "blip_entries_total",
            "gauge",
            "Number of stored feed entries by read status.",
        );
        let _ = writeln!(
            out,
            "blip_entries_total{{status=\"unread\"}} {}",
            counts.unread
        );
        let _ = writeln!(out, "blip_entries_total{{status=\"read\"}} {read_entries}");

        write_scalar_metric(
            &mut out,
            "blip_entries_starred",
            "gauge",
            "Number of starred feed entries.",
            counts.starred,
        );

        write_metric_header(
            &mut out,
            "blip_poll_runs_total",
            "counter",
            "Total feed poll attempts by outcome.",
        );
        for (kind, counter) in [
            (PollOutcomeKind::Fetched, &self.inner.poll_fetched),
            (PollOutcomeKind::NotModified, &self.inner.poll_not_modified),
            (PollOutcomeKind::Error, &self.inner.poll_errors),
        ] {
            let _ = writeln!(
                out,
                "blip_poll_runs_total{{outcome=\"{}\"}} {}",
                kind.as_str(),
                counter.load(Ordering::Relaxed)
            );
        }

        write_scalar_metric(
            &mut out,
            "blip_poll_entries_discovered_total",
            "counter",
            "Total new feed entries discovered across polls.",
            self.inner.poll_entries_discovered.load(Ordering::Relaxed),
        );
        write_scalar_metric(
            &mut out,
            "blip_retention_pruned_entries_total",
            "counter",
            "Total excess read entries removed by window retention sweeps.",
            self.inner.retention_pruned.load(Ordering::Relaxed),
        );

        if let Ok(hist) = self.inner.poll_duration.lock() {
            write_histogram(
                &mut out,
                "blip_poll_duration_seconds",
                "Feed poll fetch and parse duration in seconds.",
                &hist,
            );
        }

        write_metric_header(
            &mut out,
            "blip_dispatch_total",
            "counter",
            "Total download target dispatch attempts by target and outcome.",
        );
        if let Ok(map) = self.inner.dispatch_counts.lock() {
            for ((target_id, target_kind, outcome), count) in map.iter() {
                let _ = writeln!(
                    out,
                    "blip_dispatch_total{{target_id=\"{}\",target_kind=\"{}\",outcome=\"{}\"}} {count}",
                    escape_label(target_id),
                    escape_label(target_kind),
                    outcome,
                );
            }
        }

        write_metric_header(
            &mut out,
            "blip_http_requests_total",
            "counter",
            "Total HTTP requests handled by method, route, and status.",
        );
        if let Ok(map) = self.inner.http_requests.lock() {
            for ((method, route, status), count) in map.iter() {
                let _ = writeln!(
                    out,
                    "blip_http_requests_total{{method=\"{}\",route=\"{}\",status=\"{status}\"}} {count}",
                    escape_label(method),
                    escape_label(route),
                );
            }
        }

        if let Ok(hist) = self.inner.http_duration.lock() {
            write_histogram(
                &mut out,
                "blip_http_request_duration_seconds",
                "HTTP request handling duration in seconds.",
                &hist,
            );
        }

        out
    }
}

fn write_metric_header(out: &mut String, name: &str, metric_type: &str, help: &str) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} {metric_type}");
}

fn write_scalar_metric(
    out: &mut String,
    name: &str,
    metric_type: &str,
    help: &str,
    value: impl Display,
) {
    write_metric_header(out, name, metric_type, help);
    let _ = writeln!(out, "{name} {value}");
}

fn write_watchlist_metric(out: &mut String, name: &str, wl: &Watchlist, value: impl Display) {
    let tag = wl.tag.as_deref().unwrap_or("");
    let _ = writeln!(
        out,
        "{name}{{watchlist_id=\"{}\",title=\"{}\",tag=\"{}\"}} {value}",
        wl.id,
        escape_label(&wl.title),
        escape_label(tag),
    );
}

fn write_histogram(out: &mut String, name: &str, help: &str, hist: &HistogramState) {
    write_metric_header(out, name, "histogram", help);
    for (bound, count) in &hist.buckets {
        let _ = writeln!(out, "{name}_bucket{{le=\"{bound}\"}} {count}");
    }
    let _ = writeln!(out, "{name}_bucket{{le=\"+Inf\"}} {}", hist.count);
    let _ = writeln!(out, "{name}_sum {}", hist.sum);
    let _ = writeln!(out, "{name}_count {}", hist.count);
}

fn escape_label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}
