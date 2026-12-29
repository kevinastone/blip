use std::sync::Arc;

use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use blip::build_router;
use blip::config::{AppConfig, LogFormat};
use blip::dispatch::Dispatcher;
use blip::ingest::{FeedFetcher, spawn_background_workers_with_metrics};
use blip::metrics::MetricsRegistry;
use blip::service::AppService;
use blip::storage::Store;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    init_tracing(config.server.log_format);

    let store =
        Store::connect_and_migrate(&config.database, config.polling.default_interval_secs).await?;

    tracing::info!(
        backend = store.backend_name(),
        reconcile_mode = config.reconcile.mode.as_str(),
        declared_watchlists = config.watchlists.len(),
        configured_targets = config.targets.len(),
        "connected database and applied migrations"
    );

    if !config.watchlists.is_empty() || config.reconcile.mode == blip::config::ReconcileMode::Strict
    {
        let report = store
            .reconcile_watchlists(&config.watchlists, config.reconcile.mode)
            .await?;
        tracing::info!(
            created = report.created,
            updated = report.updated,
            pruned = report.pruned,
            mode = config.reconcile.mode.as_str(),
            "reconciled declarative watchlists"
        );
    }

    let metrics = MetricsRegistry::with_backend(store.backend_name())?;
    metrics.install_global();
    if let Ok((watchlists, counts)) =
        tokio::try_join!(store.list_watchlists(), store.entry_counts())
    {
        metrics.update_db_snapshot(store.backend_name(), watchlists, counts);
    }

    let fetcher = FeedFetcher::new(&config.http)?;
    let dispatcher = Dispatcher::new(&config.http, config.targets.clone())?;
    let poller = spawn_background_workers_with_metrics(
        store.clone(),
        fetcher.clone(),
        config.polling.clone(),
        config.retention.clone(),
        metrics.clone(),
    );
    // Trigger an immediate initial check for any due watchlists on startup
    poller.trigger_now();

    let bind_addr = config.server.bind_addr;
    let service = AppService::new(store, fetcher, dispatcher, poller, Arc::new(config));
    let app = build_router(service);

    let listener = TcpListener::bind(bind_addr).await?;
    tracing::info!(%bind_addr, "blip HTTP server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    metrics.shutdown();
    Ok(())
}

fn init_tracing(format: LogFormat) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("blip=info,tower_http=info"));

    match format {
        LogFormat::Json => {
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .json()
                .init();
        }
        LogFormat::Compact => {
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .compact()
                .init();
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("received shutdown signal, draining requests");
}
