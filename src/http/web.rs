use askama::Template;
use axum::Router;
use axum::extract::rejection::FormRejection;
use axum::extract::{Form, Path, Query, State};
use axum::http::header::HeaderName;
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::config::ReconcileMode;
use crate::dispatch::TargetSummary;
use crate::domain::{
    BulkMarkReadInput, EntriesQuery, Entry, EntryContent, EntryCounts, EntryFilter, EntryListPage,
    EntryScope, EntrySortOrder, EntryStatusFilter, PayloadKind, PollInterval, SecretFeedUrl,
    UpdateEntryInput, UpdateWatchlistInput, Watchlist, WatchlistSpec, clean_opt_str,
};
use crate::error::{AppError, AppResult};
use crate::service::AppService;

const APP_CSS: &str = include_str!("../../static/app.css");
const APP_JS: &str = include_str!("../../static/app.js");
const HTMX_JS: &str = include_str!("../../static/htmx.min.js");
const FAVICON_SVG: &str = include_str!("../../static/favicon.svg");

pub fn router() -> Router<AppService> {
    Router::new()
        .route("/", get(entries_page))
        .route("/entries/{id}", get(entry_detail_page))
        .route(
            "/watchlists",
            get(watchlists_page).post(create_watchlist_form),
        )
        .route("/partials/entries/mark-read", post(partial_mark_read))
        .route(
            "/partials/entries/{id}/toggle-read",
            post(partial_toggle_read),
        )
        .route(
            "/partials/entries/{id}/toggle-star",
            post(partial_toggle_star),
        )
        .route("/partials/entries/{id}/dispatch", post(partial_dispatch))
        .route(
            "/partials/watchlists/refresh",
            post(partial_refresh_all_watchlists),
        )
        .route("/partials/watchlists/preview", post(partial_preview_feed))
        .route(
            "/partials/watchlists/{id}/refresh",
            post(partial_refresh_watchlist),
        )
        .route(
            "/partials/watchlists/{id}/toggle",
            post(partial_toggle_watchlist),
        )
        .route(
            "/partials/watchlists/{id}/edit",
            post(partial_edit_watchlist),
        )
        .route(
            "/partials/watchlists/{id}",
            delete(partial_delete_watchlist),
        )
        .route("/favicon.svg", get(serve_favicon))
        .route("/static/app.css", get(serve_css))
        .route("/static/app.js", get(serve_js))
        .route("/static/htmx.min.js", get(serve_htmx))
}

async fn serve_favicon() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        FAVICON_SVG,
    )
}

async fn serve_css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], APP_CSS)
}

async fn serve_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        APP_JS,
    )
}

async fn serve_htmx() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        HTMX_JS,
    )
}

struct HtmlTemplate<T>(T);

impl<T: Template> IntoResponse for HtmlTemplate<T> {
    fn into_response(self) -> Response {
        match self.0.render() {
            Ok(html) => Html(html).into_response(),
            Err(err) => {
                tracing::error!(error = %err, "template render failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "Template render failed").into_response()
            }
        }
    }
}

/// Shared navigation & layout header state across all full SSR pages (`layout.html`).
struct PageChrome {
    title: String,
    active_nav: &'static str,
    counts: EntryCounts,
}

struct DispatchFeedback {
    target_id: String,
    ok: bool,
    message: String,
}

#[derive(Template)]
#[template(path = "entries.html")]
struct EntriesTemplate {
    chrome: PageChrome,
    filter: EntryFilter,
    default_sort: EntrySortOrder,
    page: EntryListPage,
    watchlists: Vec<Watchlist>,
    tags: Vec<String>,
    targets: Vec<TargetSummary>,
}

impl EntriesTemplate {
    fn status_param(&self) -> &'static str {
        self.filter.status.as_str()
    }

    fn selected_sort(&self) -> &'static str {
        self.filter.sort.as_str()
    }

    fn query_val(&self) -> &str {
        self.filter.scope.q.as_deref().unwrap_or("")
    }

    fn is_watchlist_selected(&self, id: &i64) -> bool {
        self.filter.scope.watchlist_id == Some(*id)
    }

    fn is_tag_selected(&self, tag: &str) -> bool {
        self.filter.scope.tag.as_deref() == Some(tag)
    }

    fn has_active_filters(&self) -> bool {
        self.filter.has_active_filters(self.default_sort)
    }

    fn max_visible_id(&self) -> Option<i64> {
        self.page.entries.iter().map(|e| e.id).max()
    }

    fn has_unread_in_view(&self) -> bool {
        self.page.entries.iter().any(|e| !e.is_read)
    }

    fn unread_url(&self) -> String {
        self.filter
            .to_status_url(EntryStatusFilter::Unread, self.default_sort)
    }

    fn all_url(&self) -> String {
        self.filter
            .to_status_url(EntryStatusFilter::All, self.default_sort)
    }

    fn prev_url(&self) -> String {
        self.filter.to_page_url(self.page.pagination.prev_offset())
    }

    fn next_url(&self) -> String {
        self.filter.to_page_url(self.page.pagination.next_offset())
    }

    fn targets_for<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = &'a TargetSummary> {
        self.targets.iter().filter(move |t| t.matches_entry(entry))
    }

    fn dispatch_feedback_for(&self, _target_id: &str) -> Option<&DispatchFeedback> {
        None
    }
}

#[derive(Template)]
#[template(path = "entry.html")]
struct EntryDetailTemplate {
    chrome: PageChrome,
    entry: Entry,
    targets: Vec<TargetSummary>,
}

impl EntryDetailTemplate {
    fn dispatch_feedback_for(&self, _target_id: &str) -> Option<&DispatchFeedback> {
        None
    }
}

async fn entry_detail_page(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let entry = svc.get_entry(id).await?;
    let counts = svc.entry_counts().await?;
    let targets = svc.matching_targets_for_entry(&entry);
    let active_nav = if entry.is_starred {
        "starred"
    } else if !entry.is_read {
        "unread"
    } else {
        "all"
    };

    Ok(HtmlTemplate(EntryDetailTemplate {
        chrome: PageChrome {
            title: entry.title.clone(),
            active_nav,
            counts,
        },
        entry,
        targets,
    }))
}

async fn entries_page(
    State(svc): State<AppService>,
    Query(query): Query<EntriesQuery>,
) -> AppResult<impl IntoResponse> {
    let default_sort = svc.config().ui.default_sort;
    let filter = query.into_filter(default_sort);

    let page = svc.list_entries(&filter).await?;
    let watchlists = svc.list_watchlists().await?;
    let tags: Vec<String> = watchlists
        .iter()
        .filter_map(|wl| wl.tag.as_deref())
        .filter(|t| !t.is_empty())
        .map(ToOwned::to_owned)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let targets = svc.list_targets();

    let active_nav = if filter.starred_only {
        "starred"
    } else {
        match filter.status {
            EntryStatusFilter::Unread => "unread",
            EntryStatusFilter::All | EntryStatusFilter::Read => "all",
        }
    };

    let title = match active_nav {
        "starred" => "Starred Releases".to_string(),
        "all" => "All Releases".to_string(),
        _ => format!("Unread ({})", page.counts.unread),
    };

    Ok(HtmlTemplate(EntriesTemplate {
        chrome: PageChrome {
            title,
            active_nav,
            counts: page.counts,
        },
        filter,
        default_sort,
        page,
        watchlists,
        tags,
        targets,
    }))
}

/// Shared view state for `partials/watchlists_card.html` across full page and htmx OOB partial renders.
struct WatchlistsCard {
    watchlists: Vec<Watchlist>,
    reconcile_mode: ReconcileMode,
    default_poll_interval: PollInterval,
    edit_error: Option<(i64, String)>,
}

impl WatchlistsCard {
    fn strict_mode(&self) -> bool {
        self.reconcile_mode == ReconcileMode::Strict
    }

    fn edit_error_for(&self, watchlist_id: &i64) -> Option<&str> {
        self.edit_error
            .as_ref()
            .filter(|(id, _)| id == watchlist_id)
            .map(|(_, msg)| msg.as_str())
    }
}

#[derive(Template)]
#[template(path = "watchlists.html")]
struct WatchlistsTemplate {
    chrome: PageChrome,
    card: WatchlistsCard,
    database_backend: &'static str,
    error_banner: String,
}

impl WatchlistsTemplate {
    fn default_interval_human(&self) -> String {
        let secs = self.card.default_poll_interval.as_secs();
        let short = format_interval_secs(secs);
        if secs % 60 == 0 {
            format!("{short} ({secs}s)")
        } else {
            short
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct WatchlistsPageQuery {
    error: Option<String>,
}

async fn watchlists_page(
    State(svc): State<AppService>,
    Query(q): Query<WatchlistsPageQuery>,
) -> AppResult<impl IntoResponse> {
    let counts = svc.entry_counts().await?;
    let watchlists = svc.list_watchlists().await?;
    let cfg = svc.config();

    Ok(HtmlTemplate(WatchlistsTemplate {
        chrome: PageChrome {
            title: "Watchlists".to_string(),
            active_nav: "watchlists",
            counts,
        },
        card: WatchlistsCard {
            watchlists,
            reconcile_mode: cfg.reconcile.mode,
            default_poll_interval: cfg.polling.default_interval_secs,
            edit_error: None,
        },
        database_backend: svc.backend_name(),
        error_banner: q.error.unwrap_or_default(),
    }))
}

async fn create_watchlist_form(
    State(svc): State<AppService>,
    form_res: Result<Form<WatchlistSpec>, FormRejection>,
) -> Redirect {
    let outcome = match form_res {
        Ok(Form(spec)) => svc.create_watchlist(spec).await.map(|_| ()),
        Err(rejection) => Err(AppError::Validation(rejection.body_text())),
    };

    match outcome {
        Ok(()) => Redirect::to("/watchlists"),
        Err(err) => {
            let encoded: String =
                url::form_urlencoded::byte_serialize(err.to_string().as_bytes()).collect();
            Redirect::to(&format!("/watchlists?error={encoded}"))
        }
    }
}

// --- htmx HTML partial templates & handlers ---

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
                tag: clean_opt_str(form.tag.as_deref()),
                q: clean_opt_str(form.q.as_deref()),
            },
        }
    }
}

#[derive(Debug, Deserialize)]
struct EditWatchlistForm {
    title: String,
    tag: Option<String>,
    poll_interval_secs: Option<String>,
    feed_url: Option<String>,
}

impl EditWatchlistForm {
    fn into_update_input(self) -> Result<UpdateWatchlistInput, String> {
        let title =
            clean_opt_str(Some(&self.title)).ok_or_else(|| "title cannot be empty".to_string())?;

        let poll_interval_secs = match clean_opt_str(self.poll_interval_secs.as_deref()) {
            Some(raw) => {
                let secs = raw
                    .parse::<i32>()
                    .map_err(|_| "invalid poll interval number".to_string())?;
                Some(Some(PollInterval::try_new(secs)?))
            }
            None => Some(None),
        };

        let feed_url = match clean_opt_str(self.feed_url.as_deref()) {
            Some(raw) => Some(SecretFeedUrl::parse(&raw)?),
            None => None,
        };

        Ok(UpdateWatchlistInput {
            title: Some(title),
            feed_url,
            site_url: None,
            tag: Some(clean_opt_str(self.tag.as_deref())),
            poll_interval_secs,
            enabled: None,
        })
    }
}

#[derive(Debug, Deserialize)]
struct PreviewFeedForm {
    feed_url: Option<String>,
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
    let Some(trimmed) = clean_opt_str(form.feed_url.as_deref()) else {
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

// --- Private HTML presentation helpers (scoped strictly to web templates) ---

fn open_label(kind: &PayloadKind) -> &'static str {
    match kind {
        PayloadKind::Magnet => "Magnet",
        PayloadKind::Nzb => "NZB",
        PayloadKind::Torrent => "Torrent",
        PayloadKind::Link => "Open",
    }
}

fn format_size(size_bytes: &Option<i64>) -> Option<String> {
    let bytes = (*size_bytes).filter(|&b| b > 0)?;
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let b = bytes as f64;
    Some(if b >= TIB {
        format!("{:.2} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    })
}

fn format_swarm(seeders: &Option<i32>, peers: &Option<i32>) -> Option<String> {
    match (*seeders, *peers) {
        (Some(s), Some(p)) => Some(format!("S:{s} / P:{p}")),
        (Some(s), None) => Some(format!("S:{s}")),
        (None, Some(p)) => Some(format!("P:{p}")),
        (None, None) => None,
    }
}

fn format_human_utc(ts: &DateTime<Utc>) -> String {
    ts.format("%b %-d, %Y, %H:%M UTC").to_string()
}

fn format_relative_time(ts: &DateTime<Utc>) -> String {
    let secs = Utc::now().signed_duration_since(*ts).num_seconds();
    if secs < 0 {
        "just now".to_string()
    } else if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

fn format_interval_secs(secs: i32) -> String {
    if secs % 3600 == 0 {
        format!("{}h", secs / 3600)
    } else if secs % 60 == 0 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

fn watchlist_interval_label(wl: &Watchlist) -> String {
    let base = format_interval_secs(wl.effective_poll_interval_secs.as_secs());
    if wl.poll_interval_secs.is_none() {
        format!("{base} (default)")
    } else {
        base
    }
}

fn watchlist_last_polled_label(wl: &Watchlist) -> String {
    wl.poll
        .last_polled_at
        .as_ref()
        .map(format_relative_time)
        .unwrap_or_else(|| "never".to_string())
}
