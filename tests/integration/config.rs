use blip::config::{AppConfig, DatabaseConfig, MaxConnections, ReconcileMode};
use blip::domain::{PollInterval, SecretFeedUrl, WatchlistSpec};
use blip::storage::Store;

#[tokio::test]
async fn declarative_reconcile_inheritance_and_strict_pruning() {
    let db_cfg = DatabaseConfig {
        url: "sqlite::memory:".to_string(),
        max_connections: MaxConnections::try_new(1).unwrap(),
        min_connections: 1,
    };

    let store = Store::connect_and_migrate(&db_cfg, PollInterval::default())
        .await
        .expect("migrate sqlite");

    let declared = vec![
        WatchlistSpec {
            url: SecretFeedUrl::parse("https://example.org/rss1.xml").unwrap(),
            title: Some("Declarative Feed 1".parse().unwrap()),
            tag: Some("movies".parse().unwrap()),
            poll_interval_secs: None, // inherits global default!
            enabled: true,
        },
        WatchlistSpec {
            url: SecretFeedUrl::parse("https://example.org/rss2.xml").unwrap(),
            title: Some("Declarative Feed 2".parse().unwrap()),
            tag: Some("tv".parse().unwrap()),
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
    url: "https://indexer.example/rss?apikey=${BLIP_TEST_INDEXER_KEY}"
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
        cfg.watchlists[0].url.expose_secret(),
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
    url: "https://www.kernel.org/feeds/kdist.xml"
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
    url: "https://nzb.example/api?t=search&apikey=${BLIP_TEST_INDEXER_KEY}"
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
            r#"[{"title":"Env Injected Feed","url":"https://knaben.example/rss/env"}]"#,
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
    assert_eq!(merged.polling.concurrency.into_inner(), 8); // overridden by BLIP__POLLING__CONCURRENCY
    assert_eq!(merged.database.max_connections.into_inner(), 24); // set by BLIP__DATABASE__MAX_CONNECTIONS
    assert_eq!(merged.ui.default_sort.as_str(), "oldest"); // set by BLIP__UI__DEFAULT_SORT
    assert_eq!(merged.http.timeout_secs.into_inner(), 42); // from override.toml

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
        merged.watchlists[1].url.expose_secret(),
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
