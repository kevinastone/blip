use askama::Template;
use axum::Router;
use axum::extract::{Form, Path, State};
use axum::http::StatusCode;
use axum::http::header::HeaderName;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, post};
use serde::Deserialize;

use crate::dispatch::TargetSummary;
use crate::domain::{
    BulkMarkReadInput, Entry, EntryContent, EntryCounts, EntryScope, EntryStatusFilter,
    NonEmptyString, PollInterval, SecretFeedUrl, UpdateEntryInput, UpdateWatchlistInput,
    clean_opt_str,
};
use crate::error::AppResult;
use crate::service::AppService;

use super::{
    DispatchFeedback, HtmlTemplate, WatchlistsCard, format_human_utc, format_relative_time,
    format_size, format_swarm, open_label, watchlist_interval_label, watchlist_last_polled_label,
};

pub fn router() -> Router<AppService> {
    Router::new()
        .route("/entries/mark-read", post(partial_mark_read))
        .route("/entries/{id}/toggle-read", post(partial_toggle_read))
        .route("/entries/{id}/toggle-star", post(partial_toggle_star))
        .route("/entries/{id}/dispatch", post(partial_dispatch))
        .route("/watchlists/refresh", post(partial_refresh_all_watchlists))
        .route("/watchlists/preview", post(partial_preview_feed))
        .route("/watchlists/{id}/refresh", post(partial_refresh_watchlist))
        .route("/watchlists/{id}/toggle", post(partial_toggle_watchlist))
        .route("/watchlists/{id}/edit", post(partial_edit_watchlist))
        .route("/watchlists/{id}", delete(partial_delete_watchlist))
}

#[derive(Template)]
#[template(path = "partials/entry_row_oob.html")]
struct EntryRowPartialTemplate {
    item: Entry,
    status_param: &'static str,
    targets: Vec<TargetSummary>,
    counts: EntryCounts,
    dispatch_feedback: Option<DispatchFeedback>,
}

impl EntryRowPartialTemplate {
    fn targets_for<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = &'a TargetSummary> {
        self.targets.iter().filter(move |t| t.matches_entry(entry))
    }

    fn dispatch_feedback_for(&self, target_id: &str) -> Option<&DispatchFeedback> {
        self.dispatch_feedback
            .as_ref()
            .filter(|f| f.target_id == target_id)
    }
}

#[derive(Template)]
#[template(path = "partials/entry_detail_oob.html")]
struct EntryDetailPartialTemplate {
    entry: Entry,
    targets: Vec<TargetSummary>,
    counts: EntryCounts,
    dispatch_feedback: Option<DispatchFeedback>,
}

impl EntryDetailPartialTemplate {
    fn dispatch_feedback_for(&self, target_id: &str) -> Option<&DispatchFeedback> {
        self.dispatch_feedback
            .as_ref()
            .filter(|f| f.target_id == target_id)
    }
}

#[derive(Template)]
#[template(path = "partials/watchlists_card_oob.html")]
struct WatchlistsCardPartialTemplate {
    card: WatchlistsCard,
    counts: EntryCounts,
}

#[derive(Template)]
#[template(path = "partials/feed_preview.html")]
struct FeedPreviewPartialTemplate {
    feed_title: String,
    entries: Vec<EntryContent>,
    error: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct EntryPartialForm {
    status: Option<String>,
    view: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EntryDispatchForm {
    target_id: String,
    status: Option<String>,
    view: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct MarkReadForm {
    before_id: Option<String>,
    watchlist_id: Option<String>,
    tag: Option<String>,
    #[serde(alias = "query")]
    q: Option<String>,
}

impl From<MarkReadForm> for BulkMarkReadInput {
    fn from(form: MarkReadForm) -> Self {
        Self {
            entry_ids: None,
            before_id: form
                .before_id
                .as_deref()
                .and_then(|s| s.trim().parse::<i64>().ok()),
            scope: EntryScope {
                watchlist_id: form
                    .watchlist_id
                    .as_deref()
                    .and_then(|s| s.trim().parse::<i64>().ok()),
                tag: form.tag.and_then(|s| NonEmptyString::try_new(s).ok()),
                q: form.q.and_then(|s| NonEmptyString::try_new(s).ok()),
            },
        }
    }
}

#[derive(Debug, Deserialize)]
struct EditWatchlistForm {
    title: String,
    tag: Option<String>,
    poll_interval_secs: Option<String>,
    url: Option<String>,
}

impl EditWatchlistForm {
    fn into_update_input(self) -> Result<UpdateWatchlistInput, String> {
        let title =
            NonEmptyString::try_new(self.title).map_err(|_| "title cannot be empty".to_string())?;

        let poll_interval_secs = match clean_opt_str(self.poll_interval_secs.as_deref()) {
            Some(raw) => {
                let secs = raw
                    .parse::<i32>()
                    .map_err(|_| "invalid poll interval number".to_string())?;
                Some(Some(
                    PollInterval::try_new(secs).map_err(|e| e.to_string())?,
                ))
            }
            None => Some(None),
        };

        let url = match clean_opt_str(self.url.as_deref()) {
            Some(raw) => Some(SecretFeedUrl::parse(&raw)?),
            None => None,
        };

        Ok(UpdateWatchlistInput {
            title: Some(title),
            url,
            tag: Some(self.tag.and_then(|s| NonEmptyString::try_new(s).ok())),
            poll_interval_secs,
            enabled: None,
        })
    }
}

#[derive(Debug, Deserialize)]
struct PreviewFeedForm {
    url: Option<String>,
}

fn render_entry_partial(
    entry: Entry,
    svc: &AppService,
    counts: EntryCounts,
    view: Option<&str>,
    status: Option<&str>,
    dispatch_feedback: Option<DispatchFeedback>,
) -> Response {
    if view == Some("detail") {
        let targets = svc.matching_targets_for_entry(&entry);
        HtmlTemplate(EntryDetailPartialTemplate {
            entry,
            targets,
            counts,
            dispatch_feedback,
        })
        .into_response()
    } else {
        let targets = svc.list_targets();
        let status_param = EntryStatusFilter::from_param(status).as_str();
        HtmlTemplate(EntryRowPartialTemplate {
            item: entry,
            status_param,
            targets,
            counts,
            dispatch_feedback,
        })
        .into_response()
    }
}

async fn render_watchlists_card_partial(
    svc: &AppService,
    edit_error: Option<(i64, String)>,
) -> AppResult<Response> {
    let watchlists = svc.list_watchlists().await?;
    let counts = svc.entry_counts().await?;
    let cfg = svc.config();
    Ok(HtmlTemplate(WatchlistsCardPartialTemplate {
        card: WatchlistsCard {
            watchlists,
            reconcile_mode: cfg.reconcile.mode,
            default_poll_interval: cfg.polling.default_interval_secs,
            edit_error,
        },
        counts,
    })
    .into_response())
}

async fn partial_toggle_read(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Form(form): Form<EntryPartialForm>,
) -> AppResult<Response> {
    let current = svc.get_entry(id).await?;
    let updated = svc
        .update_entry(
            id,
            UpdateEntryInput {
                is_read: Some(!current.is_read),
                is_starred: None,
            },
        )
        .await?;
    let counts = svc.entry_counts().await?;
    Ok(render_entry_partial(
        updated,
        &svc,
        counts,
        form.view.as_deref(),
        form.status.as_deref(),
        None,
    ))
}

async fn partial_toggle_star(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Form(form): Form<EntryPartialForm>,
) -> AppResult<Response> {
    let current = svc.get_entry(id).await?;
    let updated = svc
        .update_entry(
            id,
            UpdateEntryInput {
                is_read: None,
                is_starred: Some(!current.is_starred),
            },
        )
        .await?;
    let counts = svc.entry_counts().await?;
    Ok(render_entry_partial(
        updated,
        &svc,
        counts,
        form.view.as_deref(),
        form.status.as_deref(),
        None,
    ))
}

async fn partial_dispatch(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Form(form): Form<EntryDispatchForm>,
) -> AppResult<Response> {
    let (entry, feedback) = match svc.dispatch_entry(id, &form.target_id).await {
        Ok((receipt, updated_entry)) => (
            updated_entry,
            DispatchFeedback {
                target_id: form.target_id,
                ok: true,
                message: receipt.message,
            },
        ),
        Err(err) => {
            let existing = svc.get_entry(id).await?;
            (
                existing,
                DispatchFeedback {
                    target_id: form.target_id,
                    ok: false,
                    message: err.to_string(),
                },
            )
        }
    };
    let counts = svc.entry_counts().await?;
    Ok(render_entry_partial(
        entry,
        &svc,
        counts,
        form.view.as_deref(),
        form.status.as_deref(),
        Some(feedback),
    ))
}

async fn partial_mark_read(
    State(svc): State<AppService>,
    Form(form): Form<MarkReadForm>,
) -> AppResult<Response> {
    let input = BulkMarkReadInput::from(form);
    svc.bulk_mark_read(&input).await?;
    Ok((
        [(HeaderName::from_static("hx-refresh"), "true")],
        StatusCode::OK,
    )
        .into_response())
}

async fn partial_refresh_all_watchlists(
    State(svc): State<AppService>,
) -> AppResult<Html<&'static str>> {
    svc.refresh_all_watchlists().await?;
    Ok(Html("Queued ✓"))
}

async fn partial_refresh_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<Html<&'static str>> {
    svc.refresh_watchlist(id).await?;
    Ok(Html("Queued ✓"))
}

async fn partial_toggle_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    let existing = svc.get_watchlist(id).await?;
    svc.update_watchlist(
        id,
        UpdateWatchlistInput {
            enabled: Some(!existing.enabled),
            ..Default::default()
        },
    )
    .await?;
    render_watchlists_card_partial(&svc, None).await
}

async fn partial_edit_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
    Form(form): Form<EditWatchlistForm>,
) -> AppResult<Response> {
    let input = match form.into_update_input() {
        Ok(input) => input,
        Err(msg) => return render_watchlists_card_partial(&svc, Some((id, msg))).await,
    };

    match svc.update_watchlist(id, input).await {
        Ok(_) => render_watchlists_card_partial(&svc, None).await,
        Err(err) => render_watchlists_card_partial(&svc, Some((id, err.to_string()))).await,
    }
}

async fn partial_delete_watchlist(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    svc.delete_watchlist(id).await?;
    render_watchlists_card_partial(&svc, None).await
}

async fn partial_preview_feed(
    State(svc): State<AppService>,
    Form(form): Form<PreviewFeedForm>,
) -> impl IntoResponse {
    let Some(trimmed) = clean_opt_str(form.url.as_deref()) else {
        return HtmlTemplate(FeedPreviewPartialTemplate {
            feed_title: String::new(),
            entries: Vec::new(),
            error: Some("Enter a feed URL to preview.".to_string()),
        });
    };

    match svc.preview_feed(&trimmed).await {
        Ok(mut parsed) => {
            parsed.entries.truncate(8);
            HtmlTemplate(FeedPreviewPartialTemplate {
                feed_title: parsed.title.unwrap_or_else(|| "Untitled Feed".to_string()),
                entries: parsed.entries,
                error: None,
            })
        }
        Err(err) => HtmlTemplate(FeedPreviewPartialTemplate {
            feed_title: String::new(),
            entries: Vec::new(),
            error: Some(err.to_string()),
        }),
    }
}
