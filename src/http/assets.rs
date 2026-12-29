use std::sync::LazyLock;

use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rust_embed::Embed;

use crate::service::AppService;

#[derive(Embed)]
#[folder = "dist/"]
struct StaticAssets;

const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
const NO_CACHE: &str = "no-cache";

static CSP_HEADER: LazyLock<HeaderValue> = LazyLock::new(|| {
    let script_hashes = extract_index_script_hashes();
    let script_src = if script_hashes.is_empty() {
        "script-src 'self'".to_string()
    } else {
        format!("script-src 'self' {}", script_hashes.join(" "))
    };
    let value = format!(
        "default-src 'self'; {script_src}; style-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    );
    HeaderValue::from_str(&value).expect("valid CSP header value")
});

/// Returns the strict Content-Security-Policy header, automatically allowing any
/// `'sha256-...'` script hash emitted by SvelteKit's static SPA bootstrap in `dist/index.html`.
pub fn csp_header_value() -> &'static HeaderValue {
    &CSP_HEADER
}

fn extract_index_script_hashes() -> Vec<String> {
    let Some(index) = StaticAssets::get("index.html") else {
        return Vec::new();
    };
    let Ok(html) = std::str::from_utf8(&index.data) else {
        return Vec::new();
    };

    let mut hashes = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("'sha256-") {
        rest = &rest[pos + 1..];
        let Some(end) = rest.find('\'') else {
            break;
        };
        let token = &rest[..end];
        let digest = &token["sha256-".len()..];
        if !digest.is_empty()
            && digest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            hashes.push(format!("'{token}'"));
        }
        rest = &rest[end + 1..];
    }
    hashes
}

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
