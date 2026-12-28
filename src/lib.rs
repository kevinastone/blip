pub mod api;
pub mod config;
pub mod dispatch;
pub mod domain;
pub mod entities;
pub mod error;
pub mod feeds;
pub mod migrator;
pub mod poller;
pub mod service;
pub mod store;
pub mod web;

use axum::Router;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::service::AppService;

pub fn build_router(service: AppService) -> Router {
    Router::new()
        .merge(api::router())
        .merge(web::router())
        .layer(CompressionLayer::new())
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(service)
}
