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

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::magnet(PayloadKind::Magnet, "magnet")]
    #[case::nzb(PayloadKind::Nzb, "nzb")]
    #[case::torrent(PayloadKind::Torrent, "torrent")]
    #[case::link(PayloadKind::Link, "link")]
    fn payload_kind_round_trips_strings_and_json(
        #[case] kind: PayloadKind,
        #[case] expected: &str,
    ) {
        assert_eq!(kind.as_str(), expected);
        assert_eq!(PayloadKind::from_db(expected), kind);
        let json = serde_json::to_string(&kind).unwrap();
        assert_eq!(json, format!("\"{expected}\""));
        let back: PayloadKind = serde_json::from_str(&json).unwrap();
        assert_eq!(back, kind);
    }

    #[rstest]
    #[case::unknown("unknown")]
    #[case::empty("")]
    fn payload_kind_from_db_defaults_to_link(#[case] raw: &str) {
        assert_eq!(PayloadKind::from_db(raw), PayloadKind::Link);
    }

    #[rstest]
    #[case::https("https://example.org/release/1", Some("https://example.org/release/1"))]
    #[case::http_query(
        "http://example.org/path?a=1&b=2",
        Some("http://example.org/path?a=1&b=2")
    )]
    #[case::trimmed("  https://example.org/trimmed  ", Some("https://example.org/trimmed"))]
    #[case::empty("", None)]
    #[case::whitespace("   ", None)]
    #[case::relative_root("/relative/path", None)]
    #[case::relative_file("relative/path.html", None)]
    #[case::magnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567", None)]
    #[case::javascript("javascript:alert(1)", None)]
    #[case::javascript_upper("JAVASCRIPT:alert(1)", None)]
    #[case::data("data:text/html,<script>alert(1)</script>", None)]
    #[case::file("file:///etc/passwd", None)]
    #[case::ftp("ftp://mirror.example.org/iso", None)]
    #[case::garbage("not a url", None)]
    fn http_url_validation(#[case] input: &str, #[case] expected: Option<&str>) {
        assert_eq!(HttpUrl::parse(input).as_deref(), expected);
    }

    #[rstest]
    #[case::https("https://example.org/file.torrent", true)]
    #[case::http("http://example.org/file.nzb", true)]
    #[case::magnet(
        "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Ubuntu",
        true
    )]
    #[case::magnet_trimmed(
        "  magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01  ",
        true
    )]
    #[case::empty("", false)]
    #[case::whitespace("   ", false)]
    #[case::relative("/dl/file.torrent", false)]
    #[case::javascript("javascript:alert(1)", false)]
    #[case::data("data:application/x-bittorrent;base64,AAAA", false)]
    #[case::file("file:///tmp/a.torrent", false)]
    #[case::ftp("ftp://example.org/file.torrent", false)]
    fn payload_url_validation(#[case] input: &str, #[case] expected_valid: bool) {
        assert_eq!(PayloadUrl::parse(input).is_some(), expected_valid);
    }

    #[test]
    fn entry_content_primary_action_url_prefers_download_over_entry() {
        let mut entry = EntryContent {
            guid: "g1".to_string(),
            title: "t1".to_string(),
            entry_url: HttpUrl::parse("https://example.org/details/1"),
            download_url: PayloadUrl::parse("https://example.org/dl/1.torrent"),
            payload_kind: PayloadKind::Torrent,
            size_bytes: None,
            seeders: None,
            peers: None,
            category: None,
            infohash: None,
            summary: None,
            published_at: None,
        };
        assert_eq!(
            entry.primary_action_url(),
            Some("https://example.org/dl/1.torrent")
        );

        entry.download_url = None;
        assert_eq!(
            entry.primary_action_url(),
            Some("https://example.org/details/1")
        );

        entry.entry_url = None;
        assert_eq!(entry.primary_action_url(), None);
    }

    #[test]
    fn summary_from_stored_from_raw_html_and_json_round_trip() {
        assert_eq!(Summary::from_raw_html(""), None);
        assert_eq!(Summary::from_stored(String::new(), Some("plaintext")), None);
        assert_eq!(
            Summary::from_stored("Line 1\nLine 2".to_string(), Some("plaintext")),
            Some(Summary::PlainText("Line 1\nLine 2".to_string()))
        );
        // Legacy NULL format falls back to sanitized HTML
        assert_eq!(
            Summary::from_stored("<p>ok</p>".to_string(), None),
            Summary::from_raw_html("<p>ok</p>")
        );

        let plain = Summary::PlainText("Plain\ntext".to_string());
        let json = serde_json::to_string(&plain).unwrap();
        assert_eq!(json, r#"{"plaintext":"Plain\ntext"}"#);
        assert_eq!(serde_json::from_str::<Summary>(&json).unwrap(), plain);

        let html = Summary::from_raw_html("<p>Hello</p>").unwrap();
        let json = serde_json::to_string(&html).unwrap();
        assert_eq!(json, r#"{"html":"<p>Hello</p>"}"#);
        assert_eq!(serde_json::from_str::<Summary>(&json).unwrap(), html);
    }
}
