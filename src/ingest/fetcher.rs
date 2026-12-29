use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, RETRY_AFTER};

use super::parser::{ParsedFeed, parse_feed_bytes};
use crate::config::HttpClientConfig;
use crate::domain::SecretFeedUrl;
use crate::error::{AppError, AppResult};

const MAX_FEED_BODY_BYTES: usize = 16 * 1024 * 1024;
const FEED_ACCEPT_HEADER: &str =
    "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, */*;q=0.8";

#[derive(Debug, Clone)]
pub enum FetchResult {
    NotModified,
    Fetched {
        feed: ParsedFeed,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("HTTP {status}: {message}")]
    HttpStatus {
        status: u16,
        message: String,
        retry_after_secs: Option<i64>,
    },
    #[error("network error: {0}")]
    Network(String),
    #[error("feed parse error: {0}")]
    Parse(String),
}

#[derive(Clone)]
pub struct FeedFetcher {
    client: reqwest::Client,
}

impl FeedFetcher {
    pub fn new(cfg: &HttpClientConfig) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(&cfg.user_agent)
            .timeout(Duration::from_secs(cfg.timeout_secs))
            .gzip(true)
            .deflate(true)
            .referer(false)
            .redirect(reqwest::redirect::Policy::limited(8))
            .build()?;
        Ok(Self { client })
    }

    pub async fn fetch(
        &self,
        url: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<FetchResult, FetchError> {
        let mut req = self.client.get(url).header(ACCEPT, FEED_ACCEPT_HEADER);

        if let Some(tag) = etag.filter(|s| !s.is_empty()) {
            req = req.header(IF_NONE_MATCH, tag);
        }
        if let Some(lm) = last_modified.filter(|s| !s.is_empty()) {
            req = req.header(IF_MODIFIED_SINCE, lm);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| FetchError::Network(redact_reqwest_err(&e)))?;

        let status = resp.status();
        if status == StatusCode::NOT_MODIFIED {
            return Ok(FetchResult::NotModified);
        }

        if !status.is_success() {
            let retry_after_secs = resp
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<i64>().ok())
                .filter(|&n| n > 0);

            return Err(FetchError::HttpStatus {
                status: status.as_u16(),
                message: status
                    .canonical_reason()
                    .unwrap_or("upstream error")
                    .to_string(),
                retry_after_secs,
            });
        }

        let new_etag = header_string(&resp, ETAG);
        let new_last_modified = header_string(&resp, LAST_MODIFIED);
        let bytes = read_body_limited(resp, MAX_FEED_BODY_BYTES).await?;
        let feed = parse_feed_bytes(&bytes).map_err(FetchError::Parse)?;

        Ok(FetchResult::Fetched {
            feed,
            etag: new_etag,
            last_modified: new_last_modified,
        })
    }

    pub async fn preview(&self, url: &str) -> AppResult<ParsedFeed> {
        let validated = SecretFeedUrl::parse(url).map_err(AppError::Validation)?;

        match self.fetch(validated.expose_secret(), None, None).await {
            Ok(FetchResult::Fetched { feed, .. }) => Ok(feed),
            Ok(FetchResult::NotModified) => Err(AppError::Upstream(
                "unexpected 304 Not Modified without conditional headers".to_string(),
            )),
            Err(e) => Err(AppError::Upstream(e.to_string())),
        }
    }
}

fn header_string(resp: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

pub(crate) async fn read_body_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, FetchError> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(FetchError::Network(format!(
            "response body exceeds {max_bytes} byte limit"
        )));
    }

    let initial_cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map(|n| n.min(max_bytes).min(256 * 1024))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(initial_cap);

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| FetchError::Network(redact_reqwest_err(&e)))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(FetchError::Network(format!(
                "response body exceeds {max_bytes} byte limit"
            )));
        }
        buf.extend_from_slice(&chunk);
    }

    Ok(buf)
}

pub(crate) fn redact_reqwest_err(err: &reqwest::Error) -> String {
    if let Some(url) = err.url() {
        let masked = crate::domain::mask_sensitive_url(url.as_str());
        err.to_string().replace(url.as_str(), &masked)
    } else {
        err.to_string()
    }
}
