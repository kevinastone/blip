use askama::Template;
use axum::Router;
use axum::extract::{Form, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use serde::Deserialize;

use crate::config::ReconcileMode;
use crate::domain::{
    CreateWatchlistInput, Entry, EntryCounts, EntryFilter, EntrySortOrder, EntryStatusFilter,
    PayloadKind, Watchlist,
};
use crate::error::{AppError, AppResult};
use crate::service::AppService;

const APP_CSS: &str = include_str!("../static/app.css");
const APP_JS: &str = include_str!("../static/app.js");
const FAVICON_SVG: &str = include_str!("../static/favicon.svg");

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
    watchlists: Vec<WatchlistView>,
    tags: Vec<String>,
    entries: Vec<EntryView>,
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

#[derive(Template)]
#[template(path = "entry.html")]
struct EntryDetailTemplate {
    page_title: String,
    active_nav: &'static str,
    counts: EntryCounts,
    entry: EntryView,
}

struct TargetActionView {
    id: String,
    name: String,
}

struct EntryView {
    id: i64,
    watchlist_id: i64,
    watchlist_title: String,
    watchlist_tag: String,
    title: String,
    has_details_url: bool,
    details_url: String,
    has_download_url: bool,
    download_url: String,
    open_label: &'static str,
    payload_badge: &'static str,
    payload_badge_class: &'static str,
    size_label: String,
    swarm_label: String,
    category: String,
    infohash: String,
    summary: String,
    published_rfc3339: String,
    published_human_utc: String,
    discovered_rfc3339: String,
    discovered_human_utc: String,
    age_rfc3339: String,
    age_label: String,
    is_read: bool,
    is_starred: bool,
    targets: Vec<TargetActionView>,
}

impl EntryView {
    fn from_entry(e: Entry, svc: &AppService) -> Self {
        let targets = svc
            .matching_targets_for_entry(&e)
            .into_iter()
            .map(|t| TargetActionView {
                id: t.id,
                name: t.name,
            })
            .collect();
        let size_label = e.formatted_size().unwrap_or_default();
        let age_label = e.age_relative();
        let swarm_label = match (e.seeders, e.peers) {
            (Some(s), Some(p)) => format!("S:{s} / P:{p}"),
            (Some(s), None) => format!("S:{s}"),
            (None, Some(p)) => format!("P:{p}"),
            (None, None) => String::new(),
        };
        let (payload_badge, payload_badge_class, open_label) = match e.payload_kind {
            PayloadKind::Magnet => ("MAGNET", "badge-magnet", "Magnet"),
            PayloadKind::Nzb => ("NZB", "badge-nzb", "NZB"),
            PayloadKind::Torrent => ("TORRENT", "badge-torrent", "Torrent"),
            PayloadKind::Link => ("LINK", "badge-link", "Open"),
        };

        let download_url = e
            .download_url
            .as_deref()
            .and_then(crate::domain::sanitize_download_url)
            .unwrap_or_default();
        let details_url = e
            .entry_url
            .as_deref()
            .and_then(crate::domain::sanitize_http_url)
            .or_else(|| {
                e.summary
                    .as_deref()
                    .and_then(|s| {
                        let dl = (!download_url.is_empty()).then_some(download_url.as_str());
                        crate::feeds::extract_first_web_url(s, dl)
                    })
                    .as_deref()
                    .and_then(crate::domain::sanitize_http_url)
            })
            .unwrap_or_default();
        let published_rfc3339 = e.published_at.map(|dt| dt.to_rfc3339()).unwrap_or_default();
        let published_human_utc = e
            .published_at
            .map(|dt| dt.format("%b %-d, %Y, %H:%M UTC").to_string())
            .unwrap_or_default();
        let discovered_rfc3339 = e.discovered_at.to_rfc3339();
        let discovered_human_utc = e.discovered_at.format("%b %-d, %Y, %H:%M UTC").to_string();
        let age_rfc3339 = e.published_at.unwrap_or(e.discovered_at).to_rfc3339();

        Self {
            id: e.id,
            watchlist_id: e.watchlist_id,
            watchlist_title: e.watchlist_title,
            watchlist_tag: e.watchlist_tag.unwrap_or_default(),
            title: e.title,
            has_details_url: !details_url.is_empty(),
            details_url,
            has_download_url: !download_url.is_empty(),
            download_url,
            open_label,
            payload_badge,
            payload_badge_class,
            size_label,
            swarm_label,
            category: e.category.unwrap_or_default(),
            infohash: e.infohash.unwrap_or_default(),
            summary: e.summary.unwrap_or_default(),
            published_rfc3339,
            published_human_utc,
            discovered_rfc3339,
            discovered_human_utc,
            age_rfc3339,
            age_label,
            is_read: e.is_read,
            is_starred: e.is_starred,
            targets,
        }
    }
}

async fn entry_detail_page(
    State(svc): State<AppService>,
    Path(id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let entry = svc.get_entry(id).await?;
    let counts = svc.entry_counts().await?;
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
        entry: EntryView::from_entry(entry, &svc),
    }))
}

struct WatchlistView {
    id: i64,
    title: String,
    masked_url: String,
    tag: String,
    interval_label: String,
    poll_interval_value: String,
    enabled: bool,
    managed_by_config: bool,
    has_polled: bool,
    last_polled_label: String,
    last_error: String,
    unread_count: i64,
    total_count: i64,
}

impl From<Watchlist> for WatchlistView {
    fn from(w: Watchlist) -> Self {
        let masked_url = w.masked_feed_url();
        let interval_label = w.interval_human();
        let poll_interval_value = w
            .poll_interval_secs
            .map(|s| s.to_string())
            .unwrap_or_default();
        let last_polled_label = w.last_polled_relative();
        let has_polled = w.last_polled_at.is_some();

        Self {
            id: w.id,
            title: w.title,
            masked_url,
            tag: w.tag.unwrap_or_default(),
            interval_label,
            poll_interval_value,
            enabled: w.enabled,
            managed_by_config: w.managed_by_config,
            has_polled,
            last_polled_label,
            last_error: w.last_error.unwrap_or_default(),
            unread_count: w.unread_count,
            total_count: w.total_count,
        }
    }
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
    let watchlists: Vec<WatchlistView> = svc
        .list_watchlists()
        .await?
        .into_iter()
        .map(WatchlistView::from)
        .collect();
    let tags = svc.list_tags().await?;

    let max_visible_id = page.entries.iter().map(|e| e.id).max().unwrap_or(0);
    let has_unread_in_view = page.entries.iter().any(|e| !e.is_read);
    let entries: Vec<EntryView> = page
        .entries
        .into_iter()
        .map(|e| EntryView::from_entry(e, &svc))
        .collect();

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
        entries,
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
    watchlists: Vec<WatchlistView>,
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
    let watchlists: Vec<WatchlistView> = svc
        .list_watchlists()
        .await?
        .into_iter()
        .map(WatchlistView::from)
        .collect();

    let cfg = svc.config();
    let def_secs = cfg.polling.default_interval_secs;
    let default_interval_human = if def_secs % 3600 == 0 {
        format!("{}h ({def_secs}s)", def_secs / 3600)
    } else if def_secs % 60 == 0 {
        format!("{}m ({def_secs}s)", def_secs / 60)
    } else {
        format!("{def_secs}s")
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
