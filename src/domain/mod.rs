mod types;

pub use types::{HttpUrl, PayloadUrl, PollInterval, SanitizedHtml, SecretFeedUrl, clean_opt_str};

use std::ops::Deref;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use types::{
    deserialize_double_opt_http_url, deserialize_double_opt_trimmed, deserialize_double_option,
    deserialize_opt_bool_lenient, deserialize_opt_http_url, deserialize_opt_i64_lenient,
    deserialize_opt_non_empty_title, deserialize_opt_poll_interval, deserialize_opt_trimmed,
    deserialize_opt_u64_lenient,
};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PayloadKind {
    Magnet,
    Nzb,
    Torrent,
    Link,
}

impl PayloadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Magnet => "magnet",
            Self::Nzb => "nzb",
            Self::Torrent => "torrent",
            Self::Link => "link",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "magnet" => Self::Magnet,
            "nzb" => Self::Nzb,
            "torrent" => Self::Torrent,
            _ => Self::Link,
        }
    }
}

/// Conditional HTTP caching headers (`ETag` / `Last-Modified`) tracked internally per watchlist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheValidators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// Unified declarative & imperative specification for creating or reconciling a watchlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchlistSpec {
    #[serde(alias = "url")]
    pub feed_url: SecretFeedUrl,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_http_url")]
    pub site_url: Option<HttpUrl>,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub tag: Option<String>,
    /// Optional per-watchlist override; when `None`, dynamically inherits `polling.default_interval_secs`.
    #[serde(default, deserialize_with = "deserialize_opt_poll_interval")]
    pub poll_interval_secs: Option<PollInterval>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl WatchlistSpec {
    pub fn resolved_title(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| self.feed_url.fallback_title())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchlistPollState {
    pub last_polled_at: Option<DateTime<Utc>>,
    pub next_poll_at: DateTime<Utc>,
    pub last_error: Option<String>,
    pub consecutive_failures: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchlistCounts {
    pub unread: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watchlist {
    pub id: i64,
    pub title: String,
    /// Masked automatically on JSON serialization and display.
    pub feed_url: SecretFeedUrl,
    pub site_url: Option<HttpUrl>,
    pub tag: Option<String>,
    /// Explicit per-watchlist override; `None` means it inherits `polling.default_interval_secs` from config.
    pub poll_interval_secs: Option<PollInterval>,
    /// Effective interval after resolving `poll_interval_secs.unwrap_or(default_interval_secs)`.
    pub effective_poll_interval_secs: PollInterval,
    pub enabled: bool,
    pub managed_by_config: bool,
    pub created_at: DateTime<Utc>,
    pub poll: WatchlistPollState,
    pub counts: WatchlistCounts,
}

/// Lightweight projection of an enabled watchlist due for polling, carrying HTTP cache validators
/// without fabricating dummy entry counts.
#[derive(Debug, Clone)]
pub struct DueWatchlist {
    pub id: i64,
    pub title: String,
    pub feed_url: SecretFeedUrl,
    pub effective_poll_interval: PollInterval,
    pub cache: CacheValidators,
    pub consecutive_failures: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateWatchlistInput {
    #[serde(default, deserialize_with = "deserialize_opt_non_empty_title")]
    pub title: Option<String>,
    pub feed_url: Option<SecretFeedUrl>,
    #[serde(default, deserialize_with = "deserialize_double_opt_http_url")]
    pub site_url: Option<Option<HttpUrl>>,
    #[serde(default, deserialize_with = "deserialize_double_opt_trimmed")]
    pub tag: Option<Option<String>>,
    /// `Some(None)` clears custom override back to global default; `Some(Some(v))` sets override.
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub poll_interval_secs: Option<Option<PollInterval>>,
    pub enabled: Option<bool>,
}

impl UpdateWatchlistInput {
    /// Returns `true` when any declarative configuration field (rather than runtime `enabled`) is set.
    pub fn modifies_config_fields(&self) -> bool {
        self.title.is_some()
            || self.feed_url.is_some()
            || self.site_url.is_some()
            || self.tag.is_some()
            || self.poll_interval_secs.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchlistRef {
    pub id: i64,
    pub title: String,
    pub tag: Option<String>,
}

/// Release/article content parsed from a feed item and stored on an [`Entry`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryContent {
    pub guid: String,
    pub title: String,
    pub entry_url: Option<HttpUrl>,
    pub download_url: Option<PayloadUrl>,
    pub payload_kind: PayloadKind,
    pub size_bytes: Option<i64>,
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
    pub category: Option<String>,
    pub infohash: Option<String>,
    pub summary: Option<SanitizedHtml>,
    pub published_at: Option<DateTime<Utc>>,
}

impl EntryContent {
    pub fn primary_action_url(&self) -> Option<&str> {
        self.download_url
            .as_ref()
            .map(PayloadUrl::as_str)
            .or_else(|| self.entry_url.as_ref().map(HttpUrl::as_str))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub watchlist: WatchlistRef,
    #[serde(flatten)]
    pub content: EntryContent,
    pub discovered_at: DateTime<Utc>,
    pub is_read: bool,
    pub is_starred: bool,
}

impl Deref for Entry {
    type Target = EntryContent;

    fn deref(&self) -> &Self::Target {
        &self.content
    }
}

impl Entry {
    pub fn effective_time(&self) -> DateTime<Utc> {
        self.content.published_at.unwrap_or(self.discovered_at)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<HttpUrl>,
    pub entries: Vec<EntryContent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryStatusFilter {
    #[default]
    Unread,
    Read,
    All,
}

impl EntryStatusFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unread => "unread",
            Self::Read => "read",
            Self::All => "all",
        }
    }

    pub fn from_param(s: Option<&str>) -> Self {
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("read") => Self::Read,
            Some("all") => Self::All,
            _ => Self::Unread,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrySortOrder {
    /// Newest published (falling back to discovered_at) first.
    #[default]
    Newest,
    /// Oldest published (falling back to discovered_at) first.
    Oldest,
    /// Most recently discovered by poller first.
    DiscoveredNewest,
    /// Earliest discovered by poller first.
    DiscoveredOldest,
}

impl EntrySortOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::Oldest => "oldest",
            Self::DiscoveredNewest => "discovered_newest",
            Self::DiscoveredOldest => "discovered_oldest",
        }
    }

    pub fn from_param(s: Option<&str>, default: Self) -> Self {
        s.and_then(|raw| raw.parse().ok()).unwrap_or(default)
    }
}

impl FromStr for EntrySortOrder {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "newest" | "published_desc" | "desc" => Ok(Self::Newest),
            "oldest" | "published_asc" | "asc" => Ok(Self::Oldest),
            "discovered_newest" | "discovered_desc" => Ok(Self::DiscoveredNewest),
            "discovered_oldest" | "discovered_asc" => Ok(Self::DiscoveredOldest),
            other => Err(format!(
                "invalid sort order '{other}' (expected 'newest', 'oldest', 'discovered_newest', or 'discovered_oldest')"
            )),
        }
    }
}

/// Shared predicate scope for filtering or bulk-mutating entries by watchlist, tag, and search query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryScope {
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub watchlist_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub tag: Option<String>,
    #[serde(default, alias = "query", deserialize_with = "deserialize_opt_trimmed")]
    pub q: Option<String>,
}

impl EntryScope {
    pub fn is_filtered(&self) -> bool {
        self.watchlist_id.is_some() || self.tag.is_some() || self.q.is_some()
    }

    pub fn append_query_pairs(&self, ser: &mut url::form_urlencoded::Serializer<'_, String>) {
        if let Some(wl_id) = self.watchlist_id {
            ser.append_pair("watchlist_id", &wl_id.to_string());
        }
        if let Some(ref tag) = self.tag {
            ser.append_pair("tag", tag);
        }
        if let Some(ref q) = self.q {
            ser.append_pair("q", q);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pagination {
    pub limit: u64,
    pub offset: u64,
}

impl Pagination {
    pub const DEFAULT_LIMIT: u64 = 100;
    pub const MAX_LIMIT: u64 = 500;

    pub fn new(limit: Option<u64>, offset: Option<u64>) -> Self {
        Self {
            limit: limit
                .unwrap_or(Self::DEFAULT_LIMIT)
                .clamp(1, Self::MAX_LIMIT),
            offset: offset.unwrap_or(0),
        }
    }
}

impl Default for Pagination {
    fn default() -> Self {
        Self {
            limit: Self::DEFAULT_LIMIT,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInfo {
    pub limit: u64,
    pub offset: u64,
    pub total_matching: u64,
}

impl PageInfo {
    pub fn from_pagination(page: Pagination, total_matching: u64) -> Self {
        Self {
            limit: page.limit,
            offset: page.offset,
            total_matching,
        }
    }

    pub fn has_prev(&self) -> bool {
        self.offset > 0
    }

    pub fn has_next(&self) -> bool {
        self.offset.saturating_add(self.limit) < self.total_matching
    }

    pub fn prev_offset(&self) -> u64 {
        self.offset.saturating_sub(self.limit)
    }

    pub fn next_offset(&self) -> u64 {
        self.offset.saturating_add(self.limit)
    }
}

#[derive(Debug, Clone, Default)]
pub struct EntryFilter {
    pub status: EntryStatusFilter,
    pub starred_only: bool,
    pub scope: EntryScope,
    pub sort: EntrySortOrder,
    pub page: Pagination,
}

impl EntryFilter {
    pub fn has_active_filters(&self, default_sort: EntrySortOrder) -> bool {
        self.scope.is_filtered() || self.starred_only || self.sort != default_sort
    }

    pub fn to_status_url(
        &self,
        target_status: EntryStatusFilter,
        default_sort: EntrySortOrder,
    ) -> String {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        ser.append_pair("status", target_status.as_str());
        if self.starred_only {
            ser.append_pair("starred", "true");
        }
        self.scope.append_query_pairs(&mut ser);
        if self.sort != default_sort {
            ser.append_pair("sort", self.sort.as_str());
        }
        format!("/?{}", ser.finish())
    }

    pub fn to_page_url(&self, offset: u64) -> String {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        ser.append_pair("status", self.status.as_str());
        if self.starred_only {
            ser.append_pair("starred", "true");
        }
        self.scope.append_query_pairs(&mut ser);
        ser.append_pair("sort", self.sort.as_str());
        ser.append_pair("limit", &self.page.limit.to_string());
        ser.append_pair("offset", &offset.to_string());
        format!("/?{}", ser.finish())
    }
}

/// Shared lenient URL query-parameter parser for both `GET /api/v1/entries` and `GET /`.
#[derive(Debug, Default, Deserialize)]
pub struct EntriesQuery {
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub starred: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub watchlist_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub tag: Option<String>,
    #[serde(default, alias = "query", deserialize_with = "deserialize_opt_trimmed")]
    pub q: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub sort: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u64_lenient")]
    pub limit: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_u64_lenient")]
    pub offset: Option<u64>,
}

impl EntriesQuery {
    pub fn into_filter(self, default_sort: EntrySortOrder) -> EntryFilter {
        let starred_only = self.starred.unwrap_or(false);
        let status = if starred_only && self.status.is_none() {
            EntryStatusFilter::All
        } else {
            EntryStatusFilter::from_param(self.status.as_deref())
        };
        EntryFilter {
            status,
            starred_only,
            scope: EntryScope {
                watchlist_id: self.watchlist_id,
                tag: self.tag,
                q: self.q,
            },
            sort: EntrySortOrder::from_param(self.sort.as_deref(), default_sort),
            page: Pagination::new(self.limit, self.offset),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryCounts {
    pub unread: u64,
    pub starred: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntryListPage {
    pub entries: Vec<Entry>,
    pub pagination: PageInfo,
    pub counts: EntryCounts,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateEntryInput {
    pub is_read: Option<bool>,
    pub is_starred: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BulkMarkReadInput {
    pub entry_ids: Option<Vec<i64>>,
    #[serde(flatten)]
    pub scope: EntryScope,
    pub before_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollOutcomeKind {
    Fetched,
    NotModified,
    Error,
}

impl PollOutcomeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fetched => "fetched",
            Self::NotModified => "not_modified",
            Self::Error => "error",
        }
    }
}

/// Completed poll attempt combining shared scheduling timestamps with the variant-specific result.
#[derive(Debug, Clone)]
pub struct PollRecord {
    pub polled_at: DateTime<Utc>,
    pub next_poll_at: DateTime<Utc>,
    pub outcome: PollOutcome,
}

#[derive(Debug, Clone)]
pub enum PollOutcome {
    NotModified,
    Fetched {
        feed: ParsedFeed,
        cache: CacheValidators,
    },
    Failed {
        error: String,
    },
}

impl PollOutcome {
    pub fn kind(&self) -> PollOutcomeKind {
        match self {
            Self::Fetched { .. } => PollOutcomeKind::Fetched,
            Self::NotModified => PollOutcomeKind::NotModified,
            Self::Failed { .. } => PollOutcomeKind::Error,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReconcileReport {
    pub created: usize,
    pub updated: usize,
    pub pruned: usize,
}

pub fn mask_sensitive_url(raw: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(raw) else {
        return raw.to_string();
    };
    if parsed.password().is_some() {
        let _ = parsed.set_password(Some("***"));
    }
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            let is_secret = matches!(
                lower.as_str(),
                "apikey" | "api_key" | "passkey" | "token" | "key" | "rsskey" | "authkey" | "r"
            );
            if is_secret && !v.is_empty() {
                (k.into_owned(), "***".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    if !pairs.is_empty() {
        let mut qp = parsed.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
    parsed.into()
}
