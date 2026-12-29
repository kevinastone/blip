use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use blip::build_router;
use blip::config::{
    AppConfig, DeclarativeTarget, JitterRatio, NonEmptyString, QbittorrentAuth, QbittorrentTarget,
    SabnzbdTarget, TargetDriver, TargetRouting, WebhookTarget,
};
use blip::dispatch::Dispatcher;
use blip::domain::{EntryFilter, HttpUrl, PayloadKind};
use blip::ingest::{FeedFetcher, PollerHandle, poll_due_batch};
use blip::service::AppService;
use blip::storage::Store;

use crate::fixtures::{SAMPLE_NEWZNAB_XML, SAMPLE_TORZNAB_XML};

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
    cfg.polling.jitter_ratio = JitterRatio::try_new(0.0).unwrap();
    cfg.targets = vec![
        DeclarativeTarget {
            id: NonEmptyString::try_new("sab").unwrap(),
            name: NonEmptyString::try_new("SABnzbd").unwrap(),
            routing: TargetRouting {
                auto_mark_read: true,
                ..Default::default()
            },
            driver: TargetDriver::Sabnzbd(SabnzbdTarget {
                url: HttpUrl::parse(&sab_server.uri()).unwrap(),
                api_key: "sab-secret-key".parse().unwrap(),
                category: Some("uhd".parse().unwrap()),
                proxy_fetch: false,
            }),
        },
        DeclarativeTarget {
            id: NonEmptyString::try_new("qbit").unwrap(),
            name: NonEmptyString::try_new("qBittorrent").unwrap(),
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
                category: Some("isos".parse().unwrap()),
                tags: vec!["blip".to_string()],
                paused: true,
                proxy_fetch: false,
            }),
        },
        DeclarativeTarget {
            id: NonEmptyString::try_new("hook").unwrap(),
            name: NonEmptyString::try_new("Webhook").unwrap(),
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
            "url": format!("{}{}", feed_server.uri(), url_path),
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
