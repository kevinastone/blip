use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use blip::build_router;
use blip::config::{AppConfig, ReconcileMode};
use blip::dispatch::Dispatcher;
use blip::domain::{
    CacheValidators, EntryContent, EntryFilter, HttpUrl, ParsedFeed, PayloadKind, PayloadUrl,
    PollInterval, PollOutcome, PollRecord, SanitizedHtml, SecretFeedUrl, WatchlistSpec,
};
use blip::ingest::{FeedFetcher, PollerHandle};
use blip::service::AppService;
use blip::storage::Store;

use crate::fixtures::SAMPLE_TORZNAB_XML;

#[tokio::test]
async fn watchlist_inline_edit_ui_and_patch_clear_fields() {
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
                url: SecretFeedUrl::parse(&format!("{}/preview.xml", mock_server.uri())).unwrap(),
                title: Some("HTMX Test Feed".parse().unwrap()),
                tag: Some("isos".parse().unwrap()),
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
        .append_pair("url", &preview_url)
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
