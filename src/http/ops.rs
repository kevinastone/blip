use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::http::header;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::error::AppResult;
use crate::metrics::MetricsRegistry;
use crate::service::AppService;

/// Attaches operational endpoints (`/healthz`, `/readyz`, and optionally `/metrics`
/// along with the HTTP metrics middleware) to the application router.
pub fn attach(router: Router<AppService>, service: &AppService) -> Router<AppService> {
    let router = router
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz));

    if service.config().metrics.enabled {
        router
            .route("/metrics", get(prometheus_metrics))
            .layer(middleware::from_fn_with_state(
                service.metrics().clone(),
                track_http_metrics,
            ))
    } else {
        router
    }
}

async fn track_http_metrics(
    State(metrics): State<MetricsRegistry>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().as_str().to_string();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "unmatched".to_string());
    let started = Instant::now();

    let resp = next.run(req).await;
    if route != "/metrics" {
        metrics.record_http_request(&method, &route, resp.status().as_u16(), started.elapsed());
    }
    resp
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
}

#[derive(Serialize)]
struct ReadyResponse {
    status: &'static str,
    database_backend: &'static str,
}

async fn healthz() -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok" })
}

async fn readyz(State(svc): State<AppService>) -> AppResult<Json<ReadyResponse>> {
    svc.ping_db().await?;
    Ok(Json(ReadyResponse {
        status: "ready",
        database_backend: svc.backend_name(),
    }))
}

async fn prometheus_metrics(State(svc): State<AppService>) -> AppResult<Response> {
    let watchlists = svc.list_watchlists().await?;
    let counts = svc.entry_counts().await?;
    let body = svc
        .metrics()
        .render_prometheus(svc.backend_name(), &watchlists, &counts);

    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response())
}
