use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_with::{DefaultOnError, serde_as};

use crate::domain::{Entry, HttpUrl, NonEmptyString, PayloadKind};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Sabnzbd,
    Qbittorrent,
    Webhook,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sabnzbd => "sabnzbd",
            Self::Qbittorrent => "qbittorrent",
            Self::Webhook => "webhook",
        }
    }

    pub fn default_payload_kinds(self) -> Vec<PayloadKind> {
        match self {
            Self::Sabnzbd => vec![PayloadKind::Nzb],
            Self::Qbittorrent => vec![PayloadKind::Magnet, PayloadKind::Torrent],
            Self::Webhook => vec![
                PayloadKind::Magnet,
                PayloadKind::Nzb,
                PayloadKind::Torrent,
                PayloadKind::Link,
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRouting {
    /// Contextual payload kinds this target applies to; when empty, uses driver-specific defaults.
    #[serde(default)]
    pub payload_kinds: Vec<PayloadKind>,
    /// Optional watchlist tag scoping; when non-empty, only shown on entries whose watchlist tag matches.
    #[serde(default)]
    pub watchlist_tags: Vec<String>,
    /// When true, automatically marks the entry as read after a successful dispatch.
    #[serde(default)]
    pub auto_mark_read: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for TargetRouting {
    fn default() -> Self {
        Self {
            payload_kinds: Vec::new(),
            watchlist_tags: Vec::new(),
            auto_mark_read: false,
            enabled: true,
        }
    }
}

impl TargetRouting {
    pub fn resolved(&self, kind: TargetKind) -> Self {
        Self {
            payload_kinds: if self.payload_kinds.is_empty() {
                kind.default_payload_kinds()
            } else {
                self.payload_kinds.clone()
            },
            watchlist_tags: self.watchlist_tags.clone(),
            auto_mark_read: self.auto_mark_read,
            enabled: self.enabled,
        }
    }

    pub fn matches_entry(&self, kind: TargetKind, entry: &Entry) -> bool {
        if !self.enabled || entry.primary_action_url().is_none() {
            return false;
        }
        let allowed = if self.payload_kinds.is_empty() {
            kind.default_payload_kinds()
        } else {
            self.payload_kinds.clone()
        };
        if !allowed.contains(&entry.payload_kind) {
            return false;
        }
        if !self.watchlist_tags.is_empty() {
            let Some(tag) = entry.watchlist.tag.as_deref() else {
                return false;
            };
            if !self
                .watchlist_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case(tag))
            {
                return false;
            }
        }
        true
    }
}

#[serde_as]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SabnzbdTarget {
    pub url: HttpUrl,
    pub api_key: NonEmptyString,
    #[serde(default)]
    #[serde_as(deserialize_as = "DefaultOnError<Option<_>>")]
    pub category: Option<NonEmptyString>,
    /// When true, blip downloads the `.nzb` bytes and uploads via `mode=addfile`.
    #[serde(default)]
    pub proxy_fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum QbittorrentAuth {
    ApiKey {
        api_key: String,
    },
    Credentials {
        username: String,
        #[serde(default)]
        password: String,
    },
}

#[serde_as]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QbittorrentTarget {
    pub url: HttpUrl,
    #[serde(default)]
    pub auth: Option<QbittorrentAuth>,
    #[serde(default)]
    #[serde_as(deserialize_as = "DefaultOnError<Option<_>>")]
    pub category: Option<NonEmptyString>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub paused: bool,
    /// When true, blip downloads `.torrent` bytes and uploads multipart instead of passing URL.
    #[serde(default)]
    pub proxy_fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookTarget {
    pub url: HttpUrl,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetDriver {
    Sabnzbd(SabnzbdTarget),
    Qbittorrent(QbittorrentTarget),
    Webhook(WebhookTarget),
}

impl TargetDriver {
    pub fn kind(&self) -> TargetKind {
        match self {
            Self::Sabnzbd(_) => TargetKind::Sabnzbd,
            Self::Qbittorrent(_) => TargetKind::Qbittorrent,
            Self::Webhook(_) => TargetKind::Webhook,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeTarget {
    /// Stable identifier used in API dispatch calls (e.g. "sabnzbd", "qbit-movies").
    pub id: NonEmptyString,
    /// Display label for UI action buttons (e.g. "SABnzbd", "qBittorrent").
    pub name: NonEmptyString,
    #[serde(flatten)]
    pub routing: TargetRouting,
    #[serde(flatten)]
    pub driver: TargetDriver,
}

impl DeclarativeTarget {
    pub fn kind(&self) -> TargetKind {
        self.driver.kind()
    }

    pub fn matches_entry(&self, entry: &Entry) -> bool {
        self.routing.matches_entry(self.kind(), entry)
    }
}
