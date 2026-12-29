use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use regex::Regex;
use tower::ServiceExt;

use blip::build_router;
use blip::config::{AppConfig, ReconcileMode};
use blip::dispatch::Dispatcher;
use blip::domain::{PollInterval, SecretFeedUrl, WatchlistSpec};
use blip::ingest::FeedFetcher;
use blip::service::AppService;
use blip::storage::Store;

#[tokio::test]
async fn watchlist_patch_clear_fields_and_declarative_conflict_guard() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("edit.db");

    let mut cfg = AppConfig::default();
    cfg.database.url = format!("sqlite://{}?mode=rwc", db_path.display());
    cfg.polling.enabled = false;
    cfg.polling.default_interval_secs = PollInterval::default();

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    store
        .reconcile_watchlists(
            &[WatchlistSpec {
                url: SecretFeedUrl::parse("https://declarative.example/rss.xml").unwrap(),
                title: Some("Declarative Watchlist".parse().unwrap()),
                tag: Some("config".parse().unwrap()),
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
    let svc = AppService::new(
        store,
        fetcher,
        dispatcher,
        poller,
        blip::metrics::MetricsRegistry::new(),
        Arc::new(cfg),
    );
    let app = build_router(svc);

    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/watchlists")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Initial Feed","tag":"tv","poll_interval_secs":600,"url":"https://indexer.example/rss?apikey=secret99"}"#,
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
    assert!(!created["url"].as_str().unwrap().contains("secret99"));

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
}

#[tokio::test]
async fn embedded_vite_spa_assets_fallback_and_strict_csp() {
    let mut cfg = AppConfig::default();
    cfg.database.url = "sqlite::memory:".to_string();
    cfg.polling.enabled = false;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    let fetcher = FeedFetcher::new(&cfg.http).unwrap();
    let dispatcher = Dispatcher::new(&cfg.http, Vec::new()).unwrap();
    let poller = blip::ingest::PollerHandle::new();
    let svc = AppService::new(
        store,
        fetcher,
        dispatcher,
        poller,
        blip::metrics::MetricsRegistry::new(),
        Arc::new(cfg),
    );
    let app = build_router(svc);

    // 1. Unknown /api, /assets, and /static paths always return 404 (never index.html) with CSP headers
    for missing in [
        "/api/v1/does-not-exist",
        "/assets/missing-bundle.js",
        "/assets/../Cargo.toml",
        "/static/legacy.js",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(missing).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "for {missing}");
        let csp = resp
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("style-src 'self'"));
        assert!(csp.contains("style-src-attr 'unsafe-inline'"));
        assert!(csp.contains("script-src 'self'"));
    }

    // 2. When dist/ has been built (e.g. CI or after `pnpm run build`), verify SPA fallback and hashed assets
    if !std::path::Path::new("dist/index.html").exists() {
        return;
    }

    let mut index_html = String::new();
    for uri in ["/", "/entries/1", "/watchlists"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-cache"
        );
        let html = String::from_utf8(
            resp.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("__sveltekit_"));
        assert!(!html.contains("style=\""));
        if uri == "/" {
            index_html = html;
        }
    }

    let asset_re = Regex::new(r#"(?:/assets/[A-Za-z0-9._/-]+\.(?:js|css))"#).unwrap();
    let asset_paths: Vec<&str> = asset_re
        .find_iter(&index_html)
        .map(|m| m.as_str())
        .collect();
    assert!(
        asset_paths.iter().any(|p| p.ends_with(".js")),
        "expected hashed JS bundle in index.html"
    );
    assert!(
        asset_paths.iter().any(|p| p.ends_with(".css")),
        "expected hashed CSS bundle in index.html"
    );

    for asset_path in asset_paths {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(asset_path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "failed to fetch {asset_path}"
        );
        assert!(
            resp.headers()
                .get(header::CACHE_CONTROL)
                .unwrap()
                .to_str()
                .unwrap()
                .contains("immutable")
        );
    }

    let fav_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/favicon.svg")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fav_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn sse_events_stream_delivers_polled_notifications() {
    let mut cfg = AppConfig::default();
    cfg.database.url = "sqlite::memory:".to_string();
    cfg.polling.enabled = false;

    let store = Store::connect_and_migrate(&cfg.database, cfg.polling.default_interval_secs)
        .await
        .unwrap();
    let fetcher = FeedFetcher::new(&cfg.http).unwrap();
    let dispatcher = Dispatcher::new(&cfg.http, Vec::new()).unwrap();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let poller = blip::ingest::PollerHandle::new();
    let svc = AppService::new(
        store,
        fetcher,
        dispatcher,
        poller.clone(),
        blip::metrics::MetricsRegistry::new(),
        Arc::new(cfg),
    )
    .with_shutdown(shutdown.clone());
    let app = build_router(svc);

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/events")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(content_type.starts_with("text/event-stream"));
    assert_eq!(
        resp.headers()
            .get("x-accel-buffering")
            .and_then(|v| v.to_str().ok()),
        Some("no")
    );
    assert!(
        resp.headers().get(header::CONTENT_ENCODING).is_none(),
        "SSE stream must not be compressed"
    );

    let mut body = resp.into_body();
    let initial_frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .expect("timed out waiting for initial SSE comment frame")
        .expect("stream ended early")
        .expect("frame error");
    let initial_chunk = String::from_utf8(initial_frame.into_data().unwrap().to_vec()).unwrap();
    assert!(
        initial_chunk.contains(": connected"),
        "got: {initial_chunk}"
    );

    poller.notify_polled(2);

    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .expect("timed out waiting for SSE frame")
        .expect("stream ended early")
        .expect("frame error");
    let chunk = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(chunk.contains("event: polled"), "got: {chunk}");
    assert!(chunk.contains(r#"data: {"polled":2}"#), "got: {chunk}");

    // Cancelling the shared token closes open SSE streams immediately so HTTP server drain completes.
    shutdown.cancel();
    let eof = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .expect("timed out waiting for SSE stream EOF on shutdown");
    assert!(
        eof.is_none(),
        "expected SSE stream to close cleanly on shutdown"
    );
}
