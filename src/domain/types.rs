use std::fmt;

use nutype::nutype;
use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::mask_sensitive_url;

/// Trims an optional string and maps empty/whitespace-only values to `None`.
pub fn clean_opt_str(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// A trimmed, guaranteed non-empty string.
#[nutype(
    sanitize(trim),
    validate(not_empty),
    derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        Hash,
        Display,
        AsRef,
        FromStr,
        TryFrom,
        Into,
        Serialize,
        Deserialize,
    )
)]
pub struct NonEmptyString(String);

impl NonEmptyString {
    pub fn as_str(&self) -> &str {
        self.as_ref()
    }
}

impl std::ops::Deref for NonEmptyString {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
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
