use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, REFERER};
use reqwest::multipart::{Form, Part};
use serde::Serialize;

use crate::config::{DeclarativeTarget, HttpClientConfig, TargetKind};
use crate::domain::{Entry, PayloadKind};
use crate::error::{AppError, AppResult};
use crate::ingest::{read_body_limited, redact_reqwest_err};

const MAX_PROXY_PAYLOAD_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct TargetSummary {
    pub id: String,
    pub name: String,
    pub kind: TargetKind,
    pub payload_kinds: Vec<PayloadKind>,
    pub watchlist_tags: Vec<String>,
    pub auto_mark_read: bool,
    pub enabled: bool,
}

impl TargetSummary {
    pub fn matches_entry(&self, entry: &Entry) -> bool {
        if !self.enabled || entry.primary_action_url().is_none() {
            return false;
        }
        if !self.payload_kinds.contains(&entry.payload_kind) {
            return false;
        }
        if !self.watchlist_tags.is_empty() {
            let Some(tag) = entry.watchlist_tag.as_deref() else {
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

impl From<&DeclarativeTarget> for TargetSummary {
    fn from(t: &DeclarativeTarget) -> Self {
        Self {
            id: t.id.clone(),
            name: t.name.clone(),
            kind: t.kind,
            payload_kinds: t.effective_payload_kinds(),
            watchlist_tags: t.watchlist_tags.clone(),
            auto_mark_read: t.auto_mark_read,
            enabled: t.enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DispatchReceipt {
    pub target_id: String,
    pub target_name: String,
    pub message: String,
    pub auto_marked_read: bool,
}

#[derive(Clone)]
pub struct Dispatcher {
    http_cfg: HttpClientConfig,
    /// Used for authenticated SABnzbd and Webhook calls: no Referer and blocks cross-origin redirects.
    target_client: reqwest::Client,
    /// Used for `proxy_fetch` downloads of external `.nzb` / `.torrent` payloads: no Referer, allows redirects.
    download_client: reqwest::Client,
    targets: Vec<DeclarativeTarget>,
}

impl Dispatcher {
    pub fn new(
        http_cfg: &HttpClientConfig,
        targets: Vec<DeclarativeTarget>,
    ) -> anyhow::Result<Self> {
        let target_client = reqwest::Client::builder()
            .user_agent(&http_cfg.user_agent)
            .timeout(Duration::from_secs(http_cfg.timeout_secs))
            .gzip(true)
            .deflate(true)
            .referer(false)
            .redirect(same_origin_redirect_policy(5))
            .build()?;

        let download_client = reqwest::Client::builder()
            .user_agent(&http_cfg.user_agent)
            .timeout(Duration::from_secs(http_cfg.timeout_secs))
            .gzip(true)
            .deflate(true)
            .referer(false)
            .redirect(reqwest::redirect::Policy::limited(8))
            .build()?;

        Ok(Self {
            http_cfg: http_cfg.clone(),
            target_client,
            download_client,
            targets,
        })
    }

    pub fn list_targets(&self) -> Vec<TargetSummary> {
        self.targets
            .iter()
            .filter(|t| t.enabled)
            .map(TargetSummary::from)
            .collect()
    }

    pub fn matching_targets(&self, entry: &Entry) -> Vec<TargetSummary> {
        if entry.primary_action_url().is_none() {
            return Vec::new();
        }
        self.targets
            .iter()
            .filter(|t| t.matches_entry(entry.payload_kind, entry.watchlist_tag.as_deref()))
            .map(TargetSummary::from)
            .collect()
    }

    pub fn find_target(&self, target_id: &str) -> Option<&DeclarativeTarget> {
        self.targets.iter().find(|t| t.enabled && t.id == target_id)
    }

    pub async fn dispatch(&self, target: &DeclarativeTarget, entry: &Entry) -> AppResult<String> {
        let download_url = entry.primary_action_url().ok_or_else(|| {
            AppError::Validation(format!("entry {} has no download or entry URL", entry.id))
        })?;

        match target.kind {
            TargetKind::Sabnzbd => self.dispatch_sabnzbd(target, entry, download_url).await,
            TargetKind::Qbittorrent => self.dispatch_qbittorrent(target, entry, download_url).await,
            TargetKind::Webhook => self.dispatch_webhook(target, entry, download_url).await,
        }
    }

    async fn dispatch_sabnzbd(
        &self,
        target: &DeclarativeTarget,
        entry: &Entry,
        download_url: &str,
    ) -> AppResult<String> {
        let api_key = target
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Validation(format!("SABnzbd target '{}' is missing api_key", target.id))
            })?;

        let api_url = format!("{}/api", target.url.trim_end_matches('/'));

        let resp = if target.proxy_fetch {
            let nzb_resp = self
                .download_client
                .get(download_url)
                .send()
                .await
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "failed to fetch NZB payload: {}",
                        redact_reqwest_err(&e)
                    ))
                })?
                .error_for_status()
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "NZB fetch returned error: {}",
                        redact_reqwest_err(&e)
                    ))
                })?;
            let nzb_bytes = read_body_limited(nzb_resp, MAX_PROXY_PAYLOAD_BYTES)
                .await
                .map_err(|e| AppError::Upstream(format!("failed reading NZB bytes: {e}")))?;

            let filename = format!("{}.nzb", sanitize_filename(&entry.title));
            let file_part = Part::bytes(nzb_bytes)
                .file_name(filename)
                .mime_str("application/x-nzb")
                .map_err(|e| AppError::Internal(e.into()))?;

            let mut form = Form::new()
                .text("mode", "addfile")
                .text("apikey", api_key.to_string())
                .text("output", "json")
                .text("nzbname", entry.title.clone())
                .part("name", file_part);

            if let Some(ref cat) = target.category
                && !cat.trim().is_empty()
            {
                form = form.text("cat", cat.trim().to_string());
            }

            self.target_client
                .post(&api_url)
                .multipart(form)
                .send()
                .await
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "SABnzbd request failed: {}",
                        redact_reqwest_err(&e)
                    ))
                })?
        } else {
            let mut query: Vec<(&str, String)> = vec![
                ("mode", "addurl".to_string()),
                ("name", download_url.to_string()),
                ("nzbname", entry.title.clone()),
                ("apikey", api_key.to_string()),
                ("output", "json".to_string()),
            ];
            if let Some(ref cat) = target.category
                && !cat.trim().is_empty()
            {
                query.push(("cat", cat.trim().to_string()));
            }

            self.target_client
                .get(&api_url)
                .query(&query)
                .send()
                .await
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "SABnzbd request failed: {}",
                        redact_reqwest_err(&e)
                    ))
                })?
        };

        let status = resp.status();
        let body: serde_json::Value = resp.json().await.map_err(|e| {
            AppError::Upstream(format!(
                "invalid SABnzbd JSON response ({status}): {}",
                redact_reqwest_err(&e)
            ))
        })?;

        if !status.is_success() || body.get("status").and_then(|v| v.as_bool()) != Some(true) {
            let err_msg = body
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("SABnzbd rejected the request");
            return Err(AppError::Upstream(format!("SABnzbd error: {err_msg}")));
        }

        let nzo_id = body
            .get("nzo_ids")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str());

        Ok(match nzo_id {
            Some(id) => format!("Queued in SABnzbd ({id})"),
            None => "Queued in SABnzbd".to_string(),
        })
    }

    async fn dispatch_qbittorrent(
        &self,
        target: &DeclarativeTarget,
        entry: &Entry,
        download_url: &str,
    ) -> AppResult<String> {
        let base_url = target.url.trim_end_matches('/');

        // Use a dedicated cookie-enabled client so qBittorrent's SID cookie stays isolated per target call
        let qbit_client = reqwest::Client::builder()
            .user_agent(&self.http_cfg.user_agent)
            .timeout(Duration::from_secs(self.http_cfg.timeout_secs))
            .cookie_store(true)
            .referer(false)
            .redirect(same_origin_redirect_policy(5))
            .build()
            .map_err(|e| AppError::Internal(e.into()))?;

        let api_key = target
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if api_key.is_none()
            && let Some(ref username) = target.username
            && !username.trim().is_empty()
        {
            let login_url = format!("{base_url}/api/v2/auth/login");
            let password = target.password.as_deref().unwrap_or("");
            let login_resp = qbit_client
                .post(&login_url)
                .header(REFERER, base_url)
                .form(&[("username", username.trim()), ("password", password)])
                .send()
                .await
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "qBittorrent login failed: {}",
                        redact_reqwest_err(&e)
                    ))
                })?;

            let login_status = login_resp.status();
            let login_body = login_resp.text().await.unwrap_or_default();
            if !login_status.is_success() || login_body.trim() != "Ok." {
                return Err(AppError::Upstream(format!(
                    "qBittorrent authentication rejected ({login_status}): {}",
                    login_body.trim()
                )));
            }
        }

        let mut form = Form::new();
        if target.proxy_fetch && !download_url.starts_with("magnet:") {
            let torrent_resp = self
                .download_client
                .get(download_url)
                .send()
                .await
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "failed to fetch torrent payload: {}",
                        redact_reqwest_err(&e)
                    ))
                })?
                .error_for_status()
                .map_err(|e| {
                    AppError::Upstream(format!(
                        "torrent fetch returned error: {}",
                        redact_reqwest_err(&e)
                    ))
                })?;
            let torrent_bytes = read_body_limited(torrent_resp, MAX_PROXY_PAYLOAD_BYTES)
                .await
                .map_err(|e| AppError::Upstream(format!("failed reading torrent bytes: {e}")))?;

            let filename = format!("{}.torrent", sanitize_filename(&entry.title));
            let file_part = Part::bytes(torrent_bytes)
                .file_name(filename)
                .mime_str("application/x-bittorrent")
                .map_err(|e| AppError::Internal(e.into()))?;
            form = form.part("torrents", file_part);
        } else {
            form = form.text("urls", download_url.to_string());
        }

        if let Some(ref cat) = target.category
            && !cat.trim().is_empty()
        {
            form = form.text("category", cat.trim().to_string());
        }

        if !target.tags.is_empty() {
            let joined = target
                .tags
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            if !joined.is_empty() {
                form = form.text("tags", joined);
            }
        }

        if target.paused {
            // Send both legacy `paused` (v4) and `stopped` (v5+) flags
            form = form.text("paused", "true").text("stopped", "true");
        }

        let add_url = format!("{base_url}/api/v2/torrents/add");
        let mut add_req = qbit_client
            .post(&add_url)
            .header(REFERER, base_url)
            .multipart(form);
        if let Some(key) = api_key {
            add_req = add_req.bearer_auth(key);
        }
        let add_resp = add_req.send().await.map_err(|e| {
            AppError::Upstream(format!(
                "qBittorrent add failed: {}",
                redact_reqwest_err(&e)
            ))
        })?;

        let status = add_resp.status();
        let body = add_resp.text().await.unwrap_or_default();
        if !status.is_success() || body.trim().eq_ignore_ascii_case("Fails.") {
            return Err(AppError::Upstream(format!(
                "qBittorrent rejected torrent ({status}): {}",
                body.trim()
            )));
        }

        Ok("Added to qBittorrent".to_string())
    }

    async fn dispatch_webhook(
        &self,
        target: &DeclarativeTarget,
        entry: &Entry,
        download_url: &str,
    ) -> AppResult<String> {
        let mut header_map = HeaderMap::new();
        for (k, v) in &target.headers {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                AppError::Validation(format!("invalid webhook header name '{k}': {e}"))
            })?;
            let value = HeaderValue::from_str(v).map_err(|e| {
                AppError::Validation(format!("invalid webhook header value for '{k}': {e}"))
            })?;
            header_map.insert(name, value);
        }

        let payload = serde_json::json!({
            "target_id": target.id,
            "target_name": target.name,
            "download_url": download_url,
            "entry": {
                "id": entry.id,
                "watchlist_id": entry.watchlist_id,
                "watchlist_title": entry.watchlist_title,
                "watchlist_tag": entry.watchlist_tag,
                "title": entry.title,
                "entry_url": entry.entry_url,
                "download_url": entry.download_url,
                "payload_kind": entry.payload_kind,
                "size_bytes": entry.size_bytes,
                "seeders": entry.seeders,
                "peers": entry.peers,
                "category": entry.category,
                "infohash": entry.infohash,
                "published_at": entry.published_at,
                "discovered_at": entry.discovered_at,
            }
        });

        let resp = self
            .target_client
            .post(&target.url)
            .headers(header_map)
            .json(&payload)
            .send()
            .await
            .map_err(|e| {
                AppError::Upstream(format!(
                    "webhook request failed: {}",
                    redact_reqwest_err(&e)
                ))
            })?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let snippet: String = body.trim().chars().take(160).collect();
            return Err(AppError::Upstream(format!(
                "webhook returned HTTP {status}: {snippet}"
            )));
        }

        Ok(format!(
            "Delivered to {} (HTTP {})",
            target.name,
            status.as_u16()
        ))
    }
}

/// Allows benign same-origin redirects (e.g. path normalization) up to `max_hops`,
/// but blocks cross-origin redirects so custom headers and API keys are never forwarded
/// to a different host, scheme, or port.
fn same_origin_redirect_policy(max_hops: usize) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= max_hops {
            return attempt.error("too many redirects");
        }
        if let Some(prev) = attempt.previous().last()
            && prev.origin() != attempt.url().origin()
        {
            return attempt.error("refusing cross-origin redirect for authenticated target");
        }
        attempt.follow()
    })
}

fn sanitize_filename(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "release".to_string()
    } else {
        trimmed.to_string()
    }
}
