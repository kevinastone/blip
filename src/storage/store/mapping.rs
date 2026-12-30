use chrono::{DateTime, Utc};
use sea_orm::{ActiveValue, FromQueryResult, Set, Value};

use crate::domain::{
    CacheValidators, Entry, EntryContent, EntryCounts, HttpUrl, PayloadKind, PayloadUrl,
    PollInterval, PollableWatchlist, SecretFeedUrl, Watchlist, WatchlistCounts, WatchlistPollState,
    WatchlistRef, WatchlistSpec,
};
use crate::storage::entities::{entries, watchlists};

#[derive(Debug, Default, FromQueryResult)]
pub(super) struct EntryCountAgg {
    total: i64,
    unread: i64,
    starred: i64,
}

impl From<EntryCountAgg> for EntryCounts {
    fn from(agg: EntryCountAgg) -> Self {
        Self {
            unread: non_negative_u64(agg.unread),
            starred: non_negative_u64(agg.starred),
            total: non_negative_u64(agg.total),
        }
    }
}

#[derive(Debug, FromQueryResult)]
pub(super) struct WatchlistCountAgg {
    watchlist_id: i64,
    total: i64,
    unread: i64,
}

impl WatchlistCountAgg {
    pub(super) fn into_pair(self) -> (i64, WatchlistCounts) {
        (
            self.watchlist_id,
            WatchlistCounts {
                unread: non_negative_u64(self.unread),
                total: non_negative_u64(self.total),
            },
        )
    }
}

fn non_negative_u64(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

pub(super) fn set_if_changed<V: PartialEq + Into<Value>>(
    field: &mut ActiveValue<V>,
    current: &V,
    desired: V,
) {
    if *current != desired {
        *field = Set(desired);
    }
}

pub(super) fn map_watchlist(
    m: watchlists::Model,
    default_poll_interval: PollInterval,
    counts: WatchlistCounts,
) -> Watchlist {
    let poll_interval_secs = m.poll_interval_secs.map(PollInterval::from_secs_clamped);
    let effective_poll_interval_secs = poll_interval_secs.unwrap_or(default_poll_interval);

    Watchlist {
        id: m.id,
        title: m.title,
        url: SecretFeedUrl::from_stored(m.url),
        tag: m.tag,
        poll_interval_secs,
        effective_poll_interval_secs,
        enabled: m.enabled,
        managed_by_config: m.managed_by_config,
        created_at: m.created_at,
        poll: WatchlistPollState {
            last_polled_at: m.last_polled_at,
            next_poll_at: m.next_poll_at,
            last_error: m.last_error,
            consecutive_failures: m.consecutive_failures,
        },
        counts,
    }
}

pub(super) fn map_pollable_watchlist(
    m: watchlists::Model,
    default_poll_interval: PollInterval,
) -> PollableWatchlist {
    let effective_poll_interval = m
        .poll_interval_secs
        .map(PollInterval::from_secs_clamped)
        .unwrap_or(default_poll_interval);

    PollableWatchlist {
        id: m.id,
        title: m.title,
        url: SecretFeedUrl::from_stored(m.url),
        effective_poll_interval,
        next_poll_at: m.next_poll_at,
        cache: CacheValidators {
            etag: m.etag,
            last_modified: m.last_modified,
        },
        consecutive_failures: m.consecutive_failures,
    }
}

pub(super) fn new_watchlist_active_model(
    spec: &WatchlistSpec,
    managed_by_config: bool,
    now: DateTime<Utc>,
) -> watchlists::ActiveModel {
    watchlists::ActiveModel {
        title: Set(spec.resolved_title()),
        url: Set(spec.url.expose_secret().to_string()),
        tag: Set(spec.tag.as_ref().map(ToString::to_string)),
        poll_interval_secs: Set(spec.poll_interval_secs.map(PollInterval::as_secs)),
        enabled: Set(spec.enabled),
        managed_by_config: Set(managed_by_config),
        etag: Set(None),
        last_modified: Set(None),
        last_polled_at: Set(None),
        next_poll_at: Set(now),
        last_error: Set(None),
        consecutive_failures: Set(0),
        created_at: Set(now),
        ..Default::default()
    }
}

pub(super) fn entry_content_to_active_model(
    watchlist_id: i64,
    item: &EntryContent,
    polled_at: DateTime<Utc>,
) -> entries::ActiveModel {
    entries::ActiveModel {
        watchlist_id: Set(watchlist_id),
        guid: Set(item.guid.clone()),
        title: Set(item.title.clone()),
        entry_url: Set(item.entry_url.as_ref().map(|u| u.as_str().to_string())),
        download_url: Set(item.download_url.as_ref().map(|u| u.as_str().to_string())),
        payload_kind: Set(item.payload_kind.as_str().to_string()),
        size_bytes: Set(item.size_bytes),
        seeders: Set(item.seeders),
        peers: Set(item.peers),
        category: Set(item.category.clone()),
        infohash: Set(item.infohash.clone()),
        summary: Set(item.summary.as_ref().map(|s| s.as_str().to_string())),
        summary_format: Set(item
            .summary
            .as_ref()
            .map(entries::SummaryFormat::from_summary)),
        published_at: Set(item.published_at),
        discovered_at: Set(polled_at),
        sort_at: Set(item.published_at.unwrap_or(polled_at)),
        is_read: Set(false),
        is_starred: Set(false),
        ..Default::default()
    }
}

pub(super) fn map_entry(e: entries::Model, wl: &watchlists::Model) -> Entry {
    Entry {
        id: e.id,
        watchlist: WatchlistRef {
            id: e.watchlist_id,
            title: wl.title.clone(),
            tag: wl.tag.clone(),
        },
        content: EntryContent {
            guid: e.guid,
            title: e.title,
            entry_url: e.entry_url.as_deref().and_then(HttpUrl::parse),
            download_url: e.download_url.as_deref().and_then(PayloadUrl::parse),
            payload_kind: PayloadKind::from_db(&e.payload_kind),
            size_bytes: e.size_bytes,
            seeders: e.seeders,
            peers: e.peers,
            category: e.category,
            infohash: e.infohash,
            summary: e.summary.and_then(|s| {
                e.summary_format
                    .unwrap_or(entries::SummaryFormat::Html)
                    .into_summary(s)
            }),
            published_at: e.published_at,
        },
        discovered_at: e.discovered_at,
        is_read: e.is_read,
        is_starred: e.is_starred,
    }
}
