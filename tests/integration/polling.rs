use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use blip::build_router;
use blip::config::{AppConfig, JitterRatio};
use blip::dispatch::Dispatcher;
use blip::domain::{
    CacheValidators, EntryContent, EntryFilter, EntryStatusFilter, HttpUrl, ParsedFeed,
    PayloadKind, PayloadUrl, PollOutcome, PollRecord, SanitizedHtml, SecretFeedUrl, WatchlistSpec,
};
use blip::ingest::{FeedFetcher, PollerHandle, poll_due_batch};
use blip::service::AppService;
use blip::storage::Store;

use crate::fixtures::SAMPLE_TORZNAB_XML;
use crate::retention::run_window_retention_for_database;

#[tokio::test]
async fn end_to_end_polling_tombstones_api_and_ssr() {
    run_end_to_end_for_database("sqlite::memory:").await;
}

#[tokio::test]
async fn postgres_backend_end_to_end() {
    let Ok(pg_url) = std::env::var("TEST_POSTGRES_URL") else {
        return;
    };
    if pg_url.trim().is_empty() {
        return;
    }
    run_end_to_end_for_database(&pg_url).await;
    run_window_retention_for_database(&pg_url).await;
}

async fn run_end_to_end_for_database(db_url: &str) {
    let mock_server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/torznab.xml"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", "\"v1-etag\"")
                .set_body_raw(SAMPLE_TORZNAB_XML, "application/rss+xml"),
        )
        .up_to_n_times(1)
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/torznab.xml"))
        .and(header("if-none-match", "\"v1-etag\""))
        .respond_with(ResponseTemplate::new(304))
        .mount(&mock_server)
        .await;

    let mut cfg = AppConfig::default();
    cfg.database.url = db_url.to_string();
    cfg.polling.jitter_ratio = JitterRatio::try_new(0.0).unwrap();

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .expect("connect sqlite");
    let fetcher = FeedFetcher::new(&cfg.http).expect("fetcher");
    let dispatcher = Dispatcher::new(&cfg.http, cfg.targets.clone()).expect("dispatcher");
    let poller = PollerHandle::new();
    let service = AppService::new(
        store.clone(),
        fetcher.clone(),
        dispatcher,
        poller,
        Arc::new(cfg.clone()),
    );
    let app = build_router(service);

    // 1. Check /readyz
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 2. Create watchlist via REST API (omitting poll_interval_secs so it stays null & inherits default)
    let url = format!("{}/torznab.xml", mock_server.uri());
    let create_body = serde_json::json!({
        "url": url,
        "tag": "isos"
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists")
                .header("content-type", "application/json")
                .body(Body::from(create_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body_bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let created_wl: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    let wl_id = created_wl["id"].as_i64().unwrap();
    assert!(created_wl["poll_interval_secs"].is_null());
    assert_eq!(created_wl["effective_poll_interval_secs"], 1800);
    assert_eq!(created_wl["poll"]["consecutive_failures"], 0);
    assert_eq!(created_wl["counts"]["unread"], 0);
    assert!(created_wl.get("etag").is_none());

    // 3. Run poller batch -> imports 2 entries and auto-discovers feed title
    let sem = Arc::new(Semaphore::new(2));
    let polled = poll_due_batch(&store, &fetcher, &cfg.polling, &sem)
        .await
        .unwrap();
    assert_eq!(polled, 1);

    let page = store.list_entries(&EntryFilter::default()).await.unwrap();
    assert_eq!(page.counts.unread, 2);
    assert_eq!(page.entries.len(), 2);

    // Verify sort order & normalized Entry/Pagination JSON via REST API
    let newest_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/entries?status=unread&sort=newest")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(newest_resp.status(), StatusCode::OK);
    let newest_json: serde_json::Value =
        serde_json::from_slice(&newest_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(newest_json["pagination"]["total_matching"], 2);
    assert_eq!(newest_json["entries"][0]["watchlist"]["tag"], "isos");
    let newest_first_title = newest_json["entries"][0]["title"].as_str().unwrap();

    let oldest_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/entries?status=unread&sort=oldest")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(oldest_resp.status(), StatusCode::OK);
    let oldest_json: serde_json::Value =
        serde_json::from_slice(&oldest_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    let oldest_first_title = oldest_json["entries"][0]["title"].as_str().unwrap();
    assert_ne!(newest_first_title, oldest_first_title);
    assert_eq!(oldest_first_title, "Ubuntu.26.04.LTS.Desktop.amd64.ISO");

    // 4. Mark the older entry as read via PATCH /api/v1/entries/{id}
    let older_id = page.entries[1].id;
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/entries/{older_id}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"is_read":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 5. Window-prune excess read entries beyond 1 and re-poll same XML: tombstone in `seen_guids` prevents zombie re-import!
    let prune_rep = store.prune_excess_entries(1).await.unwrap();
    assert_eq!(prune_rep.entries_pruned, 1);

    // Force next_poll_at to now and test 304 Not Modified first
    store.schedule_immediate_poll(Some(wl_id)).await.unwrap();
    poll_due_batch(&store, &fetcher, &cfg.polling, &sem)
        .await
        .unwrap();
    assert_eq!(store.entry_counts().await.unwrap().unread, 1);

    // Mount fresh 200 OK mock without ETag match to force full XML re-parse after pruning
    mock_server.reset().await;
    Mock::given(method("GET"))
        .and(path("/torznab.xml"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(SAMPLE_TORZNAB_XML, "application/rss+xml"),
        )
        .mount(&mock_server)
        .await;

    store.schedule_immediate_poll(Some(wl_id)).await.unwrap();
    poll_due_batch(&store, &fetcher, &cfg.polling, &sem)
        .await
        .unwrap();

    // Still only 1 unread entry; pruned entry was NOT resurrected!
    let counts = store.entry_counts().await.unwrap();
    assert_eq!(counts.unread, 1);
    assert_eq!(counts.total, 1);

    // 6. Verify SSR pages render 200 OK with expected content
    let ssr_resp = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(ssr_resp.status(), StatusCode::OK);
    let html = String::from_utf8(
        ssr_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Copy Link"));
    assert!(html.contains("Original ↗"));
    assert!(html.contains("MAGNET"));
    assert!(html.contains("/entries/"));

    // Verify entry detail page renders 200 OK with metadata and original URL
    let remaining_id = store
        .list_entries(&EntryFilter::default())
        .await
        .unwrap()
        .entries[0]
        .id;
    let detail_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/entries/{remaining_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail_resp.status(), StatusCode::OK);
    let detail_html = String::from_utf8(
        detail_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(detail_html.contains("Original ↗"));
    assert!(detail_html.contains("Infohash"));

    let wl_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/watchlists")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wl_resp.status(), StatusCode::OK);

    // 7. Bulk mark remaining unread entry read
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/entries/mark-read")
                .header("content-type", "application/json")
                .body(Body::from(format!(r#"{{"watchlist_id":{wl_id}}}"#)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        store
            .list_entries(&EntryFilter {
                status: EntryStatusFilter::Unread,
                ..Default::default()
            })
            .await
            .unwrap()
            .entries
            .len(),
        0
    );
}

#[tokio::test]
async fn entry_url_backfill_on_repoll_preserves_read_state() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("backfill.db");

    let mut cfg = AppConfig::default();
    cfg.database.url = format!("sqlite://{}?mode=rwc", db_path.display());
    cfg.polling.enabled = false;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();

    let wl = store
        .create_watchlist(
            WatchlistSpec {
                url: SecretFeedUrl::parse("https://rss.knaben.org/test").unwrap(),
                title: Some("Knaben".parse().unwrap()),
                tag: None,
                poll_interval_secs: None,
                enabled: true,
            },
            false,
        )
        .await
        .unwrap();

    let now = chrono::Utc::now();
    let initial = EntryContent {
        guid: "knaben-1".to_string(),
        title: "Ubuntu 24.04".to_string(),
        entry_url: None,
        download_url: PayloadUrl::parse(
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        ),
        payload_kind: PayloadKind::Magnet,
        size_bytes: None,
        seeders: Some(10),
        peers: Some(2),
        category: None,
        infohash: None,
        summary: SanitizedHtml::from_raw("Source: https://rss.knaben.org//3000000"),
        published_at: Some(now),
    };

    let inserted = store
        .record_poll_outcome(
            wl.id,
            PollRecord {
                polled_at: now,
                next_poll_at: now,
                outcome: PollOutcome::Fetched {
                    feed: ParsedFeed {
                        title: None,
                        entries: vec![initial.clone()],
                    },
                    cache: CacheValidators::default(),
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(inserted, 1);

    let page = store
        .list_entries(&EntryFilter {
            status: EntryStatusFilter::All,
            ..Default::default()
        })
        .await
        .unwrap();
    let entry_id = page.entries[0].id;
    assert!(page.entries[0].entry_url.is_none());

    // Mark entry as read before backfill
    store
        .update_entry(
            entry_id,
            blip::domain::UpdateEntryInput {
                is_read: Some(true),
                is_starred: Some(true),
            },
        )
        .await
        .unwrap();

    // Re-poll same GUID now with entry_url populated
    let mut updated_item = initial;
    updated_item.entry_url = HttpUrl::parse("https://rss.knaben.org//3000000");
    let inserted_again = store
        .record_poll_outcome(
            wl.id,
            PollRecord {
                polled_at: now,
                next_poll_at: now,
                outcome: PollOutcome::Fetched {
                    feed: ParsedFeed {
                        title: None,
                        entries: vec![updated_item],
                    },
                    cache: CacheValidators::default(),
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(inserted_again, 0);

    let refreshed = store.get_entry(entry_id).await.unwrap().unwrap();
    assert_eq!(
        refreshed.entry_url.as_ref().map(HttpUrl::as_str),
        Some("https://rss.knaben.org//3000000")
    );
    assert!(refreshed.is_read);
    assert!(refreshed.is_starred);
}
