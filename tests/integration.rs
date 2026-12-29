use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{TimeDelta, Utc};
use http_body_util::BodyExt;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use blip::build_router;
use blip::config::{
    AppConfig, DatabaseConfig, DeclarativeTarget, QbittorrentAuth, QbittorrentTarget,
    ReconcileMode, SabnzbdTarget, TargetDriver, TargetRouting, WebhookTarget,
};
use blip::dispatch::Dispatcher;
use blip::domain::{
    BulkMarkReadInput, CacheValidators, EntryContent, EntryFilter, EntryScope, EntryStatusFilter,
    HttpUrl, Pagination, ParsedFeed, PayloadKind, PayloadUrl, PollInterval, PollOutcome,
    PollRecord, SanitizedHtml, SecretFeedUrl, WatchlistSpec,
};
use blip::ingest::{FeedFetcher, PollerHandle, parse_feed_bytes, poll_due_batch};
use blip::service::AppService;
use blip::storage::Store;

const SAMPLE_TORZNAB_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed">
  <channel>
    <title>Knaben Search - Linux 2160p</title>
    <link>https://knaben.example.org</link>
    <description>Torznab search feed</description>
    <item>
      <title>Ubuntu.26.04.LTS.Desktop.amd64.ISO</title>
      <guid isPermaLink="false">knaben-ubuntu-2604</guid>
      <comments>https://knaben.example.org/details/ubuntu-2604</comments>
      <pubDate>Mon, 28 Dec 2026 12:00:00 +0000</pubDate>
      <size>5368709120</size>
      <enclosure url="https://knaben.example.org/dl/ubuntu-2604.torrent" length="5368709120" type="application/x-bittorrent" />
      <torznab:attr name="size" value="5368709120" />
      <torznab:attr name="seeders" value="84" />
      <torznab:attr name="peers" value="91" />
      <torznab:attr name="infohash" value="0123456789abcdef0123456789abcdef01234567" />
      <torznab:attr name="magneturl" value="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&amp;dn=Ubuntu.26.04" />
    </item>
    <item>
      <title>Fedora.Workstation.43.x86_64</title>
      <guid isPermaLink="false">knaben-fedora-43</guid>
      <comments>https://knaben.example.org/details/fedora-43</comments>
      <torznab:attr name="size" value="2415919104" />
      <torznab:attr name="seeders" value="25" />
      <torznab:attr name="infohash" value="fedcba9876543210fedcba9876543210fedcba98" />
    </item>
  </channel>
</rss>
"#;

const SAMPLE_NEWZNAB_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
  <channel>
    <title>NZB Indexer - UHD</title>
    <link>https://nzb.example.org</link>
    <item>
      <title>Big.Buck.Bunny.2160p.UHD.BluRay.x265</title>
      <guid isPermaLink="true">https://nzb.example.org/details/bbb-2160p</guid>
      <link>https://nzb.example.org/getnzb/bbb-2160p.nzb?i=1&amp;r=secretkey123</link>
      <comments>https://nzb.example.org/details/bbb-2160p#comments</comments>
      <category>Movies &gt; UHD</category>
      <enclosure url="https://nzb.example.org/getnzb/bbb-2160p.nzb?i=1&amp;r=secretkey123" length="19327352832" type="application/x-nzb" />
      <newznab:attr name="size" value="19327352832" />
    </item>
  </channel>
</rss>
"#;

const SAMPLE_ATOM_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Kernel Releases</title>
  <link href="https://www.kernel.org/"/>
  <entry>
    <title>6.19.2: stable</title>
    <link href="https://www.kernel.org/pub/linux/kernel/v6.x/linux-6.19.2.tar.xz"/>
    <id>urn:kernel:6.19.2</id>
    <updated>2026-12-28T10:00:00Z</updated>
    <summary>Linux kernel 6.19.2 stable release</summary>
  </entry>
</feed>
"#;

#[test]
fn parses_torznab_newznab_and_atom_feeds() {
    let torznab = parse_feed_bytes(SAMPLE_TORZNAB_XML.as_bytes()).expect("parse torznab");
    assert_eq!(
        torznab.title.as_deref(),
        Some("Knaben Search - Linux 2160p")
    );
    assert_eq!(torznab.entries.len(), 2);

    let first = &torznab.entries[0];
    assert_eq!(first.payload_kind, PayloadKind::Magnet);
    assert!(
        first
            .download_url
            .as_deref()
            .unwrap()
            .starts_with("magnet:?xt=urn:btih:0123456789abcdef")
    );
    assert_eq!(
        first.entry_url.as_deref(),
        Some("https://knaben.example.org/details/ubuntu-2604")
    );
    assert_eq!(first.size_bytes, Some(5_368_709_120));
    assert_eq!(first.seeders, Some(84));
    assert_eq!(first.peers, Some(91));

    // Second Torznab item has no magneturl or enclosure, so magnet URI should be synthesized from infohash
    let second = &torznab.entries[1];
    assert_eq!(second.payload_kind, PayloadKind::Magnet);
    assert!(
        second
            .download_url
            .as_deref()
            .unwrap()
            .starts_with("magnet:?xt=urn:btih:fedcba9876543210fedcba9876543210fedcba98")
    );

    let newznab = parse_feed_bytes(SAMPLE_NEWZNAB_XML.as_bytes()).expect("parse newznab");
    assert_eq!(newznab.entries.len(), 1);
    let nzb_item = &newznab.entries[0];
    assert_eq!(nzb_item.payload_kind, PayloadKind::Nzb);
    assert!(nzb_item.download_url.as_deref().unwrap().contains(".nzb"));
    // Details URL should resolve to comments/permalink rather than the binary .nzb download URL
    assert!(
        nzb_item
            .entry_url
            .as_deref()
            .unwrap()
            .starts_with("https://nzb.example.org/details/bbb-2160p")
    );
    assert_eq!(nzb_item.size_bytes, Some(19_327_352_832));

    let atom = parse_feed_bytes(SAMPLE_ATOM_XML.as_bytes()).expect("parse atom");
    assert_eq!(atom.title.as_deref(), Some("Kernel Releases"));
    assert_eq!(atom.entries.len(), 1);
    assert_eq!(atom.entries[0].guid, "urn:kernel:6.19.2");
}

#[tokio::test]
async fn declarative_reconcile_inheritance_and_strict_pruning() {
    let db_cfg = DatabaseConfig {
        url: "sqlite::memory:".to_string(),
        max_connections: 1,
        min_connections: 1,
    };

    let store = Store::connect_and_migrate(&db_cfg, PollInterval::DEFAULT)
        .await
        .expect("migrate sqlite");

    let declared = vec![
        WatchlistSpec {
            feed_url: SecretFeedUrl::parse("https://example.org/rss1.xml").unwrap(),
            title: Some("Declarative Feed 1".to_string()),
            site_url: None,
            tag: Some("movies".to_string()),
            poll_interval_secs: None, // inherits global default!
            enabled: true,
        },
        WatchlistSpec {
            feed_url: SecretFeedUrl::parse("https://example.org/rss2.xml").unwrap(),
            title: Some("Declarative Feed 2".to_string()),
            site_url: None,
            tag: Some("tv".to_string()),
            poll_interval_secs: Some(PollInterval::try_new(600).unwrap()),
            enabled: true,
        },
    ];

    let rep = store
        .reconcile_watchlists(&declared, ReconcileMode::Merge)
        .await
        .expect("reconcile merge");
    assert_eq!(rep.created, 2);

    let list = store.list_watchlists().await.expect("list");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].poll_interval_secs, None);
    assert_eq!(list[0].effective_poll_interval_secs.as_secs(), 1800);
    assert!(list[0].managed_by_config);
    assert_eq!(list[1].poll_interval_secs.map(|p| p.as_secs()), Some(600));
    assert_eq!(list[1].effective_poll_interval_secs.as_secs(), 600);

    // Strict mode prunes watchlists removed from declarative config
    let strict_rep = store
        .reconcile_watchlists(&declared[..1], ReconcileMode::Strict)
        .await
        .expect("reconcile strict");
    assert_eq!(strict_rep.pruned, 1);
    assert_eq!(store.list_watchlists().await.unwrap().len(), 1);
}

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
    cfg.polling.jitter_ratio = 0.0;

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
    let feed_url = format!("{}/torznab.xml", mock_server.uri());
    let create_body = serde_json::json!({
        "feed_url": feed_url,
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

#[test]
fn declarative_multi_source_conf_d_symlinks_and_env_layers() {
    // Phase 1: Single YAML file + ${VAR} / ${VAR:-fallback} interpolation
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("blip.yaml");

    // SAFETY: test runs env mutations sequentially within this single env-testing function
    unsafe {
        std::env::set_var("BLIP_TEST_INDEXER_KEY", "s3cr3t-api-token");
    }

    std::fs::write(
        &cfg_path,
        r#"
server:
  bind_addr: "127.0.0.1:9090"
  log_format: "json"
database:
  url: "${BLIP_UNSET_DB_VAR:-sqlite::memory:}"
polling:
  default_interval_secs: 900
reconcile:
  mode: "strict"
watchlists:
  - title: "Private Indexer"
    feed_url: "https://indexer.example/rss?apikey=${BLIP_TEST_INDEXER_KEY}"
    tag: "uhd"
targets:
  - id: "sab"
    name: "SABnzbd"
    auto_mark_read: true
    sabnzbd:
      url: "http://sabnzbd.media.svc:8080"
      api_key: "${BLIP_TEST_INDEXER_KEY}"
"#,
    )
    .unwrap();

    let cfg = AppConfig::load_from_path_and_env(Some(&cfg_path)).expect("load yaml config");
    assert_eq!(cfg.server.bind_addr.port(), 9090);
    assert_eq!(cfg.database.url, "sqlite::memory:");
    assert_eq!(cfg.polling.default_interval_secs.as_secs(), 900);
    assert_eq!(cfg.reconcile.mode, ReconcileMode::Strict);
    assert_eq!(cfg.watchlists.len(), 1);
    assert_eq!(
        cfg.watchlists[0].feed_url.expose_secret(),
        "https://indexer.example/rss?apikey=s3cr3t-api-token"
    );
    assert_eq!(cfg.watchlists[0].poll_interval_secs, None);
    assert_eq!(cfg.targets.len(), 1);

    // Phase 2: Kubernetes projected conf.d directory (ConfigMap + symlinked Secret + ..data dir) + extra TOML file + BLIP__* ENV
    let conf_d = dir.path().join("conf.d");
    let k8s_hidden_data = conf_d.join("..data");
    std::fs::create_dir_all(&k8s_hidden_data).unwrap();

    // 10-settings.yaml (simulating ConfigMap with static settings + 1 public feed)
    std::fs::write(
        conf_d.join("10-settings.yaml"),
        r#"
polling:
  default_interval_secs: 1200
  concurrency: 3
watchlists:
  - title: "Public Kernel Feed"
    feed_url: "https://www.kernel.org/feeds/kdist.xml"
    tag: "public"
"#,
    )
    .unwrap();

    // ..data/20-watchlists.yaml symlinked into conf.d/20-watchlists.yaml (simulating k8s Secret mount)
    let backing_secret = k8s_hidden_data.join("20-watchlists.yaml");
    std::fs::write(
        &backing_secret,
        r#"
watchlists:
  - title: "Secret NZB Feed"
    feed_url: "https://nzb.example/api?t=search&apikey=${BLIP_TEST_INDEXER_KEY}"
    tag: "usenet"
    poll_interval_secs: 600
"#,
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        "../conf.d/..data/20-watchlists.yaml",
        conf_d.join("20-watchlists.yaml"),
    )
    .unwrap();
    #[cfg(not(unix))]
    std::fs::copy(&backing_secret, conf_d.join("20-watchlists.yaml")).unwrap();

    // Extra standalone TOML override file
    let extra_toml = dir.path().join("override.toml");
    std::fs::write(
        &extra_toml,
        r#"
[http]
timeout_secs = 42
"#,
    )
    .unwrap();

    // Hierarchical BLIP__* env overrides + BLIP_WATCHLISTS env secret
    unsafe {
        std::env::set_var("BLIP__DATABASE__MAX_CONNECTIONS", "24");
        std::env::set_var("BLIP__POLLING__CONCURRENCY", "8");
        std::env::set_var("BLIP__UI__DEFAULT_SORT", "oldest");
        std::env::set_var(
            "BLIP_WATCHLISTS",
            r#"[{"title":"Env Injected Feed","feed_url":"https://knaben.example/rss/env"}]"#,
        );
    }

    let merged_res = AppConfig::load_from_paths_and_env(&[conf_d.as_path(), extra_toml.as_path()]);

    unsafe {
        std::env::remove_var("BLIP__DATABASE__MAX_CONNECTIONS");
        std::env::remove_var("BLIP__POLLING__CONCURRENCY");
        std::env::remove_var("BLIP__UI__DEFAULT_SORT");
        std::env::remove_var("BLIP_WATCHLISTS");
        std::env::remove_var("BLIP_TEST_INDEXER_KEY");
    }

    let merged = merged_res.expect("load merged multi-source config");
    assert_eq!(merged.polling.default_interval_secs.as_secs(), 1200); // from 10-settings.yaml
    assert_eq!(merged.polling.concurrency, 8); // overridden by BLIP__POLLING__CONCURRENCY
    assert_eq!(merged.database.max_connections, 24); // set by BLIP__DATABASE__MAX_CONNECTIONS
    assert_eq!(merged.ui.default_sort.as_str(), "oldest"); // set by BLIP__UI__DEFAULT_SORT
    assert_eq!(merged.http.timeout_secs, 42); // from override.toml

    // Watchlists from ConfigMap (1) + symlinked Secret (1, without duplicating ..data!) + BLIP_WATCHLISTS (1) = 3
    assert_eq!(merged.watchlists.len(), 3);
    assert_eq!(
        merged.watchlists[0].title.as_deref(),
        Some("Public Kernel Feed")
    );
    assert_eq!(
        merged.watchlists[1].title.as_deref(),
        Some("Secret NZB Feed")
    );
    assert_eq!(
        merged.watchlists[1].feed_url.expose_secret(),
        "https://nzb.example/api?t=search&apikey=s3cr3t-api-token"
    );
    assert_eq!(
        merged.watchlists[2].title.as_deref(),
        Some("Env Injected Feed")
    );

    // Phase 3: Reject invalid driver-specific fields (e.g. `paused` inside `sabnzbd`)
    let bad_target_cfg = dir.path().join("bad-target.yaml");
    std::fs::write(
        &bad_target_cfg,
        r#"
targets:
  - id: "sab"
    name: "SABnzbd"
    sabnzbd:
      url: "http://sabnzbd:8080"
      api_key: "secret"
      paused: true
"#,
    )
    .unwrap();
    assert!(AppConfig::load_from_path_and_env(Some(&bad_target_cfg)).is_err());
}

#[tokio::test]
async fn contextual_dispatch_sabnzbd_qbittorrent_and_webhook() {
    use std::collections::BTreeMap;
    use wiremock::matchers::query_param;

    let feed_server = MockServer::start().await;
    let sab_server = MockServer::start().await;
    let qbit_server = MockServer::start().await;
    let webhook_server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/torznab.xml"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(SAMPLE_TORZNAB_XML, "application/rss+xml"),
        )
        .mount(&feed_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/newznab.xml"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(SAMPLE_NEWZNAB_XML, "application/rss+xml"),
        )
        .mount(&feed_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("mode", "addurl"))
        .and(query_param("apikey", "sab-secret-key"))
        .and(query_param("cat", "uhd"))
        .and(query_param("output", "json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"status": true, "nzo_ids": ["SABnzbd_nzo_42"]})),
        )
        .expect(1)
        .mount(&sab_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "SID=test-sid-123; Path=/")
                .set_body_string("Ok."),
        )
        .expect(1)
        .mount(&qbit_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .and(header("cookie", "SID=test-sid-123"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&qbit_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(header("authorization", "Bearer hook-token"))
        .respond_with(ResponseTemplate::new(202).set_body_string("accepted"))
        .expect(1)
        .mount(&webhook_server)
        .await;

    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), "Bearer hook-token".to_string());

    let mut cfg = AppConfig::default();
    cfg.database.url = "sqlite::memory:".to_string();
    cfg.polling.jitter_ratio = 0.0;
    cfg.targets = vec![
        DeclarativeTarget {
            id: "sab".to_string(),
            name: "SABnzbd".to_string(),
            routing: TargetRouting {
                auto_mark_read: true,
                ..Default::default()
            },
            driver: TargetDriver::Sabnzbd(SabnzbdTarget {
                url: HttpUrl::parse(&sab_server.uri()).unwrap(),
                api_key: "sab-secret-key".to_string(),
                category: Some("uhd".to_string()),
                proxy_fetch: false,
            }),
        },
        DeclarativeTarget {
            id: "qbit".to_string(),
            name: "qBittorrent".to_string(),
            routing: TargetRouting {
                auto_mark_read: true,
                ..Default::default()
            },
            driver: TargetDriver::Qbittorrent(QbittorrentTarget {
                url: HttpUrl::parse(&qbit_server.uri()).unwrap(),
                auth: Some(QbittorrentAuth::Credentials {
                    username: "admin".to_string(),
                    password: "adminpass".to_string(),
                }),
                category: Some("isos".to_string()),
                tags: vec!["blip".to_string()],
                paused: true,
                proxy_fetch: false,
            }),
        },
        DeclarativeTarget {
            id: "hook".to_string(),
            name: "Webhook".to_string(),
            routing: TargetRouting {
                auto_mark_read: false,
                ..Default::default()
            },
            driver: TargetDriver::Webhook(WebhookTarget {
                url: HttpUrl::parse(&format!("{}/hook", webhook_server.uri())).unwrap(),
                headers,
            }),
        },
    ];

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

    // Seed both a Torznab (magnet) and Newznab (nzb) watchlist
    for (url_path, tag) in [("/torznab.xml", "torrents"), ("/newznab.xml", "usenet")] {
        let body = serde_json::json!({
            "feed_url": format!("{}{}", feed_server.uri(), url_path),
            "tag": tag
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/watchlists")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
    }

    let sem = Arc::new(Semaphore::new(2));
    poll_due_batch(&store, &fetcher, &cfg.polling, &sem)
        .await
        .unwrap();

    // Verify GET /api/v1/targets never leaks secrets and returns all 3 enabled targets
    let targets_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/targets")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(targets_resp.status(), StatusCode::OK);
    let targets_body = String::from_utf8(
        targets_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(!targets_body.contains("sab-secret-key"));
    assert!(!targets_body.contains("adminpass"));
    assert!(!targets_body.contains("hook-token"));

    let entries = store
        .list_entries(&EntryFilter::default())
        .await
        .unwrap()
        .entries;
    let magnet_entry = entries
        .iter()
        .find(|e| e.payload_kind == PayloadKind::Magnet)
        .expect("magnet entry");
    let nzb_entry = entries
        .iter()
        .find(|e| e.payload_kind == PayloadKind::Nzb)
        .expect("nzb entry");

    // Verify contextual buttons on /entries/{id}:
    // - Magnet entry shows qBittorrent + Webhook, NOT SABnzbd
    // - NZB entry shows SABnzbd + Webhook, NOT qBittorrent
    let magnet_html = String::from_utf8(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/entries/{}", magnet_entry.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(magnet_html.contains("→ qBittorrent"));
    assert!(magnet_html.contains("→ Webhook"));
    assert!(!magnet_html.contains("→ SABnzbd"));

    let nzb_html = String::from_utf8(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/entries/{}", nzb_entry.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(nzb_html.contains("→ SABnzbd"));
    assert!(nzb_html.contains("→ Webhook"));
    assert!(!nzb_html.contains("→ qBittorrent"));

    // Dispatch Magnet -> qBittorrent (auto_mark_read = true)
    let qbit_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/entries/{}/dispatch", magnet_entry.id))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"target_id":"qbit"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(qbit_resp.status(), StatusCode::OK);
    let qbit_json: serde_json::Value =
        serde_json::from_slice(&qbit_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(qbit_json["receipt"]["auto_marked_read"], true);
    assert_eq!(qbit_json["entry"]["is_read"], true);

    // Dispatch NZB -> SABnzbd (auto_mark_read = true)
    let sab_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/entries/{}/dispatch", nzb_entry.id))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"target_id":"sab"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sab_resp.status(), StatusCode::OK);
    let sab_json: serde_json::Value =
        serde_json::from_slice(&sab_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(
        sab_json["receipt"]["message"]
            .as_str()
            .unwrap()
            .contains("SABnzbd_nzo_42")
    );
    assert_eq!(sab_json["entry"]["is_read"], true);

    // Dispatch NZB -> Webhook (auto_mark_read = false)
    let hook_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/entries/{}/dispatch", nzb_entry.id))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"target_id":"hook"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(hook_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn security_hardening_headers_csrf_masking_and_url_sanitization() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("security.db");

    let mut cfg = AppConfig::default();
    cfg.database.url = format!("sqlite://{}?mode=rwc", db_path.display());
    cfg.polling.enabled = false;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    let fetcher = FeedFetcher::new(&cfg.http).unwrap();
    let dispatcher = Dispatcher::new(&cfg.http, Vec::new()).unwrap();
    let poller = blip::ingest::spawn_background_workers(
        store.clone(),
        fetcher.clone(),
        cfg.polling.clone(),
        cfg.retention.clone(),
    );
    let svc = AppService::new(store.clone(), fetcher, dispatcher, poller, Arc::new(cfg));
    let app = build_router(svc);

    // 1. Security headers present and permissive CORS header absent
    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let headers = health_resp.headers();
    assert!(headers.get("access-control-allow-origin").is_none());
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
    assert_eq!(headers.get("referrer-policy").unwrap(), "no-referrer");
    assert!(
        headers
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("script-src 'self'")
    );

    // 2. Cross-site mutating requests are rejected (Sec-Fetch-Site and Origin)
    let cross_site_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists/refresh")
                .header("sec-fetch-site", "cross-site")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_site_resp.status(), StatusCode::FORBIDDEN);

    let bad_origin_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists/refresh")
                .header("host", "blip.home.arpa")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_origin_resp.status(), StatusCode::FORBIDDEN);

    // Same-origin mutating request succeeds
    let same_origin_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists/refresh")
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(same_origin_resp.status(), StatusCode::OK);

    // 3. /api/v1/watchlists always masks feed_url secrets and hides cache internals
    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Secret Feed","feed_url":"https://indexer.example/api?t=search&apikey=supersecret123"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let create_body = String::from_utf8(
        create_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(!create_body.contains("supersecret123"));
    let create_json: serde_json::Value = serde_json::from_str(&create_body).unwrap();
    assert!(create_json.get("masked_feed_url").is_none());
    assert!(create_json.get("etag").is_none());
    assert!(
        create_json["feed_url"]
            .as_str()
            .unwrap()
            .contains("apikey=%2A%2A%2A")
            || create_json["feed_url"]
                .as_str()
                .unwrap()
                .contains("apikey=***")
    );

    // 4. Malicious javascript: / data: URLs in RSS feeds are stripped during parsing
    let malicious_rss = br#"<?xml version="1.0" encoding="UTF-8"?>
    <rss version="2.0">
      <channel>
        <title>Untrusted Feed</title>
        <item>
          <title>Malicious Entry</title>
          <guid>xss-1</guid>
          <link>javascript:alert(1)</link>
          <enclosure url="data:text/html,&lt;script&gt;alert(1)&lt;/script&gt;" type="application/x-nzb" />
        </item>
      </channel>
    </rss>"#;
    let parsed = parse_feed_bytes(malicious_rss).unwrap();
    assert_eq!(parsed.entries.len(), 1);
    assert!(parsed.entries[0].entry_url.is_none());
    assert!(parsed.entries[0].download_url.is_none());
}

#[tokio::test]
async fn prometheus_metrics_endpoint_and_disable_toggle() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("metrics.db");

    let mut cfg = AppConfig::default();
    cfg.database.url = format!("sqlite://{}?mode=rwc", db_path.display());
    cfg.polling.enabled = false;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    let fetcher = FeedFetcher::new(&cfg.http).unwrap();
    let dispatcher = Dispatcher::new(&cfg.http, Vec::new()).unwrap();
    let poller = blip::ingest::spawn_background_workers(
        store.clone(),
        fetcher.clone(),
        cfg.polling.clone(),
        cfg.retention.clone(),
    );
    let svc = AppService::new(
        store.clone(),
        fetcher,
        dispatcher,
        poller,
        Arc::new(cfg.clone()),
    );
    let app = build_router(svc);

    // Seed one watchlist with a secret API key to verify metrics never leak feed URLs
    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Metrics Feed","tag":"uhd","feed_url":"https://indexer.example/api?apikey=metrics_secret_99"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);

    // Scrape /metrics
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get("content-type").unwrap(),
        "text/plain; version=0.0.4; charset=utf-8"
    );

    let body = String::from_utf8(
        resp.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(body.contains("blip_build_info{version="));
    assert!(body.contains("blip_watchlists_total 1"));
    assert!(body.contains("blip_watchlists_enabled 1"));
    assert!(body.contains("blip_watchlist_consecutive_failures{watchlist_id=\"1\",title=\"Metrics Feed\",tag=\"uhd\"} 0"));
    assert!(body.contains("blip_entries_total{status=\"unread\"} 0"));
    assert!(body.contains("blip_poll_runs_total{outcome=\"fetched\"} 0"));
    assert!(body.contains(
        "blip_http_requests_total{method=\"POST\",route=\"/api/v1/watchlists\",status=\"201\"} 1"
    ));
    assert!(body.contains("blip_http_request_duration_seconds_bucket{le=\"+Inf\"} 1"));
    assert!(!body.contains("metrics_secret_99"));

    // When metrics.enabled = false, /metrics returns 404
    let mut disabled_cfg = cfg;
    disabled_cfg.metrics.enabled = false;
    let fetcher2 = FeedFetcher::new(&disabled_cfg.http).unwrap();
    let dispatcher2 = Dispatcher::new(&disabled_cfg.http, Vec::new()).unwrap();
    let poller2 = blip::ingest::PollerHandle::new();
    let svc2 = AppService::new(
        store,
        fetcher2,
        dispatcher2,
        poller2,
        Arc::new(disabled_cfg),
    );
    let app2 = build_router(svc2);

    let disabled_resp = app2
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled_resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn watchlist_inline_edit_ui_and_patch_clear_fields() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("edit.db");

    let mut cfg = AppConfig::default();
    cfg.database.url = format!("sqlite://{}?mode=rwc", db_path.display());
    cfg.polling.enabled = false;
    cfg.polling.default_interval_secs = PollInterval::DEFAULT;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    store
        .reconcile_watchlists(
            &[WatchlistSpec {
                feed_url: SecretFeedUrl::parse("https://declarative.example/rss.xml").unwrap(),
                title: Some("Declarative Watchlist".to_string()),
                site_url: None,
                tag: Some("config".to_string()),
                poll_interval_secs: None,
                enabled: true,
            }],
            ReconcileMode::Merge,
        )
        .await
        .unwrap();
    let decl_id = store.list_watchlists().await.unwrap()[0].id;

    let fetcher = FeedFetcher::new(&cfg.http).unwrap();
    let dispatcher = Dispatcher::new(&cfg.http, Vec::new()).unwrap();
    let poller = blip::ingest::PollerHandle::new();
    let svc = AppService::new(store, fetcher, dispatcher, poller, Arc::new(cfg));
    let app = build_router(svc);

    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Initial Feed","tag":"tv","poll_interval_secs":600,"feed_url":"https://indexer.example/rss?apikey=secret99"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created: serde_json::Value =
        serde_json::from_slice(&create_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    let id = created["id"].as_i64().unwrap();

    // Watchlists page renders the inline edit form without leaking the raw secret URL
    let page_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/watchlists")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page_resp.status(), StatusCode::OK);
    let html = String::from_utf8(
        page_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains(r#"data-action="edit-watchlist""#));
    assert!(html.contains(r#"class="watchlist-edit-form""#));
    assert!(html.contains(r#"value="600""#));
    assert!(!html.contains("secret99"));

    // PATCH with null clears tag and resets poll_interval_secs back to global default
    let patch_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/watchlists/{id}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Renamed Feed","tag":null,"poll_interval_secs":null}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), StatusCode::OK);
    let updated: serde_json::Value =
        serde_json::from_slice(&patch_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(updated["title"], "Renamed Feed");
    assert!(updated["tag"].is_null());
    assert!(updated["poll_interval_secs"].is_null());
    assert_eq!(updated["effective_poll_interval_secs"], 1800);

    // Declarative watchlists reject config-field mutations via PATCH, while allowing runtime pause/resume
    let conflict_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/watchlists/{decl_id}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"title":"Attempted Drift"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);

    let pause_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/watchlists/{decl_id}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"enabled":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pause_resp.status(), StatusCode::OK);

    // Filtered entries view renders Unread/All toggle preserving watchlist_id and q
    let filtered_resp = app
        .oneshot(
            Request::builder()
                .uri(format!("/?status=unread&watchlist_id={id}&q=ubuntu"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(filtered_resp.status(), StatusCode::OK);
    let filtered_html = String::from_utf8(
        filtered_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    let normalized_html = filtered_html.replace("&#38;", "&amp;");
    assert!(normalized_html.contains(&format!(
        "href=\"/?status=all&amp;watchlist_id={id}&amp;q=ubuntu\""
    )));
    assert!(normalized_html.contains(&format!(
        "href=\"/?status=unread&amp;watchlist_id={id}&amp;q=ubuntu\""
    )));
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
                feed_url: SecretFeedUrl::parse("https://rss.knaben.org/test").unwrap(),
                title: Some("Knaben".to_string()),
                site_url: None,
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
                        site_url: None,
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
                        site_url: None,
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

#[test]
fn sanitized_html_summary_preserves_safe_links_and_strips_xss() {
    let raw = r#"<p>Release <b>details</b>: <a href="https://rss.knaben.org//3000000" onclick="alert(1)">Source</a></p>
        <p><a href="javascript:alert(2)">Bad Link</a></p>
        <img src="https://tracker.example/pixel.gif" />
        <script>alert('xss')</script>
        <iframe src="https://evil.example"></iframe>"#;

    let cleaned = SanitizedHtml::from_raw(raw).unwrap();
    let cleaned = cleaned.as_str();
    assert!(cleaned.contains("<b>details</b>"));
    assert!(cleaned.contains(r#"href="https://rss.knaben.org//3000000""#));
    assert!(cleaned.contains(r#"rel="noopener noreferrer""#));
    assert!(cleaned.contains(r#"target="_blank""#));
    assert!(!cleaned.contains("onclick"));
    assert!(!cleaned.contains("javascript:"));
    assert!(!cleaned.contains("<script"));
    assert!(!cleaned.contains("<iframe"));
    assert!(!cleaned.contains("<img"));
}

#[tokio::test]
async fn window_retention_preserves_slow_feeds_and_bounds_fast_feeds_and_tombstones() {
    run_window_retention_for_database("sqlite::memory:").await;
}

async fn run_window_retention_for_database(db_url: &str) {
    let db_cfg = DatabaseConfig {
        url: db_url.to_string(),
        max_connections: 2,
        min_connections: 1,
    };
    let store = Store::connect_and_migrate(&db_cfg, PollInterval::DEFAULT)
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
                feed_url: SecretFeedUrl::parse("https://slow.example/rss.xml").unwrap(),
                title: Some("Slow 6-Month Feed".to_string()),
                site_url: None,
                tag: Some("releases".to_string()),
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
                feed_url: SecretFeedUrl::parse("https://fast.example/rss.xml").unwrap(),
                title: Some("High-Volume Daily Feed".to_string()),
                site_url: None,
                tag: Some("daily".to_string()),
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
                            site_url: None,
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
                            site_url: None,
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
                        site_url: None,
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

#[tokio::test]
async fn htmx_partials_and_strict_csp_render_without_inline_styles() {
    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/preview.xml"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(SAMPLE_TORZNAB_XML, "application/rss+xml"),
        )
        .mount(&mock_server)
        .await;

    let mut cfg = AppConfig::default();
    cfg.database.url = "sqlite::memory:".to_string();
    cfg.polling.enabled = false;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    let wl = store
        .create_watchlist(
            WatchlistSpec {
                feed_url: SecretFeedUrl::parse(&format!("{}/preview.xml", mock_server.uri()))
                    .unwrap(),
                title: Some("HTMX Test Feed".to_string()),
                site_url: None,
                tag: Some("isos".to_string()),
                poll_interval_secs: None,
                enabled: true,
            },
            false,
        )
        .await
        .unwrap();

    let now = Utc::now();
    store
        .record_poll_outcome(
            wl.id,
            PollRecord {
                polled_at: now,
                next_poll_at: now,
                outcome: PollOutcome::Fetched {
                    feed: ParsedFeed {
                        title: None,
                        site_url: None,
                        entries: vec![EntryContent {
                            guid: "htmx-item-1".to_string(),
                            title: "Ubuntu.26.04.LTS.ISO".to_string(),
                            entry_url: HttpUrl::parse("https://example.org/ubuntu"),
                            download_url: PayloadUrl::parse(
                                "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
                            ),
                            payload_kind: PayloadKind::Magnet,
                            size_bytes: Some(2_147_483_648),
                            seeders: Some(42),
                            peers: Some(5),
                            category: Some("Linux".to_string()),
                            infohash: None,
                            summary: SanitizedHtml::from_raw("<p>Clean ISO release</p>"),
                            published_at: Some(now),
                        }],
                    },
                    cache: CacheValidators::default(),
                },
            },
        )
        .await
        .unwrap();

    let entry_id = store
        .list_entries(&EntryFilter::default())
        .await
        .unwrap()
        .entries[0]
        .id;

    let fetcher = FeedFetcher::new(&cfg.http).unwrap();
    let dispatcher = Dispatcher::new(&cfg.http, Vec::new()).unwrap();
    let poller = PollerHandle::new();
    let svc = AppService::new(store, fetcher, dispatcher, poller, Arc::new(cfg));
    let app = build_router(svc);

    // 1. Vendored htmx.min.js is served locally
    let htmx_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/static/htmx.min.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(htmx_resp.status(), StatusCode::OK);
    let htmx_body = htmx_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(htmx_body.len() > 20_000);

    // 2. Full SSR pages contain zero inline `style="` attributes
    for uri in ["/", &format!("/entries/{entry_id}"), "/watchlists"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let html = String::from_utf8(
            resp.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(
            !html.contains("style=\""),
            "found inline style attribute in {uri}"
        );
        assert!(html.contains("/static/htmx.min.js"));
    }

    // 3. Toggle read partial returns updated row + OOB nav counts
    let read_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/partials/entries/{entry_id}/toggle-read"))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("status=unread&view=list"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(read_resp.status(), StatusCode::OK);
    let read_html = String::from_utf8(
        read_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(read_html.contains("is-read"));
    assert!(read_html.contains(r#"id="nav-unread-count" hx-swap-oob="outerHTML">0<"#));

    // 4. Toggle star partial on detail view returns detail shell + OOB starred count
    let star_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/partials/entries/{entry_id}/toggle-star"))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("view=detail"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(star_resp.status(), StatusCode::OK);
    let star_html = String::from_utf8(
        star_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(star_html.contains(r#"id="entry-detail-shell""#));
    assert!(star_html.contains("★ Starred"));
    assert!(star_html.contains(r#"id="nav-starred-count" hx-swap-oob="outerHTML">1<"#));

    // 5. Feed preview partial renders server-side HTML entries
    let preview_url = format!("{}/preview.xml", mock_server.uri());
    let encoded: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("feed_url", &preview_url)
        .finish();
    let preview_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/partials/watchlists/preview")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(encoded))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(preview_resp.status(), StatusCode::OK);
    let preview_html = String::from_utf8(
        preview_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(preview_html.contains("Knaben Search - Linux 2160p"));
    assert!(preview_html.contains("Ubuntu.26.04.LTS.Desktop.amd64.ISO"));

    // 6. Edit watchlist partial updates title and returns refreshed watchlists card
    let edit_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/partials/watchlists/{}/edit", wl.id))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(
                    "title=Renamed+Via+HTMX&tag=linux&poll_interval_secs=900",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(edit_resp.status(), StatusCode::OK);
    let edit_html = String::from_utf8(
        edit_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(edit_html.contains(r#"id="watchlists-table-card""#));
    assert!(edit_html.contains("Renamed Via HTMX"));
    assert!(edit_html.contains("#linux"));
    assert!(edit_html.contains("15m"));
}
