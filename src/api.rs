use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::dispatch::{DispatchReceipt, TargetSummary};
use crate::domain::{
    BulkMarkReadInput, CreateWatchlistInput, Entry, EntryCounts, EntryFilter, EntryListPage,
    EntrySortOrder, EntryStatusFilter, UpdateEntryInput, UpdateWatchlistInput, Watchlist,
};
use crate::error::AppResult;
use crate::feeds::ParsedFeed;
use crate::service::AppService;

pub fn router() -> Router<AppService> {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(prometheus_metrics))
        .route("/api/v1/status", get(status))
        .route("/api/v1/tags", get(list_tags))
        .route("/api/v1/targets", get(list_targets))
        .route(
            "/api/v1/watchlists",
            get(list_watchlists).post(create_watchlist),
        )
        .route("/api/v1/watchlists/preview", post(preview_watchlist))
        .route("/api/v1/watchlists/refresh", post(refresh_all_watchlists))
        .route(
            "/api/v1/watchlists/{id}",
            get(get_watchlist)
                .patch(update_watchlist)
                .delete(delete_watchlist),
        )
        .route("/api/v1/watchlists/{id}/refresh", post(refresh_watchlist))
        .route("/api/v1/entries", get(list_entries))
        .route("/api/v1/entries/mark-read", post(bulk_mark_read))
        .route("/api/v1/entries/{id}", get(get_entry).patch(update_entry))
        .route("/api/v1/entries/{id}/dispatch", post(dispatch_entry))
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

#[derive(Serialize)]
struct StatusResponse {
    version: &'static str,
    database_backend: &'static str,
    reconcile_mode: &'static str,
    default_sort: &'static str,
    polling_enabled: bool,
    default_poll_interval_secs: i32,
    retention_days: Option<i64>,
    watchlist_count: usize,
    counts: EntryCounts,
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
    if !svc.config().metrics.enabled {
        return Ok((StatusCode::NOT_FOUND, "metrics endpoint disabled").into_response());
    }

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

async fn status(State(svc): State<AppService>) -> AppResult<Json<StatusResponse>> {
    let watchlists = svc.list_watchlists().await?;
    let counts = svc.entry_counts().await?;
    let cfg = svc.config();

    Ok(Json(StatusResponse {
        version: env!("CARGO_PKG_VERSION"),
        database_backend: svc.backend_name(),
        reconcile_mode: cfg.reconcile.mode.as_str(),
        default_sort: cfg.ui.default_sort.as_str(),
        polling_enabled: cfg.polling.enabled,
        default_poll_interval_secs: cfg.polling.default_interval_secs,
        retention_days: cfg
            .retention
            .enabled
            .then_some(cfg.retention.prune_read_after_days),
        watchlist_count: watchlists.len(),
        counts,
    }))
}

async fn list_tags(State(svc): State<AppService>) -> AppResult<Json<Vec<String>>> {
    let tags = svc.list_tags().await?;
    Ok(Json(tags))
}

#[derive(Serialize)]
struct WatchlistDto {
    #[serde(flatten)]
    inner: Watchlist,
    masked_feed_url: String,
}

impl From<Watchlist> for WatchlistDto {
    fn from(w: Watchlist) -> Self {
        let masked_feed_url = w.masked_feed_url();
        Self {
            inner: w,
            masked_feed_url,
        }
    }
}

async fn list_watchlists(State(svc): State<AppService>) -> AppResult<Json<Vec<WatchlistDto>>> {
    let items = svc.list_watchlists().await?;
    Ok(Json(items.into_iter().map(WatchlistDto::from).collect()))
}

async fn get_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<Json<WatchlistDto>> {
    let item = svc.get_watchlist(id).await?;
    Ok(Json(WatchlistDto::from(item)))
}

async fn create_watchlist(
    State(svc): State<AppService>,
    Json(input): Json<CreateWatchlistInput>,
) -> AppResult<(StatusCode, Json<WatchlistDto>)> {
    let created = svc.create_watchlist(input).await?;
    Ok((StatusCode::CREATED, Json(WatchlistDto::from(created))))
}

#[derive(Deserialize)]
struct PreviewRequest {
    feed_url: String,
}

async fn preview_watchlist(
    State(svc): State<AppService>,
    Json(req): Json<PreviewRequest>,
) -> AppResult<Json<ParsedFeed>> {
    let mut parsed = svc.preview_feed(&req.feed_url).await?;
    parsed.entries.truncate(25);
    Ok(Json(parsed))
}

async fn update_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Json(input): Json<UpdateWatchlistInput>,
) -> AppResult<Json<WatchlistDto>> {
    let updated = svc.update_watchlist(id, input).await?;
    Ok(Json(WatchlistDto::from(updated)))
}

async fn delete_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<StatusCode> {
    svc.delete_watchlist(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct RefreshResponse {
    queued: u64,
}

async fn refresh_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<Json<RefreshResponse>> {
    svc.refresh_watchlist(id).await?;
    Ok(Json(RefreshResponse { queued: 1 }))
}

async fn refresh_all_watchlists(State(svc): State<AppService>) -> AppResult<Json<RefreshResponse>> {
    let queued = svc.refresh_all_watchlists().await?;
    Ok(Json(RefreshResponse { queued }))
}

#[derive(Debug, Default, Deserialize)]
pub struct EntriesQueryParams {
    pub status: Option<String>,
    pub starred: Option<bool>,
    pub watchlist_id: Option<i64>,
    pub tag: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
}

impl EntriesQueryParams {
    pub fn into_filter(self, default_sort: EntrySortOrder) -> EntryFilter {
        EntryFilter {
            status: EntryStatusFilter::from_param(self.status.as_deref()),
            starred_only: self.starred.unwrap_or(false),
            watchlist_id: self.watchlist_id,
            tag: self.tag.filter(|s| !s.trim().is_empty()),
            query: self.q.filter(|s| !s.trim().is_empty()),
            sort: EntrySortOrder::from_param(self.sort.as_deref(), default_sort),
            limit: self.limit.unwrap_or(100).clamp(1, 500),
            offset: self.offset.unwrap_or(0),
        }
    }
}

async fn list_entries(
    State(svc): State<AppService>,
    Query(params): Query<EntriesQueryParams>,
) -> AppResult<Json<EntryListPage>> {
    let default_sort = svc.config().ui.default_sort;
    let page = svc.list_entries(&params.into_filter(default_sort)).await?;
    Ok(Json(page))
}

async fn get_entry(State(svc): State<AppService>, Path(id): Path<i64>) -> AppResult<Json<Entry>> {
    let entry = svc.get_entry(id).await?;
    Ok(Json(entry))
}

#[derive(Serialize)]
struct EntryUpdateResponse {
    entry: Entry,
    counts: EntryCounts,
}

async fn update_entry(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Json(input): Json<UpdateEntryInput>,
) -> AppResult<Json<EntryUpdateResponse>> {
    let entry = svc.update_entry(id, input).await?;
    let counts = svc.entry_counts().await?;
    Ok(Json(EntryUpdateResponse { entry, counts }))
}

#[derive(Serialize)]
struct BulkMarkReadResponse {
    marked_read: u64,
    counts: EntryCounts,
}

async fn bulk_mark_read(
    State(svc): State<AppService>,
    Json(input): Json<BulkMarkReadInput>,
) -> AppResult<Json<BulkMarkReadResponse>> {
    let marked_read = svc.bulk_mark_read(&input).await?;
    let counts = svc.entry_counts().await?;
    Ok(Json(BulkMarkReadResponse {
        marked_read,
        counts,
    }))
}

async fn list_targets(State(svc): State<AppService>) -> Json<Vec<TargetSummary>> {
    Json(svc.list_targets())
}

#[derive(Deserialize)]
struct DispatchRequest {
    target_id: String,
}

#[derive(Serialize)]
struct DispatchResponse {
    receipt: DispatchReceipt,
    entry: Entry,
    counts: EntryCounts,
}

async fn dispatch_entry(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Json(req): Json<DispatchRequest>,
) -> AppResult<Json<DispatchResponse>> {
    let (receipt, entry) = svc.dispatch_entry(id, &req.target_id).await?;
    let counts = svc.entry_counts().await?;
    Ok(Json(DispatchResponse {
        receipt,
        entry,
        counts,
    }))
}
