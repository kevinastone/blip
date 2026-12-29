use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use nutype::nutype;
use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::mask_sensitive_url;

const MAX_RAW_SUMMARY_BYTES: usize = 64 * 1024;

/// Trims an optional string and maps empty/whitespace-only values to `None`.
pub fn clean_opt_str(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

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
            return Err("url cannot be empty".to_string());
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
        Self::parse(&raw).map_err(de::Error::custom)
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

/// A validated polling interval guaranteed to be at least [`PollInterval::MIN_SECS`] seconds.
#[nutype(
    validate(greater_or_equal = 30),
    default = 1800,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        Default,
        Display,
        FromStr,
        Into,
        Serialize,
        Deserialize,
    )
)]
pub struct PollInterval(i32);

impl PollInterval {
    pub const MIN_SECS: i32 = 30;

    pub fn from_secs_clamped(secs: i32) -> Self {
        Self::try_new(secs.max(Self::MIN_SECS)).expect("clamped above MIN_SECS")
    }

    pub fn as_secs(self) -> i32 {
        self.into_inner()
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

// --- Shared Serde boundary helpers (handles JSON, YAML, TOML, and HTML query/form strings) ---

pub(crate) fn deserialize_opt_trimmed<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    Ok(clean_opt_str(opt.as_deref()))
}

pub(crate) fn deserialize_opt_non_empty_title<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    match opt {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Err(de::Error::custom("title cannot be empty"))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        None => Ok(None),
    }
}

pub(crate) fn deserialize_double_opt_trimmed<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    let inner = Option::<String>::deserialize(deserializer)?;
    Ok(Some(clean_opt_str(inner.as_deref())))
}
