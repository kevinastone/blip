use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::mask_sensitive_url;

const MAX_RAW_SUMMARY_BYTES: usize = 64 * 1024;

/// A validated, normalized `http://` or `https://` feed URL that may embed credentials
/// (such as API keys or passkeys).
///
/// `Display`, `Debug`, and `Serialize` always emit the masked representation so secrets
/// cannot accidentally leak into JSON API responses, HTML templates, or logs.
/// Call [`SecretFeedUrl::expose_secret`] explicitly when issuing outbound HTTP requests
/// or persisting to the database.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SecretFeedUrl(String);

impl SecretFeedUrl {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("feed_url cannot be empty".to_string());
        }
        let parsed = url::Url::parse(trimmed).map_err(|e| format!("invalid URL: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("URL must start with http:// or https://".to_string());
        }
        Ok(Self(parsed.into()))
    }

    pub(crate) fn from_stored(raw: String) -> Self {
        Self(raw)
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    pub fn masked(&self) -> String {
        mask_sensitive_url(&self.0)
    }

    pub fn fallback_title(&self) -> String {
        if let Ok(parsed) = url::Url::parse(&self.0)
            && let Some(host) = parsed.host_str()
        {
            return host.to_string();
        }
        self.masked()
    }
}

impl fmt::Display for SecretFeedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked())
    }
}

impl fmt::Debug for SecretFeedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SecretFeedUrl")
            .field(&self.masked())
            .finish()
    }
}

impl Serialize for SecretFeedUrl {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.masked())
    }
}

impl<'de> Deserialize<'de> for SecretFeedUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// A validated `http://` or `https://` URL (rejects `javascript:`, `data:`, `file:`, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct HttpUrl(String);

impl HttpUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let parsed = url::Url::parse(trimmed).ok()?;
        matches!(parsed.scheme(), "http" | "https").then(|| Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for HttpUrl {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for HttpUrl {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Display for HttpUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for HttpUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw)
            .ok_or_else(|| serde::de::Error::custom("URL must use http:// or https:// scheme"))
    }
}

/// A validated `http://`, `https://`, or `magnet:` download/enclosure URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct PayloadUrl(String);

impl PayloadUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let parsed = url::Url::parse(trimmed).ok()?;
        matches!(parsed.scheme(), "http" | "https" | "magnet").then(|| Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for PayloadUrl {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for PayloadUrl {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Display for PayloadUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PayloadUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| {
            serde::de::Error::custom("download URL must use http://, https://, or magnet: scheme")
        })
    }
}

/// A validated polling interval guaranteed to be at least [`PollInterval::MIN_SECS`] seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct PollInterval(i32);

impl PollInterval {
    pub const MIN_SECS: i32 = 30;

    pub fn try_new(secs: i32) -> Result<Self, String> {
        if secs < Self::MIN_SECS {
            Err(format!("poll_interval_secs must be >= {}", Self::MIN_SECS))
        } else {
            Ok(Self(secs))
        }
    }

    pub fn from_secs_clamped(secs: i32) -> Self {
        Self(secs.max(Self::MIN_SECS))
    }

    pub fn as_secs(self) -> i32 {
        self.0
    }
}

impl<'de> Deserialize<'de> for PollInterval {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let secs = i32::deserialize(deserializer)?;
        Self::try_new(secs).map_err(serde::de::Error::custom)
    }
}

/// HTML fragment sanitized through `ammonia` with an explicit tag & URL-scheme allowlist.
/// Safe to render with Askama's `|safe` filter without re-escaping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SanitizedHtml(String);

impl SanitizedHtml {
    /// Sanitizes untrusted feed description/content HTML with an explicit tag & URL-scheme
    /// allowlist. Strips scripts, event handlers, iframes, styles, and remote images (preventing
    /// tracker pixels), while preserving safe formatting tags and hardening links with
    /// `rel="noopener noreferrer"` and `target="_blank"`.
    pub fn from_raw(raw: &str) -> Option<Self> {
        static SANITIZER: OnceLock<ammonia::Builder<'static>> = OnceLock::new();

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        let bounded = truncate_utf8(trimmed, MAX_RAW_SUMMARY_BYTES);
        let builder = SANITIZER.get_or_init(|| {
            let mut b = ammonia::Builder::new();
            b.tags(HashSet::from([
                "a",
                "b",
                "blockquote",
                "br",
                "code",
                "dd",
                "div",
                "dl",
                "dt",
                "em",
                "h1",
                "h2",
                "h3",
                "h4",
                "h5",
                "h6",
                "hr",
                "i",
                "li",
                "ol",
                "p",
                "pre",
                "s",
                "small",
                "span",
                "strong",
                "sub",
                "sup",
                "table",
                "tbody",
                "td",
                "tfoot",
                "th",
                "thead",
                "tr",
                "u",
                "ul",
            ]))
            .url_schemes(HashSet::from(["http", "https", "magnet"]))
            .link_rel(Some("noopener noreferrer"))
            .set_tag_attribute_value("a", "target", "_blank");
            b
        });

        let cleaned = builder.clean(bounded).to_string();
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            return None;
        }

        // Preserve line breaks for plain-text descriptions that contain no HTML tags
        let normalized = if !cleaned.contains('<') && cleaned.contains('\n') {
            cleaned.replace("\r\n", "\n").replace('\n', "<br>")
        } else {
            cleaned.to_string()
        };

        Some(Self(normalized))
    }

    pub(crate) fn from_stored(sanitized: String) -> Option<Self> {
        (!sanitized.is_empty()).then_some(Self(sanitized))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for SanitizedHtml {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SanitizedHtml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SanitizedHtml {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_raw(&raw).unwrap_or_else(|| Self(String::new())))
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
