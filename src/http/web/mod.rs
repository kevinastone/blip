mod partials;

use askama::Template;
use axum::Router;
use axum::extract::rejection::FormRejection;
use axum::extract::{Form, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::config::ReconcileMode;
use crate::dispatch::TargetSummary;
use crate::domain::{
    EntriesQuery, Entry, EntryCounts, EntryFilter, EntryListPage, EntrySortOrder,
    EntryStatusFilter, PayloadKind, PollInterval, Watchlist, WatchlistSpec,
};
use crate::error::{AppError, AppResult};
use crate::service::AppService;

pub fn router() -> Router<AppService> {
    Router::new()
        .route("/", get(entries_page))
        .route("/entries/{id}", get(entry_detail_page))
        .route(
            "/watchlists",
            get(watchlists_page).post(create_watchlist_form),
        )
        .nest("/partials", partials::router())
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
