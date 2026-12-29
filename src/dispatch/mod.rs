use reqwest::header::{HeaderMap, HeaderName, HeaderValue, REFERER};
use reqwest::multipart::{Form, Part};
use serde::Serialize;

use crate::config::{
    DeclarativeTarget, HttpClientConfig, QbittorrentAuth, QbittorrentTarget, SabnzbdTarget,
    TargetDriver, TargetKind, TargetRouting, WebhookTarget,
};
use crate::domain::{Entry, clean_opt_str};
use crate::error::{AppError, AppResult};
use crate::net::{
    base_http_client, read_body_limited, redact_reqwest_err, same_origin_redirect_policy,
};

const MAX_PROXY_PAYLOAD_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct TargetSummary {
    pub id: String,
    pub name: String,
    pub kind: TargetKind,
    #[serde(flatten)]
    pub routing: TargetRouting,
}

impl TargetSummary {
    pub fn matches_entry(&self, entry: &Entry) -> bool {
        self.routing.matches_entry(self.kind, entry)
    }
}

impl From<&DeclarativeTarget> for TargetSummary {
    fn from(t: &DeclarativeTarget) -> Self {
        let kind = t.kind();
        Self {
            id: t.id.clone(),
            name: t.name.clone(),
            kind,
            routing: t.routing.resolved(kind),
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

#[derive(Serialize)]
struct WebhookPayload<'a> {
    target_id: &'a str,
    target_name: &'a str,
    download_url: &'a str,
    entry: &'a Entry,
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
        let target_client = base_http_client(http_cfg)
            .redirect(same_origin_redirect_policy(5))
            .build()?;

        let download_client = base_http_client(http_cfg)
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
            .filter(|t| t.routing.enabled)
            .map(TargetSummary::from)
            .collect()
    }

    pub fn matching_targets(&self, entry: &Entry) -> Vec<TargetSummary> {
        self.targets
            .iter()
            .filter(|t| t.matches_entry(entry))
            .map(TargetSummary::from)
            .collect()
    }

    pub fn find_target(&self, target_id: &str) -> Option<&DeclarativeTarget> {
        self.targets
            .iter()
            .find(|t| t.routing.enabled && t.id == target_id)
    }

    pub async fn dispatch(&self, target: &DeclarativeTarget, entry: &Entry) -> AppResult<String> {
        let download_url = entry.primary_action_url().ok_or_else(|| {
            AppError::Validation(format!("entry {} has no download or entry URL", entry.id))
        })?;

        match &target.driver {
            TargetDriver::Sabnzbd(sab) => {
                self.dispatch_sabnzbd(&target.id, sab, entry, download_url)
                    .await
            }
            TargetDriver::Qbittorrent(qbit) => {
                self.dispatch_qbittorrent(qbit, entry, download_url).await
            }
            TargetDriver::Webhook(hook) => {
                self.dispatch_webhook(target, hook, entry, download_url)
                    .await
            }
        }
    }

    async fn fetch_proxy_part(
        &self,
        download_url: &str,
        entry_title: &str,
        label: &str,
        ext: &str,
        mime: &'static str,
    ) -> AppResult<Part> {
        let resp = self
            .download_client
            .get(download_url)
            .send()
            .await
            .map_err(|e| {
                AppError::Upstream(format!(
                    "failed to fetch {label} payload: {}",
                    redact_reqwest_err(&e)
                ))
            })?
            .error_for_status()
            .map_err(|e| {
                AppError::Upstream(format!(
                    "{label} fetch returned error: {}",
                    redact_reqwest_err(&e)
                ))
            })?;

        let bytes = read_body_limited(resp, MAX_PROXY_PAYLOAD_BYTES)
            .await
            .map_err(|e| AppError::Upstream(format!("failed reading {label} bytes: {e}")))?;

        let filename = format!("{}.{ext}", sanitize_filename(entry_title));
        Part::bytes(bytes)
            .file_name(filename)
            .mime_str(mime)
            .map_err(|e| AppError::Internal(e.into()))
    }

    async fn dispatch_sabnzbd(
        &self,
        target_id: &str,
        sab: &SabnzbdTarget,
        entry: &Entry,
        download_url: &str,
    ) -> AppResult<String> {
        let api_key = clean_opt_str(Some(&sab.api_key)).ok_or_else(|| {
            AppError::Validation(format!("SABnzbd target '{target_id}' is missing api_key"))
        })?;
        let api_url = format!("{}/api", sab.url.trim_end_matches('/'));
        let category = clean_opt_str(sab.category.as_deref());

        let resp = if sab.proxy_fetch {
            let file_part = self
                .fetch_proxy_part(
                    download_url,
                    &entry.title,
                    "NZB",
                    "nzb",
                    "application/x-nzb",
                )
                .await?;

            let mut form = Form::new()
                .text("mode", "addfile")
                .text("apikey", api_key)
                .text("output", "json")
                .text("nzbname", entry.title.clone())
                .part("name", file_part);

            if let Some(cat) = category {
                form = form.text("cat", cat);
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
                ("apikey", api_key),
                ("output", "json".to_string()),
            ];
            if let Some(cat) = category {
                query.push(("cat", cat));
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
        qbit: &QbittorrentTarget,
        entry: &Entry,
        download_url: &str,
    ) -> AppResult<String> {
        let base_url = qbit.url.trim_end_matches('/');

        // Dedicated cookie-enabled client so qBittorrent's SID cookie stays isolated per target call
        let qbit_client = base_http_client(&self.http_cfg)
            .cookie_store(true)
            .redirect(same_origin_redirect_policy(5))
            .build()
            .map_err(|e| AppError::Internal(e.into()))?;

        let mut bearer_key: Option<String> = None;
        match &qbit.auth {
            Some(QbittorrentAuth::ApiKey { api_key }) => {
                bearer_key = clean_opt_str(Some(api_key));
            }
            Some(QbittorrentAuth::Credentials { username, password }) => {
                if let Some(user) = clean_opt_str(Some(username)) {
                    let login_url = format!("{base_url}/api/v2/auth/login");
                    let login_resp = qbit_client
                        .post(&login_url)
                        .header(REFERER, base_url)
                        .form(&[("username", user.as_str()), ("password", password.as_str())])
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
            }
            None => {}
        }

        let mut form = Form::new();
        if qbit.proxy_fetch && !download_url.starts_with("magnet:") {
            let file_part = self
                .fetch_proxy_part(
                    download_url,
                    &entry.title,
                    "torrent",
                    "torrent",
                    "application/x-bittorrent",
                )
                .await?;
            form = form.part("torrents", file_part);
        } else {
            form = form.text("urls", download_url.to_string());
        }

        if let Some(cat) = clean_opt_str(qbit.category.as_deref()) {
            form = form.text("category", cat);
        }

        if !qbit.tags.is_empty() {
            let joined = qbit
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

        if qbit.paused {
            // Send both legacy `paused` (v4) and `stopped` (v5+) flags
            form = form.text("paused", "true").text("stopped", "true");
        }

        let add_url = format!("{base_url}/api/v2/torrents/add");
        let mut add_req = qbit_client
            .post(&add_url)
            .header(REFERER, base_url)
            .multipart(form);
        if let Some(key) = bearer_key {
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
        hook: &WebhookTarget,
        entry: &Entry,
        download_url: &str,
    ) -> AppResult<String> {
        let mut header_map = HeaderMap::new();
        for (k, v) in &hook.headers {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                AppError::Validation(format!("invalid webhook header name '{k}': {e}"))
            })?;
            let value = HeaderValue::from_str(v).map_err(|e| {
                AppError::Validation(format!("invalid webhook header value for '{k}': {e}"))
            })?;
            header_map.insert(name, value);
        }

        let payload = WebhookPayload {
            target_id: &target.id,
            target_name: &target.name,
            download_url,
            entry,
        };

        let resp = self
            .target_client
            .post(hook.url.as_str())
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
