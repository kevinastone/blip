use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::config::ReconcileMode;
use crate::dispatch::{DispatchReceipt, TargetSummary};
use crate::domain::{
    BulkMarkReadInput, EntriesQuery, Entry, EntryCounts, EntryListPage, EntrySortOrder, ParsedFeed,
    PollInterval, UpdateEntryInput, UpdateWatchlistInput, Watchlist, WatchlistSpec,
};
use crate::error::{AppError, AppResult};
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

/// JSON request extractor that maps Serde/domain newtype validation failures into
/// `400 Bad Request` structured [`AppError::Validation`] JSON responses.
struct AppJson<T>(T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = AppError;

    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(val)) => Ok(Self(val)),
            Err(JsonRejection::JsonDataError(err)) => Err(AppError::Validation(err.body_text())),
            Err(JsonRejection::JsonSyntaxError(err)) => Err(AppError::Validation(err.body_text())),
            Err(other) => Err(AppError::Validation(other.body_text())),
        }
    }
}

/// Generic envelope attaching live [`EntryCounts`] to mutation responses so UI pills update in one round-trip.
#[derive(Serialize)]
struct WithCounts<T> {
    #[serde(flatten)]
    payload: T,
    counts: EntryCounts,
}

async fn respond_with_counts<T: Serialize>(
    svc: &AppService,
    payload: T,
) -> AppResult<Json<WithCounts<T>>> {
    let counts = svc.entry_counts().await?;
    Ok(Json(WithCounts { payload, counts }))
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
struct PollingStatus {
    enabled: bool,
    default_interval_secs: PollInterval,
}

#[derive(Serialize)]
struct RetentionStatus {
    enabled: bool,
    max_entries_per_watchlist: usize,
}

#[derive(Serialize)]
struct StatusResponse {
    version: &'static str,
    database_backend: &'static str,
    reconcile_mode: ReconcileMode,
    default_sort: EntrySortOrder,
    polling: PollingStatus,
    retention: RetentionStatus,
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
        reconcile_mode: cfg.reconcile.mode,
        default_sort: cfg.ui.default_sort,
        polling: PollingStatus {
            enabled: cfg.polling.enabled,
            default_interval_secs: cfg.polling.default_interval_secs,
        },
        retention: RetentionStatus {
            enabled: cfg.retention.enabled,
            max_entries_per_watchlist: cfg.retention.max_entries_per_watchlist.into_inner(),
        },
        watchlist_count: watchlists.len(),
        counts,
    }))
}

async fn list_tags(State(svc): State<AppService>) -> AppResult<Json<Vec<String>>> {
    let tags = svc.list_tags().await?;
    Ok(Json(tags))
}

async fn list_watchlists(State(svc): State<AppService>) -> AppResult<Json<Vec<Watchlist>>> {
    let items = svc.list_watchlists().await?;
    Ok(Json(items))
}

async fn get_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<Json<Watchlist>> {
    let item = svc.get_watchlist(id).await?;
    Ok(Json(item))
}

async fn create_watchlist(
    State(svc): State<AppService>,
    AppJson(spec): AppJson<WatchlistSpec>,
) -> AppResult<(StatusCode, Json<Watchlist>)> {
    let created = svc.create_watchlist(spec).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    url: String,
}

async fn preview_watchlist(
    State(svc): State<AppService>,
    AppJson(req): AppJson<PreviewRequest>,
) -> AppResult<Json<ParsedFeed>> {
    let mut parsed = svc.preview_feed(&req.url).await?;
    parsed.entries.truncate(25);
    Ok(Json(parsed))
}

async fn update_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    AppJson(input): AppJson<UpdateWatchlistInput>,
) -> AppResult<Json<Watchlist>> {
    let updated = svc.update_watchlist(id, input).await?;
    Ok(Json(updated))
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

async fn list_entries(
    State(svc): State<AppService>,
    Query(query): Query<EntriesQuery>,
) -> AppResult<Json<EntryListPage>> {
    let default_sort = svc.config().ui.default_sort;
    let page = svc.list_entries(&query.into_filter(default_sort)).await?;
    Ok(Json(page))
}

async fn get_entry(State(svc): State<AppService>, Path(id): Path<i64>) -> AppResult<Json<Entry>> {
    let entry = svc.get_entry(id).await?;
    Ok(Json(entry))
}

#[derive(Serialize)]
struct EntryPayload {
    entry: Entry,
}

async fn update_entry(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    AppJson(input): AppJson<UpdateEntryInput>,
) -> AppResult<Json<WithCounts<EntryPayload>>> {
    let entry = svc.update_entry(id, input).await?;
    respond_with_counts(&svc, EntryPayload { entry }).await
}

#[derive(Serialize)]
struct MarkedReadPayload {
    marked_read: u64,
}

async fn bulk_mark_read(
    State(svc): State<AppService>,
    AppJson(input): AppJson<BulkMarkReadInput>,
) -> AppResult<Json<WithCounts<MarkedReadPayload>>> {
    let marked_read = svc.bulk_mark_read(&input).await?;
    respond_with_counts(&svc, MarkedReadPayload { marked_read }).await
}

async fn list_targets(State(svc): State<AppService>) -> Json<Vec<TargetSummary>> {
    Json(svc.list_targets())
}

#[derive(Deserialize)]
struct DispatchRequest {
    target_id: String,
}

#[derive(Serialize)]
struct DispatchedPayload {
    receipt: DispatchReceipt,
    entry: Entry,
}

async fn dispatch_entry(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    AppJson(req): AppJson<DispatchRequest>,
) -> AppResult<Json<WithCounts<DispatchedPayload>>> {
    let (receipt, entry) = svc.dispatch_entry(id, &req.target_id).await?;
    respond_with_counts(&svc, DispatchedPayload { receipt, entry }).await
}
