use std::time::Duration;

use crate::config::HttpClientConfig;
use crate::domain::mask_sensitive_url;

/// Shared base `reqwest::ClientBuilder` configured with `blip`'s User-Agent, timeout,
/// compression, and Referer suppression.
pub(crate) fn base_http_client(cfg: &HttpClientConfig) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(&cfg.user_agent)
        .timeout(Duration::from_secs(cfg.timeout_secs.into_inner()))
        .gzip(true)
        .deflate(true)
        .referer(false)
}

/// Allows benign same-origin redirects (e.g. path normalization) up to `max_hops`,
/// while blocking cross-origin redirects so custom headers and API keys are never forwarded
/// to a different host, scheme, or port.
pub(crate) fn same_origin_redirect_policy(max_hops: usize) -> reqwest::redirect::Policy {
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

pub(crate) async fn read_body_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(format!("response body exceeds {max_bytes} byte limit"));
    }

    let initial_cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map(|n| n.min(max_bytes).min(256 * 1024))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(initial_cap);

    while let Some(chunk) = resp.chunk().await.map_err(|e| redact_reqwest_err(&e))? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("response body exceeds {max_bytes} byte limit"));
        }
        buf.extend_from_slice(&chunk);
    }

    Ok(buf)
}

pub(crate) fn redact_reqwest_err(err: &reqwest::Error) -> String {
    if let Some(url) = err.url() {
        let masked = mask_sensitive_url(url.as_str());
        err.to_string().replace(url.as_str(), &masked)
    } else {
        err.to_string()
    }
}
