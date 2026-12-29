use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use serde::de::{self, Visitor};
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
        Self::parse(&raw).map_err(de::Error::custom)
    }
}

macro_rules! define_validated_url {
    ($(#[$meta:meta])* $name:ident, [$($scheme:literal),+], $err_msg:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn parse(raw: &str) -> Option<Self> {
                Self::try_parse(raw).ok()
            }

            pub fn try_parse(raw: &str) -> Result<Self, &'static str> {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err($err_msg);
                }
                let parsed = url::Url::parse(trimmed).map_err(|_| $err_msg)?;
                if matches!(parsed.scheme(), $($scheme)|+) {
                    Ok(Self(trimmed.to_string()))
                } else {
                    Err($err_msg)
                }
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_inner(self) -> String {
                self.0
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl std::ops::Deref for $name {
            type Target = str;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                Self::try_parse(&raw).map_err(de::Error::custom)
            }
        }
    };
}

define_validated_url!(
    /// A validated `http://` or `https://` URL (rejects `javascript:`, `data:`, `file:`, etc.).
    HttpUrl,
    ["http", "https"],
    "URL must use http:// or https:// scheme"
);

define_validated_url!(
    /// A validated `http://`, `https://`, or `magnet:` download/enclosure URL.
    PayloadUrl,
    ["http", "https", "magnet"],
    "download URL must use http://, https://, or magnet: scheme"
);

/// A validated polling interval guaranteed to be at least [`PollInterval::MIN_SECS`] seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct PollInterval(i32);

impl PollInterval {
    pub const MIN_SECS: i32 = 30;
    pub const DEFAULT: Self = Self(1800);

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

    pub const fn as_secs(self) -> i32 {
        self.0
    }
}

impl Default for PollInterval {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl fmt::Display for PollInterval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for PollInterval {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let secs = i32::deserialize(deserializer)?;
        Self::try_new(secs).map_err(de::Error::custom)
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

pub(crate) fn deserialize_opt_http_url<'de, D>(deserializer: D) -> Result<Option<HttpUrl>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    match clean_opt_str(opt.as_deref()) {
        Some(raw) => HttpUrl::try_parse(&raw)
            .map(Some)
            .map_err(de::Error::custom),
        None => Ok(None),
    }
}

pub(crate) fn deserialize_opt_poll_interval<'de, D>(
    deserializer: D,
) -> Result<Option<PollInterval>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptIntervalVisitor;

    impl<'de> Visitor<'de> for OptIntervalVisitor {
        type Value = Option<PollInterval>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an integer poll interval in seconds, numeric string, or null")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(self)
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            let secs = i32::try_from(v).map_err(|_| E::custom("poll interval out of range"))?;
            PollInterval::try_new(secs).map(Some).map_err(E::custom)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            let secs = i32::try_from(v).map_err(|_| E::custom("poll interval out of range"))?;
            PollInterval::try_new(secs).map(Some).map_err(E::custom)
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let secs = trimmed
                .parse::<i32>()
                .map_err(|_| E::custom("invalid poll interval number"))?;
            PollInterval::try_new(secs).map(Some).map_err(E::custom)
        }
    }

    deserializer.deserialize_any(OptIntervalVisitor)
}

pub(crate) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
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

pub(crate) fn deserialize_double_opt_http_url<'de, D>(
    deserializer: D,
) -> Result<Option<Option<HttpUrl>>, D::Error>
where
    D: Deserializer<'de>,
{
    let inner = Option::<String>::deserialize(deserializer)?;
    match clean_opt_str(inner.as_deref()) {
        Some(raw) => HttpUrl::try_parse(&raw)
            .map(|u| Some(Some(u)))
            .map_err(de::Error::custom),
        None => Ok(Some(None)),
    }
}

pub(crate) fn deserialize_opt_i64_lenient<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptI64Visitor;

    impl<'de> Visitor<'de> for OptI64Visitor {
        type Value = Option<i64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an optional integer")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(self)
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            i64::try_from(v)
                .map(Some)
                .map_err(|_| E::custom("integer out of range"))
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(trimmed.parse::<i64>().ok())
            }
        }
    }

    deserializer.deserialize_any(OptI64Visitor)
}

pub(crate) fn deserialize_opt_u64_lenient<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptU64Visitor;

    impl<'de> Visitor<'de> for OptU64Visitor {
        type Value = Option<u64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an optional non-negative integer")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(self)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(u64::try_from(v).ok())
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(trimmed.parse::<u64>().ok())
            }
        }
    }

    deserializer.deserialize_any(OptU64Visitor)
}

pub(crate) fn deserialize_opt_bool_lenient<'de, D>(
    deserializer: D,
) -> Result<Option<bool>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptBoolVisitor;

    impl<'de> Visitor<'de> for OptBoolVisitor {
        type Value = Option<bool>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an optional boolean")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(self)
        }

        fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            match v.trim().to_ascii_lowercase().as_str() {
                "" => Ok(None),
                "true" | "1" | "yes" | "on" => Ok(Some(true)),
                "false" | "0" | "no" | "off" => Ok(Some(false)),
                _ => Ok(None),
            }
        }
    }

    deserializer.deserialize_any(OptBoolVisitor)
}
