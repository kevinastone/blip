use chrono::{DateTime, Utc};
use nutype::nutype;
use serde::{Deserialize, Serialize};

use crate::sanitize::SanitizedHtml;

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

fn is_valid_url_scheme(raw: &str, allowed: &[&str]) -> bool {
    !raw.is_empty()
        && url::Url::parse(raw)
            .map(|u| allowed.contains(&u.scheme()))
            .unwrap_or(false)
}

/// A validated `http://` or `https://` URL (rejects `javascript:`, `data:`, `file:`, etc.).
#[nutype(
    sanitize(trim),
    validate(predicate = |s| is_valid_url_scheme(s, &["http", "https"])),
    derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        Hash,
        Display,
        AsRef,
        Into,
        Serialize,
        Deserialize,
    )
)]
pub struct HttpUrl(String);

impl HttpUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        Self::try_new(raw).ok()
    }

    pub fn as_str(&self) -> &str {
        self.as_ref()
    }
}

impl std::ops::Deref for HttpUrl {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

/// A validated `http://`, `https://`, or `magnet:` download/enclosure URL.
#[nutype(
    sanitize(trim),
    validate(predicate = |s| is_valid_url_scheme(s, &["http", "https", "magnet"])),
    derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        Hash,
        Display,
        AsRef,
        Into,
        Serialize,
        Deserialize,
    )
)]
pub struct PayloadUrl(String);

impl PayloadUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        Self::try_new(raw).ok()
    }

    pub fn as_str(&self) -> &str {
        self.as_ref()
    }
}

impl std::ops::Deref for PayloadUrl {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

/// Entry summary/description content, distinguishing plain text from sanitized HTML so views
/// decide how to render each format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Summary {
    PlainText(String),
    Html(SanitizedHtml),
}

impl Summary {
    /// Wraps pre-sanitized or trusted HTML directly without running `ammonia` (returns `None`
    /// if empty). Intended for tests and trusted callers.
    pub fn from_raw_html(raw: impl Into<String>) -> Option<Self> {
        SanitizedHtml::from_stored(raw.into()).map(Self::Html)
    }

    /// Reconstructs a [`Summary`] from persisted storage. When `format` is `"plaintext"`,
    /// returns [`Summary::PlainText`]; otherwise treats stored content as already-sanitized HTML
    /// (preserving compatibility with rows persisted prior to format tracking).
    pub fn from_stored(content: String, format: Option<&str>) -> Option<Self> {
        if content.is_empty() {
            return None;
        }
        match format {
            Some("plaintext") => Some(Self::PlainText(content)),
            _ => SanitizedHtml::from_stored(content).map(Self::Html),
        }
    }

    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::PlainText(_) => "plaintext",
            Self::Html(_) => "html",
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::PlainText(text) => text.as_str(),
            Self::Html(html) => html.as_str(),
        }
    }
}

/// Release/article content parsed from a feed item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub summary: Option<Summary>,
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

/// Parsed feed header and normalized entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub entries: Vec<EntryContent>,
}
