use chrono::{DateTime, TimeDelta, Utc};
use rand::RngExt;

use super::fetcher::{FetchError, FetchResult};
use crate::config::PollingConfig;
use crate::domain::{PollOutcome, PollRecord, PollableWatchlist};

pub(super) fn build_poll_record(
    wl: &PollableWatchlist,
    cfg: &PollingConfig,
    polled_at: DateTime<Utc>,
    result: Result<FetchResult, FetchError>,
) -> PollRecord {
    let base_interval = i64::from(wl.effective_poll_interval.as_secs());

    let (next_delay_secs, outcome) = match result {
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

    let next_poll_at = polled_at + jittered_delta(next_delay_secs, cfg.jitter_ratio.into_inner());
    PollRecord {
        polled_at,
        next_poll_at,
        outcome,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_backoff_doubles_and_caps_at_max() {
        assert_eq!(compute_backoff_secs(300, 1, 3600, None), 300);
        assert_eq!(compute_backoff_secs(300, 2, 3600, None), 600);
        assert_eq!(compute_backoff_secs(300, 3, 3600, None), 1200);
        assert_eq!(compute_backoff_secs(300, 5, 3600, None), 3600);
        assert_eq!(compute_backoff_secs(300, 99, 3600, None), 3600);
    }

    #[test]
    fn backoff_never_drops_below_base_interval_or_retry_after_hint() {
        // When base_interval exceeds max_backoff_secs, base_interval wins.
        assert_eq!(compute_backoff_secs(7200, 1, 3600, None), 7200);
        // Retry-After raises smaller exponential backoff.
        assert_eq!(compute_backoff_secs(300, 1, 3600, Some(900)), 900);
        // Retry-After larger than max_backoff_secs is still respected.
        assert_eq!(compute_backoff_secs(300, 1, 3600, Some(5400)), 5400);
    }

    #[test]
    fn jittered_delta_respects_zero_jitter_bounds_and_one_second_floor() {
        assert_eq!(jittered_delta(600, 0.0), TimeDelta::seconds(600));
        assert_eq!(jittered_delta(0, 0.0), TimeDelta::seconds(1));

        for _ in 0..32 {
            let delta = jittered_delta(100, 0.1).num_seconds();
            assert!(
                (90..=110).contains(&delta),
                "unexpected jittered delta {delta}"
            );
        }
    }
}
