use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::domain::{EntryCounts, Watchlist};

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

    pub fn record_poll_fetched(&self, duration: Duration, new_entries: u64) {
        self.inner.poll_fetched.fetch_add(1, Ordering::Relaxed);
        if new_entries > 0 {
            self.inner
                .poll_entries_discovered
                .fetch_add(new_entries, Ordering::Relaxed);
        }
        if let Ok(mut hist) = self.inner.poll_duration.lock() {
            hist.observe(duration.as_secs_f64());
        }
    }

    pub fn record_poll_not_modified(&self, duration: Duration) {
        self.inner.poll_not_modified.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut hist) = self.inner.poll_duration.lock() {
            hist.observe(duration.as_secs_f64());
        }
    }

    pub fn record_poll_error(&self, duration: Duration) {
        self.inner.poll_errors.fetch_add(1, Ordering::Relaxed);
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

        // Build info
        let _ = writeln!(
            out,
            "# HELP blip_build_info Build and runtime information for blip."
        );
        let _ = writeln!(out, "# TYPE blip_build_info gauge");
        let _ = writeln!(
            out,
            "blip_build_info{{version=\"{}\",database_backend=\"{}\"}} 1",
            escape_label(env!("CARGO_PKG_VERSION")),
            escape_label(backend_name),
        );

        // Watchlist inventory gauges
        let total_watchlists = watchlists.len();
        let enabled_watchlists = watchlists.iter().filter(|w| w.enabled).count();
        let failing_watchlists = watchlists
            .iter()
            .filter(|w| w.enabled && w.consecutive_failures > 0)
            .count();

        let _ = writeln!(
            out,
            "# HELP blip_watchlists_total Total number of configured watchlists."
        );
        let _ = writeln!(out, "# TYPE blip_watchlists_total gauge");
        let _ = writeln!(out, "blip_watchlists_total {total_watchlists}");

        let _ = writeln!(
            out,
            "# HELP blip_watchlists_enabled Number of enabled watchlists."
        );
        let _ = writeln!(out, "# TYPE blip_watchlists_enabled gauge");
        let _ = writeln!(out, "blip_watchlists_enabled {enabled_watchlists}");

        let _ = writeln!(
            out,
            "# HELP blip_watchlists_failing Number of enabled watchlists currently in an error state."
        );
        let _ = writeln!(out, "# TYPE blip_watchlists_failing gauge");
        let _ = writeln!(out, "blip_watchlists_failing {failing_watchlists}");

        if !watchlists.is_empty() {
            let _ = writeln!(
                out,
                "# HELP blip_watchlist_consecutive_failures Consecutive poll failures per watchlist."
            );
            let _ = writeln!(out, "# TYPE blip_watchlist_consecutive_failures gauge");
            for wl in watchlists {
                let tag = wl.tag.as_deref().unwrap_or("");
                let _ = writeln!(
                    out,
                    "blip_watchlist_consecutive_failures{{watchlist_id=\"{}\",title=\"{}\",tag=\"{}\"}} {}",
                    wl.id,
                    escape_label(&wl.title),
                    escape_label(tag),
                    wl.consecutive_failures,
                );
            }

            let polled: Vec<&Watchlist> = watchlists
                .iter()
                .filter(|w| w.last_polled_at.is_some())
                .collect();
            if !polled.is_empty() {
                let _ = writeln!(
                    out,
                    "# HELP blip_watchlist_last_poll_timestamp_seconds Unix timestamp of the last completed poll per watchlist."
                );
                let _ = writeln!(
                    out,
                    "# TYPE blip_watchlist_last_poll_timestamp_seconds gauge"
                );
                for wl in polled {
                    if let Some(ts) = wl.last_polled_at {
                        let tag = wl.tag.as_deref().unwrap_or("");
                        let _ = writeln!(
                            out,
                            "blip_watchlist_last_poll_timestamp_seconds{{watchlist_id=\"{}\",title=\"{}\",tag=\"{}\"}} {}",
                            wl.id,
                            escape_label(&wl.title),
                            escape_label(tag),
                            ts.timestamp(),
                        );
                    }
                }
            }
        }

        // Entry inventory gauges
        let read_entries = counts.total.saturating_sub(counts.unread);
        let _ = writeln!(
            out,
            "# HELP blip_entries_total Number of stored feed entries by read status."
        );
        let _ = writeln!(out, "# TYPE blip_entries_total gauge");
        let _ = writeln!(
            out,
            "blip_entries_total{{status=\"unread\"}} {}",
            counts.unread
        );
        let _ = writeln!(out, "blip_entries_total{{status=\"read\"}} {read_entries}");

        let _ = writeln!(
            out,
            "# HELP blip_entries_starred Number of starred feed entries."
        );
        let _ = writeln!(out, "# TYPE blip_entries_starred gauge");
        let _ = writeln!(out, "blip_entries_starred {}", counts.starred);

        // Poller counters & histogram
        let _ = writeln!(
            out,
            "# HELP blip_poll_runs_total Total feed poll attempts by outcome."
        );
        let _ = writeln!(out, "# TYPE blip_poll_runs_total counter");
        let _ = writeln!(
            out,
            "blip_poll_runs_total{{outcome=\"fetched\"}} {}",
            self.inner.poll_fetched.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "blip_poll_runs_total{{outcome=\"not_modified\"}} {}",
            self.inner.poll_not_modified.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "blip_poll_runs_total{{outcome=\"error\"}} {}",
            self.inner.poll_errors.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP blip_poll_entries_discovered_total Total new feed entries discovered across polls."
        );
        let _ = writeln!(out, "# TYPE blip_poll_entries_discovered_total counter");
        let _ = writeln!(
            out,
            "blip_poll_entries_discovered_total {}",
            self.inner.poll_entries_discovered.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP blip_retention_pruned_entries_total Total excess read entries removed by window retention sweeps."
        );
        let _ = writeln!(out, "# TYPE blip_retention_pruned_entries_total counter");
        let _ = writeln!(
            out,
            "blip_retention_pruned_entries_total {}",
            self.inner.retention_pruned.load(Ordering::Relaxed)
        );

        if let Ok(hist) = self.inner.poll_duration.lock() {
            write_histogram(
                &mut out,
                "blip_poll_duration_seconds",
                "Feed poll fetch and parse duration in seconds.",
                &hist,
            );
        }

        // Dispatch counters
        let _ = writeln!(
            out,
            "# HELP blip_dispatch_total Total download target dispatch attempts by target and outcome."
        );
        let _ = writeln!(out, "# TYPE blip_dispatch_total counter");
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

        // HTTP server counters & histogram
        let _ = writeln!(
            out,
            "# HELP blip_http_requests_total Total HTTP requests handled by method, route, and status."
        );
        let _ = writeln!(out, "# TYPE blip_http_requests_total counter");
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

fn write_histogram(out: &mut String, name: &str, help: &str, hist: &HistogramState) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} histogram");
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
