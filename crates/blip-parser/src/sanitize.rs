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

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::script(r#"<script>alert('xss')</script><p>Safe</p>"#)]
    #[case::iframe(r#"<iframe src="https://evil.example"></iframe><p>Safe</p>"#)]
    #[case::img_tracker(
        r#"<img src="https://tracker.example/pixel.gif" onerror="alert(1)" /><p>Safe</p>"#
    )]
    #[case::svg_onload(r#"<svg onload="alert(1)"><circle r="10"/></svg><p>Safe</p>"#)]
    #[case::style(r#"<style>body{display:none}</style><p>Safe</p>"#)]
    #[case::js_href_and_onclick(
        r#"<a href="javascript:alert(1)" onclick="steal()">Click</a><p>Safe</p>"#
    )]
    #[case::data_href(r#"<a href="data:text/html,<script>alert(1)</script>">Data</a><p>Safe</p>"#)]
    #[case::vbscript_href(r#"<a href="vbscript:msgbox(1)">VB</a><p>Safe</p>"#)]
    fn strips_xss_and_tracker_pixels(#[case] raw: &str) {
        let cleaned = SanitizedHtml::from_raw(raw)
            .unwrap_or_else(|| panic!("expected non-empty sanitized output for: {raw}"));
        let s = cleaned.as_str();
        assert!(s.contains("<p>Safe</p>"), "lost safe content in: {s}");
        for forbidden in [
            "<script",
            "<iframe",
            "<img",
            "<svg",
            "<style",
            "onclick",
            "onerror",
            "onload",
            "javascript:",
            "data:text/html",
            "vbscript:",
        ] {
            assert!(!s.contains(forbidden), "{forbidden} leaked into: {s}");
        }
    }

    #[test]
    fn hardens_links_and_allows_magnet() {
        let raw = r#"<p><a href="https://example.org/info">Info</a> and <a href="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567">Magnet</a></p>"#;
        let cleaned = SanitizedHtml::from_raw(raw).unwrap();
        let s = cleaned.as_str();
        assert!(s.contains(r#"href="https://example.org/info""#));
        assert!(
            s.contains(r#"href="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567""#)
        );
        assert!(s.contains(r#"rel="noopener noreferrer""#));
        assert!(s.contains(r#"target="_blank""#));
    }

    #[rstest]
    #[case::empty("", None)]
    #[case::whitespace("   \n\t  ", None)]
    #[case::stripped_to_empty("<script>alert(1)</script><img src='https://x.test/p.gif'>", None)]
    #[case::preserves_newlines_without_rewriting("Line 1\nLine 2", Some("Line 1\nLine 2"))]
    fn handles_empty_and_preserves_plain_text(#[case] raw: &str, #[case] expected: Option<&str>) {
        assert_eq!(
            SanitizedHtml::from_raw(raw)
                .as_ref()
                .map(SanitizedHtml::as_str),
            expected
        );
    }

    #[test]
    fn respects_custom_byte_limit_on_multibyte_utf8_boundaries() {
        let input = "aééé";
        assert_eq!(
            SanitizedHtml::from_raw_with_limit(input, 2)
                .as_ref()
                .map(SanitizedHtml::as_str),
            Some("a")
        );
        assert_eq!(
            SanitizedHtml::from_raw_with_limit(input, 3)
                .as_ref()
                .map(SanitizedHtml::as_str),
            Some("aé")
        );
        assert_eq!(SanitizedHtml::from_raw_with_limit(input, 0), None);

        let huge = "a".repeat(SanitizedHtml::DEFAULT_MAX_INPUT_BYTES - 1) + "éééé";
        let cleaned = SanitizedHtml::from_raw(&huge).unwrap();
        assert!(cleaned.as_str().len() <= SanitizedHtml::DEFAULT_MAX_INPUT_BYTES);
    }

    #[test]
    fn from_stored_and_serde_validation() {
        assert_eq!(SanitizedHtml::from_stored(String::new()), None);
        let stored = SanitizedHtml::from_stored("<p>ok</p>".to_string()).unwrap();
        assert_eq!(stored.as_str(), "<p>ok</p>");

        let deserialized: SanitizedHtml =
            serde_json::from_str(r#""<script>x()</script><p>hello</p>""#).unwrap();
        assert_eq!(deserialized.as_str(), "<p>hello</p>");

        // Empty or stripped-to-empty values fail deserialization rather than producing empty HTML
        assert!(serde_json::from_str::<SanitizedHtml>(r#""""#).is_err());
        assert!(serde_json::from_str::<SanitizedHtml>(r#""<script>alert(1)</script>""#).is_err());
    }
}
