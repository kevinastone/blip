use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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

    pub fn badge_label(self) -> &'static str {
        match self {
            Self::Magnet => "MAGNET",
            Self::Nzb => "NZB",
            Self::Torrent => "TORRENT",
            Self::Link => "LINK",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watchlist {
    pub id: i64,
    pub title: String,
    #[serde(skip_serializing)]
    pub feed_url: String,
    pub site_url: Option<String>,
    pub tag: Option<String>,
    /// Explicit per-watchlist override; `None` means it inherits `polling.default_interval_secs` from config.
    pub poll_interval_secs: Option<i32>,
    /// Effective interval after resolving `poll_interval_secs.unwrap_or(default_interval_secs)`.
    pub effective_poll_interval_secs: i32,
    pub enabled: bool,
    pub managed_by_config: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_polled_at: Option<DateTime<Utc>>,
    pub next_poll_at: DateTime<Utc>,
    pub last_error: Option<String>,
    pub consecutive_failures: i32,
    pub created_at: DateTime<Utc>,
    pub unread_count: i64,
    pub total_count: i64,
}

impl Watchlist {
    /// Masks sensitive query parameters (e.g. apikey, passkey, token, r) for UI display.
    pub fn masked_feed_url(&self) -> String {
        mask_sensitive_url(&self.feed_url)
    }

    pub fn last_polled_relative(&self) -> String {
        match self.last_polled_at {
            Some(ts) => format_relative_time(ts),
            None => "never".to_string(),
        }
    }

    pub fn interval_human(&self) -> String {
        let secs = self.effective_poll_interval_secs;
        let suffix = if self.poll_interval_secs.is_none() {
            " (default)"
        } else {
            ""
        };
        if secs % 3600 == 0 {
            format!("{}h{suffix}", secs / 3600)
        } else if secs % 60 == 0 {
            format!("{}m{suffix}", secs / 60)
        } else {
            format!("{secs}s{suffix}")
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateWatchlistInput {
    pub feed_url: String,
    pub title: Option<String>,
    pub site_url: Option<String>,
    pub tag: Option<String>,
    /// `None` inherits global `polling.default_interval_secs`.
    pub poll_interval_secs: Option<i32>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateWatchlistInput {
    pub title: Option<String>,
    pub feed_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub site_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub tag: Option<Option<String>>,
    /// `Some(None)` clears custom override back to global default; `Some(Some(v))` sets override.
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub poll_interval_secs: Option<Option<i32>>,
    pub enabled: Option<bool>,
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub watchlist_id: i64,
    pub watchlist_title: String,
    pub watchlist_tag: Option<String>,
    pub guid: String,
    pub title: String,
    pub entry_url: Option<String>,
    pub download_url: Option<String>,
    pub payload_kind: PayloadKind,
    pub size_bytes: Option<i64>,
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
    pub category: Option<String>,
    pub infohash: Option<String>,
    pub summary: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    pub discovered_at: DateTime<Utc>,
    pub is_read: bool,
    pub is_starred: bool,
}

impl Entry {
    pub fn formatted_size(&self) -> Option<String> {
        self.size_bytes.filter(|&b| b > 0).map(format_bytes)
    }

    pub fn age_relative(&self) -> String {
        format_relative_time(self.published_at.unwrap_or(self.discovered_at))
    }

    pub fn primary_action_url(&self) -> Option<&str> {
        self.download_url.as_deref().or(self.entry_url.as_deref())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewEntry {
    pub guid: String,
    pub title: String,
    pub entry_url: Option<String>,
    pub download_url: Option<String>,
    pub payload_kind: PayloadKind,
    pub size_bytes: Option<i64>,
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
    pub category: Option<String>,
    pub infohash: Option<String>,
    pub summary: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
}

impl NewEntry {
    pub fn formatted_size(&self) -> Option<String> {
        self.size_bytes.filter(|&b| b > 0).map(format_bytes)
    }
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
        match s.map(|v| v.to_ascii_lowercase()).as_deref() {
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
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("newest" | "published_desc" | "desc") => Self::Newest,
            Some("oldest" | "published_asc" | "asc") => Self::Oldest,
            Some("discovered_newest" | "discovered_desc") => Self::DiscoveredNewest,
            Some("discovered_oldest" | "discovered_asc") => Self::DiscoveredOldest,
            _ => default,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EntryFilter {
    pub status: EntryStatusFilter,
    pub starred_only: bool,
    pub watchlist_id: Option<i64>,
    pub tag: Option<String>,
    pub query: Option<String>,
    pub sort: EntrySortOrder,
    pub limit: u64,
    pub offset: u64,
}

impl Default for EntryFilter {
    fn default() -> Self {
        Self {
            status: EntryStatusFilter::Unread,
            starred_only: false,
            watchlist_id: None,
            tag: None,
            query: None,
            sort: EntrySortOrder::Newest,
            limit: 100,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct EntryCounts {
    pub unread: u64,
    pub starred: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntryListPage {
    pub entries: Vec<Entry>,
    pub total_matching: u64,
    pub counts: EntryCounts,
    pub limit: u64,
    pub offset: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateEntryInput {
    pub is_read: Option<bool>,
    pub is_starred: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BulkMarkReadInput {
    pub entry_ids: Option<Vec<i64>>,
    pub watchlist_id: Option<i64>,
    pub tag: Option<String>,
    pub query: Option<String>,
    pub before_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub enum PollOutcome {
    NotModified {
        polled_at: DateTime<Utc>,
        next_poll_at: DateTime<Utc>,
    },
    Success {
        discovered_title: Option<String>,
        site_url: Option<String>,
        etag: Option<String>,
        last_modified: Option<String>,
        entries: Vec<NewEntry>,
        polled_at: DateTime<Utc>,
        next_poll_at: DateTime<Utc>,
    },
    Failure {
        error: String,
        polled_at: DateTime<Utc>,
        next_poll_at: DateTime<Utc>,
    },
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReconcileReport {
    pub created: usize,
    pub updated: usize,
    pub pruned: usize,
}

pub fn format_bytes(bytes: i64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let b = bytes as f64;
    if b >= TIB {
        format!("{:.2} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_relative_time(ts: DateTime<Utc>) -> String {
    let now = Utc::now();
    let delta = now.signed_duration_since(ts);
    let secs = delta.num_seconds();
    if secs < 0 {
        return "just now".to_string();
    }
    if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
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

/// Allows only `http://` and `https://` URLs (blocks `javascript:`, `data:`, `file:`, etc.).
pub fn sanitize_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| trimmed.to_string())
}

/// Allows `http://`, `https://`, and `magnet:` URLs for download/enclosure links.
pub fn sanitize_download_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    matches!(parsed.scheme(), "http" | "https" | "magnet").then(|| trimmed.to_string())
}
