use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

use blip::build_router;
use blip::config::AppConfig;
use blip::dispatch::Dispatcher;
use blip::ingest::FeedFetcher;
use blip::service::AppService;
use blip::storage::Store;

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
                    r#"{"title":"Metrics Feed","tag":"uhd","url":"https://indexer.example/api?apikey=metrics_secret_99"}"#,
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
    assert!(body.contains("blip_build_info{database_backend=\"sqlite\",version="));
    assert!(body.contains("blip_watchlists_total 1"));
    assert!(body.contains("blip_watchlists_enabled 1"));
    assert!(body.contains("blip_watchlist_consecutive_failures{tag=\"uhd\",title=\"Metrics Feed\",watchlist_id=\"1\"} 0"));
    assert!(body.contains("blip_entries_total{status=\"unread\"} 0"));
    assert!(body.contains("blip_poll_runs_total{outcome=\"fetched\"} 0"));
    assert!(body.contains(
        "blip_http_requests_total{method=\"POST\",route=\"/api/v1/watchlists\",status=\"201\"} 1"
    ));
    assert!(body.contains(
        "blip_http_request_duration_seconds_bucket{method=\"POST\",route=\"/api/v1/watchlists\",status=\"201\",le=\"+Inf\"} 1"
    ));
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
