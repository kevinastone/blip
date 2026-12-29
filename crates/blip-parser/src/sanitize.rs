use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use serde::{Deserialize, Deserializer, Serialize, de};

/// HTML fragment sanitized through `ammonia` with an explicit tag & URL-scheme allowlist.
/// Guaranteed non-empty and safe to render without re-escaping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SanitizedHtml(String);

impl SanitizedHtml {
    /// Default upper bound (64 KiB) on raw input length passed to [`SanitizedHtml::from_raw`].
    pub const DEFAULT_MAX_INPUT_BYTES: usize = 64 * 1024;

    /// Sanitizes untrusted HTML using [`Self::DEFAULT_MAX_INPUT_BYTES`] as the input byte limit.
    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::from_raw_with_limit(raw, Self::DEFAULT_MAX_INPUT_BYTES)
    }

    /// Sanitizes untrusted HTML with an explicit tag & URL-scheme allowlist, truncating inputs
    /// longer than `max_bytes` on a UTF-8 character boundary before sanitizing.
    ///
    /// Strips scripts, event handlers, iframes, styles, and remote images (preventing tracker
    /// pixels), while preserving safe formatting tags and hardening links with
    /// `rel="noopener noreferrer"` and `target="_blank"`.
    pub fn from_raw_with_limit(raw: &str, max_bytes: usize) -> Option<Self> {
        static SANITIZER: OnceLock<ammonia::Builder<'static>> = OnceLock::new();

        let trimmed = raw.trim();
        if trimmed.is_empty() || max_bytes == 0 {
            return None;
        }

        let bounded = truncate_utf8(trimmed, max_bytes);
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
        (!cleaned.is_empty()).then(|| Self(cleaned.to_string()))
    }

    /// Reconstructs a [`SanitizedHtml`] value from already-sanitized persisted storage.
    pub fn from_stored(sanitized: String) -> Option<Self> {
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
        Self::from_raw(&raw)
            .ok_or_else(|| de::Error::custom("HTML content is empty after sanitization"))
    }
}

pub(crate) fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
