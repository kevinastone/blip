use chrono::{TimeDelta, Utc};

use blip::config::{DatabaseConfig, MaxConnections, ReconcileMode};
use blip::domain::{
    BulkMarkReadInput, CacheValidators, EntryContent, EntryFilter, EntryScope, EntryStatusFilter,
    HttpUrl, Pagination, ParsedFeed, PayloadKind, PollInterval, PollOutcome, PollRecord,
    SanitizedHtml, SecretFeedUrl, WatchlistSpec,
};
use blip::storage::Store;

#[tokio::test]
async fn window_retention_preserves_slow_feeds_and_bounds_fast_feeds_and_tombstones() {
    run_window_retention_for_database("sqlite::memory:").await;
}

pub async fn run_window_retention_for_database(db_url: &str) {
    let db_cfg = DatabaseConfig {
        url: db_url.to_string(),
        max_connections: MaxConnections::try_new(2).unwrap(),
        min_connections: 1,
    };
    let store = Store::connect_and_migrate(&db_cfg, PollInterval::default())
        .await
        .unwrap();
    // Clean any prior watchlists if sharing a persistent test Postgres instance
    store
        .reconcile_watchlists(&[], ReconcileMode::Strict)
        .await
        .unwrap();

    let slow_wl = store
        .create_watchlist(
            WatchlistSpec {
                url: SecretFeedUrl::parse("https://slow.example/rss.xml").unwrap(),
                title: Some("Slow 6-Month Feed".parse().unwrap()),
                tag: Some("releases".parse().unwrap()),
                poll_interval_secs: None,
                enabled: true,
            },
            false,
        )
        .await
        .unwrap();

    let fast_wl = store
        .create_watchlist(
            WatchlistSpec {
                url: SecretFeedUrl::parse("https://fast.example/rss.xml").unwrap(),
                title: Some("High-Volume Daily Feed".parse().unwrap()),
                tag: Some("daily".parse().unwrap()),
                poll_interval_secs: None,
                enabled: true,
            },
            false,
        )
        .await
        .unwrap();

    let now = Utc::now();
    let six_months_ago = now - TimeDelta::days(200);

    // Slow feed: 3 entries from 200 days ago, all marked read
    let slow_entries: Vec<EntryContent> = (0..3)
        .map(|i| EntryContent {
            guid: format!("slow-guid-{i}"),
            title: format!("Slow Release {i}"),
            entry_url: HttpUrl::parse(&format!("https://slow.example/item/{i}")),
            download_url: None,
            payload_kind: PayloadKind::Link,
            size_bytes: None,
            seeders: None,
            peers: None,
            category: None,
            infohash: None,
            summary: None,
            published_at: Some(six_months_ago + TimeDelta::minutes(i)),
        })
        .collect();

    assert_eq!(
        store
            .record_poll_outcome(
                slow_wl.id,
                PollRecord {
                    polled_at: six_months_ago,
                    next_poll_at: now,
                    outcome: PollOutcome::Fetched {
                        feed: ParsedFeed {
                            title: None,
                            entries: slow_entries,
                        },
                        cache: CacheValidators::default(),
                    },
                },
            )
            .await
            .unwrap(),
        3
    );
    store
        .bulk_mark_read(&BulkMarkReadInput {
            scope: EntryScope {
                watchlist_id: Some(slow_wl.id),
                ..Default::default()
            },
            ..Default::default()
        })
        .await
        .unwrap();

    // Fast feed: 1,050 entries across multi-chunk batch insert (`i = 0` oldest .. `i = 1049` newest)
    let fast_entries: Vec<EntryContent> = (0..1050)
        .map(|i| EntryContent {
            guid: format!("fast-guid-{i:04}"),
            title: format!("Fast Release {i:04}"),
            entry_url: HttpUrl::parse(&format!("https://fast.example/item/{i}")),
            download_url: None,
            payload_kind: PayloadKind::Torrent,
            size_bytes: Some(1_048_576),
            seeders: Some(10),
            peers: Some(2),
            category: None,
            infohash: None,
            summary: SanitizedHtml::from_raw("<p>Initial summary</p>"),
            published_at: Some(now - TimeDelta::minutes(1050 - i)),
        })
        .collect();

    assert_eq!(
        store
            .record_poll_outcome(
                fast_wl.id,
                PollRecord {
                    polled_at: now,
                    next_poll_at: now,
                    outcome: PollOutcome::Fetched {
                        feed: ParsedFeed {
                            title: None,
                            entries: fast_entries.clone(),
                        },
                        cache: CacheValidators::default(),
                    },
                },
            )
            .await
            .unwrap(),
        1050
    );

    // Mark all 1,050 fast entries read, then flip one older item back to unread and star another older item
    store
        .bulk_mark_read(&BulkMarkReadInput {
            scope: EntryScope {
                watchlist_id: Some(fast_wl.id),
                ..Default::default()
            },
            ..Default::default()
        })
        .await
        .unwrap();

    let fast_page = store
        .list_entries(&EntryFilter {
            status: EntryStatusFilter::All,
            scope: EntryScope {
                watchlist_id: Some(fast_wl.id),
                ..Default::default()
            },
            page: Pagination::new(Some(100), Some(0)),
            ..Default::default()
        })
        .await
        .unwrap();
    // Rank 25 (outside window of 10, inside 1,000 tombstone window): keep unread
    let preserved_unread_id = fast_page.entries[25].id;
    // Rank 30 (outside window of 10, inside 1,000 tombstone window): keep starred
    let preserved_starred_id = fast_page.entries[30].id;

    store
        .update_entry(
            preserved_unread_id,
            blip::domain::UpdateEntryInput {
                is_read: Some(false),
                is_starred: None,
            },
        )
        .await
        .unwrap();
    store
        .update_entry(
            preserved_starred_id,
            blip::domain::UpdateEntryInput {
                is_read: None,
                is_starred: Some(true),
            },
        )
        .await
        .unwrap();

    // Window prune with max_per_watchlist = 10:
    // - slow_wl (3 entries from 200 days ago) loses 0 entries!
    // - fast_wl (1,050 entries) keeps newest 10 + 1 older unread + 1 older starred = 12 entries (1,038 pruned)
    // - seen_guids for fast_wl is capped from 1,050 down to max(10*2, 1000) = 1,000 (50 oldest tombstones pruned)
    let report = store.prune_excess_entries(10).await.unwrap();
    assert_eq!(report.entries_pruned, 1038);
    assert_eq!(report.tombstones_pruned, 50);

    let slow_after = store.get_watchlist(slow_wl.id).await.unwrap().unwrap();
    assert_eq!(slow_after.counts.total, 3);

    let fast_after = store.get_watchlist(fast_wl.id).await.unwrap().unwrap();
    assert_eq!(fast_after.counts.total, 12);
    assert_eq!(fast_after.counts.unread, 1);

    // Re-poll the latest 50 items of fast_wl (40 of which were pruned from `entries`!), bumping seeders on the newest item:
    // - 0 items should resurrect!
    // - newest item's seeders should update via diff-guarded refresh
    let mut latest_50: Vec<EntryContent> = fast_entries[1000..1050].to_vec();
    latest_50.last_mut().unwrap().seeders = Some(99);

    let repoll_inserted = store
        .record_poll_outcome(
            fast_wl.id,
            PollRecord {
                polled_at: now + TimeDelta::minutes(30),
                next_poll_at: now + TimeDelta::minutes(60),
                outcome: PollOutcome::Fetched {
                    feed: ParsedFeed {
                        title: None,
                        entries: latest_50,
                    },
                    cache: CacheValidators::default(),
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(repoll_inserted, 0);

    let fast_repoll_page = store
        .list_entries(&EntryFilter {
            status: EntryStatusFilter::All,
            scope: EntryScope {
                watchlist_id: Some(fast_wl.id),
                ..Default::default()
            },
            page: Pagination::new(Some(50), Some(0)),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(fast_repoll_page.pagination.total_matching, 12);
    assert_eq!(fast_repoll_page.entries[0].guid, "fast-guid-1049");
    assert_eq!(fast_repoll_page.entries[0].seeders, Some(99));
}
