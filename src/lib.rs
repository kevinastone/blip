pub mod api;
pub mod config;
pub mod dispatch;
pub mod domain;
pub mod entities;
pub mod error;
pub mod feeds;
pub mod metrics;
pub mod migrator;
pub mod poller;
pub mod service;
pub mod store;
pub mod web;

use std::time::Instant;

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::header::{HeaderName, HeaderValue};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;

use crate::metrics::MetricsRegistry;
use crate::service::AppService;

const CSP_HEADER: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

pub fn build_router(service: AppService) -> Router {
    let metrics = service.metrics().clone();
    Router::new()
        .merge(api::router())
        .merge(web::router())
        .layer(middleware::from_fn_with_state(metrics, track_http_metrics))
        .layer(middleware::from_fn(csrf_and_security_headers))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .with_state(service)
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

async fn csrf_and_security_headers(req: Request, next: Next) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
        && !is_same_origin_request(&req)
    {
        return (StatusCode::FORBIDDEN, "cross-origin request rejected").into_response();
    }

    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP_HEADER),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    resp
}

fn is_same_origin_request(req: &Request) -> bool {
    let headers = req.headers();

    // Modern browsers always send Sec-Fetch-Site on fetch/XHR/form submissions.
    if let Some(sfs) = headers
        .get(HeaderName::from_static("sec-fetch-site"))
        .and_then(|v| v.to_str().ok())
    {
        return sfs.eq_ignore_ascii_case("same-origin") || sfs.eq_ignore_ascii_case("none");
    }

    // Fallback for older browsers or explicit Origin headers without Sec-Fetch-Site.
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let Ok(origin_url) = url::Url::parse(origin) else {
            return false;
        };
        let Some(origin_host) = origin_url.host_str() else {
            return false;
        };
        let origin_authority = match origin_url.port() {
            Some(port) => format!("{origin_host}:{port}"),
            None => origin_host.to_string(),
        };

        let target_host = headers
            .get(HeaderName::from_static("x-forwarded-host"))
            .or_else(|| headers.get(header::HOST))
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim);

        return match target_host {
            Some(host) if !host.is_empty() => {
                host.eq_ignore_ascii_case(&origin_authority)
                    || host.eq_ignore_ascii_case(origin_host)
            }
            _ => false,
        };
    }

    // Non-browser clients (curl, CLI tools, internal health/automation) omit both headers.
    true
}
