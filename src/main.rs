use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

use blip::build_router;
use blip::config::{AppConfig, LogFormat};
use blip::dispatch::Dispatcher;
use blip::ingest::{FeedFetcher, Poller, RetentionWorker, WorkerSet};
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

    let fetcher = FeedFetcher::new(&config.http)?;
    let dispatcher = Dispatcher::new(&config.http, config.targets.clone())?;

    let shutdown = spawn_shutdown_signal();
    let workers = WorkerSet::new(shutdown.clone());
    let poller = Poller::new(
        store.clone(),
        fetcher.clone(),
        config.polling.clone(),
        metrics.clone(),
    )
    .spawn(&workers);
    RetentionWorker::new(store.clone(), config.retention.clone(), metrics.clone()).spawn(&workers);

    // Trigger an immediate initial check for any due watchlists on startup
    poller.trigger_now();

    let drain_timeout =
        Duration::from_secs(config.http.timeout_secs.into_inner().saturating_add(5));
    let bind_addr = config.server.bind_addr;
    let service = AppService::new(
        store.clone(),
        fetcher,
        dispatcher,
        poller,
        metrics.clone(),
        Arc::new(config),
    )
    .with_shutdown(shutdown.clone());
    let app = build_router(service);

    let listener = TcpListener::bind(bind_addr).await?;
    tracing::info!(%bind_addr, "blip HTTP server listening");

    let server = async {
        tokio::select! {
            res = axum::serve(listener, app)
                .with_graceful_shutdown(shutdown.clone().cancelled_owned()) => res,
            () = async {
                shutdown.cancelled().await;
                tokio::time::sleep(drain_timeout).await;
            } => {
                tracing::warn!(
                    timeout_secs = drain_timeout.as_secs(),
                    "HTTP server exceeded drain timeout; forcing close"
                );
                Ok(())
            }
        }
    };
    let workers_drain = async {
        workers.wait(drain_timeout).await;
        Ok::<(), std::io::Error>(())
    };

    // Phase 1: concurrently drain HTTP/SSE requests and tracked background workers.
    let serve_res = tokio::try_join!(server, workers_drain);
    shutdown.cancel();

    // Phase 2: concurrently close independent database and telemetry sinks.
    tokio::join!(store.close(), async { metrics.shutdown() });
    serve_res?;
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

fn spawn_shutdown_signal() -> CancellationToken {
    let token = CancellationToken::new();
    let signal_token = token.clone();
    tokio::spawn(async move {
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
            () = ctrl_c => {}
            () = terminate => {}
        }
        tracing::info!("received shutdown signal, draining HTTP requests and background workers");
        signal_token.cancel();
    });
    token
}
