use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

use blip::build_router;
use blip::config::AppConfig;
use blip::dispatch::Dispatcher;
use blip::ingest::{FeedFetcher, parse_feed_bytes};
use blip::service::AppService;
use blip::storage::Store;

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

    // 3. /api/v1/watchlists always masks url secrets and hides cache internals
    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Secret Feed","url":"https://indexer.example/api?t=search&apikey=supersecret123"}"#,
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
    assert!(create_json.get("feed_url").is_none());
    assert!(create_json.get("site_url").is_none());
    assert!(create_json.get("etag").is_none());
    assert!(
        create_json["url"]
            .as_str()
            .unwrap()
            .contains("apikey=%2A%2A%2A")
            || create_json["url"].as_str().unwrap().contains("apikey=***")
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
