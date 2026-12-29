use reqwest::StatusCode;
use reqwest::header::{ACCEPT, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, RETRY_AFTER};

use crate::config::HttpClientConfig;
use crate::domain::{CacheValidators, ParsedFeed, SecretFeedUrl, clean_opt_str};
use crate::error::{AppError, AppResult};
use crate::net::{base_http_client, read_body_limited, redact_reqwest_err};
use blip_parser::{ParseError, parse_feed_bytes};

const MAX_FEED_BODY_BYTES: usize = 16 * 1024 * 1024;
const FEED_ACCEPT_HEADER: &str =
    "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, */*;q=0.8";

#[derive(Debug, Clone)]
pub enum FetchResult {
    NotModified,
    Fetched {
        feed: ParsedFeed,
        cache: CacheValidators,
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
    Parse(#[from] ParseError),
}

#[derive(Clone)]
pub struct FeedFetcher {
    client: reqwest::Client,
}

impl FeedFetcher {
    pub fn new(cfg: &HttpClientConfig) -> anyhow::Result<Self> {
        let client = base_http_client(cfg)
            .redirect(reqwest::redirect::Policy::limited(8))
            .build()?;
        Ok(Self { client })
    }

    pub async fn fetch(
        &self,
        url: &str,
        cache: &CacheValidators,
    ) -> Result<FetchResult, FetchError> {
        let mut req = self.client.get(url).header(ACCEPT, FEED_ACCEPT_HEADER);

        if let Some(tag) = clean_opt_str(cache.etag.as_deref()) {
            req = req.header(IF_NONE_MATCH, tag);
        }
        if let Some(lm) = clean_opt_str(cache.last_modified.as_deref()) {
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

        let next_cache = CacheValidators {
            etag: header_string(&resp, ETAG),
            last_modified: header_string(&resp, LAST_MODIFIED),
        };
        let bytes = read_body_limited(resp, MAX_FEED_BODY_BYTES)
            .await
            .map_err(FetchError::Network)?;
        let feed = parse_feed_bytes(&bytes).map_err(FetchError::Parse)?;

        Ok(FetchResult::Fetched {
            feed,
            cache: next_cache,
        })
    }

    pub async fn preview(&self, url: &str) -> AppResult<ParsedFeed> {
        let validated = SecretFeedUrl::parse(url).map_err(AppError::Validation)?;

        match self
            .fetch(validated.expose_secret(), &CacheValidators::default())
            .await
        {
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
