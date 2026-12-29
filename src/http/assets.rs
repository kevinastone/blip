use axum::Router;
use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rust_embed::Embed;

use crate::service::AppService;

#[derive(Embed)]
#[folder = "static/"]
struct StaticAssets;

pub fn router() -> Router<AppService> {
    Router::new()
        .route("/favicon.svg", get(|| async { serve_asset("favicon.svg") }))
        .route("/static/{*path}", get(serve_static))
}

async fn serve_static(Path(path): Path<String>) -> Response {
    serve_asset(&path)
}

fn serve_asset(path: &str) -> Response {
    match StaticAssets::get(path) {
        Some(file) => (
            [(header::CONTENT_TYPE, file.metadata.mimetype())],
            file.data,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
