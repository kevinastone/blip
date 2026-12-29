use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rust_embed::Embed;

use crate::service::AppService;

#[derive(Embed)]
#[folder = "dist/"]
#[cfg_attr(debug_assertions, allow_missing = true)]
struct StaticAssets;

const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
const NO_CACHE: &str = "no-cache";

pub fn router() -> Router<AppService> {
    Router::new()
        .route(
            "/favicon.svg",
            get(|| async { serve_asset("favicon.svg", NO_CACHE) }),
        )
        .route("/assets/{*path}", get(serve_hashed_asset))
}

async fn serve_hashed_asset(Path(path): Path<String>) -> Response {
    serve_asset(&format!("assets/{path}"), IMMUTABLE_CACHE)
}

/// Serves `index.html` for client-side SPA routes while returning `404` for unknown API or asset paths.
pub async fn serve_spa_fallback(uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/")
        || path == "/api"
        || path.starts_with("/assets/")
        || path.starts_with("/static/")
        || matches!(path, "/metrics" | "/healthz" | "/readyz")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_asset("index.html", NO_CACHE)
}

fn serve_asset(path: &str, cache_control: &'static str) -> Response {
    match StaticAssets::get(path) {
        Some(file) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_str(file.metadata.mimetype())
                        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
                ),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(cache_control),
                ),
            ],
            file.data,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
