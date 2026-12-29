use askama::Template;
use axum::Router;
use axum::extract::{Form, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::config::ReconcileMode;
use crate::dispatch::TargetSummary;
use crate::domain::{
    CreateWatchlistInput, Entry, EntryCounts, EntryFilter, EntrySortOrder, EntryStatusFilter,
    PayloadKind, Watchlist,
};
use crate::error::{AppError, AppResult};
use crate::service::AppService;

const APP_CSS: &str = include_str!("../../static/app.css");
const APP_JS: &str = include_str!("../../static/app.js");
const FAVICON_SVG: &str = include_str!("../../static/favicon.svg");

pub fn router() -> Router<AppService> {
    Router::new()
        .route("/", get(entries_page))
        .route("/entries/{id}", get(entry_detail_page))
        .route(
            "/watchlists",
            get(watchlists_page).post(create_watchlist_form),
        )
        .route("/favicon.svg", get(serve_favicon))
        .route("/static/app.css", get(serve_css))
        .route("/static/app.js", get(serve_js))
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

#[derive(Debug, Default, Deserialize)]
struct EntriesPageQuery {
    status: Option<String>,
    starred: Option<String>,
    watchlist_id: Option<String>,
    tag: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    limit: Option<String>,
    offset: Option<String>,
}

#[derive(Template)]
#[template(path = "entries.html")]
struct EntriesTemplate {
    page_title: String,
    active_nav: &'static str,
    counts: EntryCounts,
    status_param: &'static str,
    starred_only: bool,
    query_val: String,
    selected_watchlist_id: i64,
    selected_tag: String,
    selected_sort: &'static str,
    has_active_filters: bool,
    watchlists: Vec<Watchlist>,
    tags: Vec<String>,
    entries: Vec<Entry>,
    targets: Vec<TargetSummary>,
    max_visible_id: i64,
    has_unread_in_view: bool,
    total_matching: u64,
    has_prev: bool,
    has_next: bool,
    prev_url: String,
    next_url: String,
    unread_url: String,
    all_url: String,
}

impl EntriesTemplate {
    fn targets_for<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = &'a TargetSummary> {
        self.targets.iter().filter(move |t| t.matches_entry(entry))
    }
}

#[derive(Template)]
#[template(path = "entry.html")]
struct EntryDetailTemplate {
    page_title: String,
    active_nav: &'static str,
    counts: EntryCounts,
    entry: Entry,
    targets: Vec<TargetSummary>,
}

async fn entry_detail_page(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let entry = svc.get_entry(id).await?;
    let counts = svc.entry_counts().await?;
    let targets = svc.matching_targets_for_entry(&entry);
    let page_title = entry.title.clone();
    let active_nav = if entry.is_starred {
        "starred"
    } else if !entry.is_read {
        "unread"
    } else {
        "all"
    };

    Ok(HtmlTemplate(EntryDetailTemplate {
        page_title,
        active_nav,
        counts,
        entry,
        targets,
    }))
}

async fn entries_page(
    State(svc): State<AppService>,
    Query(q): Query<EntriesPageQuery>,
) -> AppResult<impl IntoResponse> {
    let starred_only = matches!(q.starred.as_deref(), Some("true" | "1"));
    let status = if starred_only && q.status.is_none() {
        EntryStatusFilter::All
    } else {
        EntryStatusFilter::from_param(q.status.as_deref())
    };
    let watchlist_id = q
        .watchlist_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok());
    let tag = q
        .tag
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let query = q.q.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let default_sort = svc.config().ui.default_sort;
    let sort = EntrySortOrder::from_param(q.sort.as_deref(), default_sort);
    let limit = q
        .limit
        .as_deref()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(100)
        .clamp(1, 500);
    let offset = q
        .offset
        .as_deref()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);

    let filter = EntryFilter {
        status,
        starred_only,
        watchlist_id,
        tag: tag.clone(),
        query: query.clone(),
        sort,
        limit,
        offset,
    };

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

    let max_visible_id = page.entries.iter().map(|e| e.id).max().unwrap_or(0);
    let has_unread_in_view = page.entries.iter().any(|e| !e.is_read);

    let active_nav = if starred_only {
        "starred"
    } else {
        match status {
            EntryStatusFilter::Unread => "unread",
            EntryStatusFilter::All | EntryStatusFilter::Read => "all",
        }
    };

    let page_title = match active_nav {
        "starred" => "Starred Releases".to_string(),
        "all" => "All Releases".to_string(),
        _ => format!("Unread ({})", page.counts.unread),
    };

    let has_prev = offset > 0;
    let has_next = offset.saturating_add(limit) < page.total_matching;
    let prev_offset = offset.saturating_sub(limit);
    let next_offset = offset.saturating_add(limit);

    let prev_url = build_entries_url(&filter, prev_offset);
    let next_url = build_entries_url(&filter, next_offset);
    let unread_url = build_status_toggle_url(&filter, EntryStatusFilter::Unread, default_sort);
    let all_url = build_status_toggle_url(&filter, EntryStatusFilter::All, default_sort);

    let has_active_filters = watchlist_id.is_some()
        || tag.is_some()
        || query.is_some()
        || starred_only
        || sort != default_sort;

    Ok(HtmlTemplate(EntriesTemplate {
        page_title,
        active_nav,
        counts: page.counts,
        status_param: status.as_str(),
        starred_only,
        query_val: query.unwrap_or_default(),
        selected_watchlist_id: watchlist_id.unwrap_or(0),
        selected_tag: tag.unwrap_or_default(),
        selected_sort: sort.as_str(),
        has_active_filters,
        watchlists,
        tags,
        entries: page.entries,
        targets,
        max_visible_id,
        has_unread_in_view,
        total_matching: page.total_matching,
        has_prev,
        has_next,
        prev_url,
        next_url,
        unread_url,
        all_url,
    }))
}

fn build_status_toggle_url(
    filter: &EntryFilter,
    target_status: EntryStatusFilter,
    default_sort: EntrySortOrder,
) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair("status", target_status.as_str());
    if filter.starred_only {
        ser.append_pair("starred", "true");
    }
    if let Some(wl_id) = filter.watchlist_id {
        ser.append_pair("watchlist_id", &wl_id.to_string());
    }
    if let Some(ref t) = filter.tag {
        ser.append_pair("tag", t);
    }
    if let Some(ref q) = filter.query {
        ser.append_pair("q", q);
    }
    if filter.sort != default_sort {
        ser.append_pair("sort", filter.sort.as_str());
    }
    format!("/?{}", ser.finish())
}

fn build_entries_url(filter: &EntryFilter, offset: u64) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair("status", filter.status.as_str());
    if filter.starred_only {
        ser.append_pair("starred", "true");
    }
    if let Some(wl_id) = filter.watchlist_id {
        ser.append_pair("watchlist_id", &wl_id.to_string());
    }
    if let Some(ref t) = filter.tag {
        ser.append_pair("tag", t);
    }
    if let Some(ref q) = filter.query {
        ser.append_pair("q", q);
    }
    ser.append_pair("sort", filter.sort.as_str());
    ser.append_pair("limit", &filter.limit.to_string());
    ser.append_pair("offset", &offset.to_string());
    format!("/?{}", ser.finish())
}

#[derive(Template)]
#[template(path = "watchlists.html")]
struct WatchlistsTemplate {
    page_title: String,
    active_nav: &'static str,
    counts: EntryCounts,
    watchlists: Vec<Watchlist>,
    reconcile_mode: &'static str,
    strict_mode: bool,
    default_poll_interval_secs: i32,
    default_interval_human: String,
    database_backend: &'static str,
    error_banner: String,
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
    let def_secs = cfg.polling.default_interval_secs;
    let short = format_interval_secs(def_secs);
    let default_interval_human = if def_secs % 60 == 0 {
        format!("{short} ({def_secs}s)")
    } else {
        short
    };

    Ok(HtmlTemplate(WatchlistsTemplate {
        page_title: "Watchlists".to_string(),
        active_nav: "watchlists",
        counts,
        watchlists,
        reconcile_mode: cfg.reconcile.mode.as_str(),
        strict_mode: cfg.reconcile.mode == ReconcileMode::Strict,
        default_poll_interval_secs: def_secs,
        default_interval_human,
        database_backend: svc.backend_name(),
        error_banner: q.error.unwrap_or_default(),
    }))
}

#[derive(Debug, Deserialize)]
struct AddWatchlistForm {
    feed_url: String,
    title: Option<String>,
    tag: Option<String>,
    poll_interval_secs: Option<String>,
}

async fn create_watchlist_form(
    State(svc): State<AppService>,
    Form(form): Form<AddWatchlistForm>,
) -> AppResult<Redirect> {
    let poll_interval_secs = match form
        .poll_interval_secs
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(
            raw.parse::<i32>()
                .map_err(|_| AppError::Validation("invalid poll interval number".to_string()))?,
        ),
        None => None,
    };

    let res = svc
        .create_watchlist(CreateWatchlistInput {
            feed_url: form.feed_url,
            title: form.title,
            site_url: None,
            tag: form.tag,
            poll_interval_secs,
            enabled: Some(true),
        })
        .await;

    match res {
        Ok(_) => Ok(Redirect::to("/watchlists")),
        Err(err) => {
            let encoded: String =
                url::form_urlencoded::byte_serialize(err.to_string().as_bytes()).collect();
            Ok(Redirect::to(&format!("/watchlists?error={encoded}")))
        }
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
    wl.last_polled_at
        .as_ref()
        .map(format_relative_time)
        .unwrap_or_else(|| "never".to_string())
}
