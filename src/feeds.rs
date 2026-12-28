use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, RETRY_AFTER};
use serde::Serialize;

use crate::config::HttpClientConfig;
use crate::domain::{NewEntry, PayloadKind};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<String>,
    pub entries: Vec<NewEntry>,
}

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
        let mut req = self.client.get(url).header(
            ACCEPT,
            "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, */*;q=0.8",
        );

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

        let new_etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let new_last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        let bytes = read_body_limited(resp, MAX_FEED_BODY_BYTES).await?;

        let feed = parse_feed_bytes(&bytes).map_err(FetchError::Parse)?;

        Ok(FetchResult::Fetched {
            feed,
            etag: new_etag,
            last_modified: new_last_modified,
        })
    }

    pub async fn preview(&self, url: &str) -> AppResult<ParsedFeed> {
        let parsed_url = url::Url::parse(url.trim())
            .map_err(|e| AppError::Validation(format!("invalid feed URL: {e}")))?;
        if !matches!(parsed_url.scheme(), "http" | "https") {
            return Err(AppError::Validation(
                "feed URL must start with http:// or https://".to_string(),
            ));
        }

        match self.fetch(parsed_url.as_str(), None, None).await {
            Ok(FetchResult::Fetched { feed, .. }) => Ok(feed),
            Ok(FetchResult::NotModified) => Err(AppError::Upstream(
                "unexpected 304 Not Modified without conditional headers".to_string(),
            )),
            Err(e) => Err(AppError::Upstream(e.to_string())),
        }
    }
}

const MAX_FEED_BODY_BYTES: usize = 16 * 1024 * 1024;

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
        let raw = err.to_string();
        raw.replace(url.as_str(), &masked)
    } else {
        err.to_string()
    }
}

#[derive(Debug, Default, Clone)]
struct XmlItemExtras {
    guid: Option<String>,
    title: Option<String>,
    link: Option<String>,
    comments: Option<String>,
    enclosure_url: Option<String>,
    enclosure_type: Option<String>,
    enclosure_length: Option<i64>,
    attrs: HashMap<String, String>,
}

/// Parses RSS 1.0/2.0 and Atom feeds using `feed-rs`, enriching entries with
/// `<enclosure>`, `<comments>`, and `<torznab:attr>` / `<newznab:attr>` metadata.
pub fn parse_feed_bytes(bytes: &[u8]) -> Result<ParsedFeed, String> {
    let feed = feed_rs::parser::parse(bytes).map_err(|e| e.to_string())?;
    let extras_list = extract_xml_item_extras(bytes);

    let title = feed
        .title
        .map(|t| t.content.trim().to_string())
        .filter(|s| !s.is_empty());

    let site_url = feed
        .links
        .into_iter()
        .find(|l| {
            l.rel.as_deref() != Some("self")
                && (l.href.starts_with("http://") || l.href.starts_with("https://"))
        })
        .map(|l| l.href);

    let mut entries = Vec::with_capacity(feed.entries.len());

    for (idx, item) in feed.entries.into_iter().enumerate() {
        let extra = match_item_extras(&item, idx, &extras_list);

        let item_title = item
            .title
            .as_ref()
            .map(|t| t.content.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| extra.and_then(|x| x.title.clone()))
            .unwrap_or_else(|| "(untitled release)".to_string());

        let attr_magnet = extra
            .and_then(|x| x.attrs.get("magneturl"))
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with("magnet:"));

        let infohash = extra
            .and_then(|x| x.attrs.get("infohash"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let attr_size = extra
            .and_then(|x| x.attrs.get("size"))
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|&n| n > 0);

        let seeders = extra
            .and_then(|x| x.attrs.get("seeders"))
            .and_then(|s| s.trim().parse::<i32>().ok());

        let peers = extra
            .and_then(|x| x.attrs.get("peers").or_else(|| x.attrs.get("leechers")))
            .and_then(|s| s.trim().parse::<i32>().ok());

        let category = item
            .categories
            .first()
            .map(|c| c.label.as_deref().unwrap_or(&c.term).trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                extra
                    .and_then(|x| {
                        x.attrs
                            .get("category_name")
                            .or_else(|| x.attrs.get("category"))
                    })
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });

        // Gather media/enclosure links from feed-rs and raw XML
        let mut enclosure_candidates: Vec<(String, Option<String>, Option<i64>)> = Vec::new();
        for media in &item.media {
            for content in &media.content {
                if let Some(ref u) = content.url {
                    let mime = content.content_type.as_ref().map(|m| m.to_string());
                    let sz = content.size.and_then(|n| i64::try_from(n).ok());
                    enclosure_candidates.push((u.as_str().to_string(), mime, sz));
                }
            }
        }
        for link in &item.links {
            if link.rel.as_deref() == Some("enclosure") {
                enclosure_candidates.push((
                    link.href.clone(),
                    link.media_type.clone(),
                    link.length.and_then(|n| i64::try_from(n).ok()),
                ));
            }
        }
        if let Some(x) = extra
            && let Some(ref enc_url) = x.enclosure_url
        {
            enclosure_candidates.push((
                enc_url.clone(),
                x.enclosure_type.clone(),
                x.enclosure_length,
            ));
        }

        let alternate_links: Vec<&feed_rs::model::Link> = item
            .links
            .iter()
            .filter(|l| l.rel.as_deref() != Some("enclosure"))
            .collect();

        let (raw_download_url, raw_payload_kind) = resolve_download_payload(
            attr_magnet,
            infohash.as_deref(),
            &item_title,
            &enclosure_candidates,
            &alternate_links,
            extra.and_then(|x| x.link.as_deref()),
        );
        let download_url = raw_download_url
            .as_deref()
            .and_then(crate::domain::sanitize_download_url);
        let payload_kind = if download_url.is_some() {
            raw_payload_kind
        } else {
            PayloadKind::Link
        };

        let raw_summary = item
            .content
            .and_then(|c| c.body)
            .or_else(|| item.summary.map(|s| s.content));

        let entry_url = resolve_entry_details_url(
            &alternate_links,
            extra.and_then(|x| x.comments.as_deref()),
            &item.id,
            download_url.as_deref(),
            raw_summary.as_deref(),
        )
        .as_deref()
        .and_then(crate::domain::sanitize_http_url);

        let size_bytes = attr_size.or_else(|| {
            enclosure_candidates
                .iter()
                .find_map(|(_, _, len)| len.filter(|&n| n > 0))
        });

        let guid = if !item.id.trim().is_empty() {
            item.id.trim().to_string()
        } else if let Some(ref dl) = download_url {
            dl.clone()
        } else if let Some(ref eu) = entry_url {
            eu.clone()
        } else {
            item_title.clone()
        };

        let published_at: Option<DateTime<Utc>> = item.published.or(item.updated).and_then(|zdt| {
            let ts = zdt.timestamp();
            DateTime::from_timestamp(ts.as_second(), ts.subsec_nanosecond().max(0) as u32)
        });

        let summary = raw_summary
            .as_deref()
            .map(format_summary_text)
            .filter(|s| !s.is_empty());

        entries.push(NewEntry {
            guid,
            title: item_title,
            entry_url,
            download_url,
            payload_kind,
            size_bytes,
            seeders,
            peers,
            category,
            infohash,
            summary,
            published_at,
        });
    }

    Ok(ParsedFeed {
        title,
        site_url,
        entries,
    })
}

fn resolve_download_payload(
    attr_magnet: Option<String>,
    infohash: Option<&str>,
    title: &str,
    enclosures: &[(String, Option<String>, Option<i64>)],
    links: &[&feed_rs::model::Link],
    raw_link: Option<&str>,
) -> (Option<String>, PayloadKind) {
    // 1. Explicit magnet attribute or magnet link anywhere
    if let Some(m) = attr_magnet {
        return (Some(m), PayloadKind::Magnet);
    }
    for (u, _, _) in enclosures {
        if u.starts_with("magnet:") {
            return (Some(u.clone()), PayloadKind::Magnet);
        }
    }
    for l in links {
        if l.href.starts_with("magnet:") {
            return (Some(l.href.clone()), PayloadKind::Magnet);
        }
    }
    if let Some(rl) = raw_link
        && rl.starts_with("magnet:")
    {
        return (Some(rl.to_string()), PayloadKind::Magnet);
    }

    // 2. NZB / Torrent enclosures
    for (u, mime, _) in enclosures {
        if let Some(kind) = classify_media_url_or_mime(u, mime.as_deref()) {
            return (Some(u.clone()), kind);
        }
    }

    // 3. Direct NZB / Torrent links in <link>
    for l in links {
        if let Some(kind) = classify_media_url_or_mime(&l.href, l.media_type.as_deref()) {
            return (Some(l.href.clone()), kind);
        }
    }
    if let Some(rl) = raw_link
        && let Some(kind) = classify_media_url_or_mime(rl, None)
    {
        return (Some(rl.to_string()), kind);
    }

    // 4. Non-empty enclosure even with generic mime type
    if let Some((u, _, _)) = enclosures.first()
        && !u.trim().is_empty()
    {
        return (Some(u.clone()), PayloadKind::Link);
    }

    // 5. Synthesize magnet link if Torznab provided a valid infohash without magneturl/enclosure
    if let Some(hash) = infohash
        && is_valid_btih(hash)
    {
        let encoded_dn: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
        let magnet = format!("magnet:?xt=urn:btih:{hash}&dn={encoded_dn}");
        return (Some(magnet), PayloadKind::Magnet);
    }

    // 6. Fallback to primary <link>
    if let Some(first) = links.first() {
        return (Some(first.href.clone()), PayloadKind::Link);
    }
    if let Some(rl) = raw_link.filter(|s| !s.is_empty()) {
        return (Some(rl.to_string()), PayloadKind::Link);
    }

    (None, PayloadKind::Link)
}

fn classify_media_url_or_mime(url: &str, mime: Option<&str>) -> Option<PayloadKind> {
    if url.starts_with("magnet:") {
        return Some(PayloadKind::Magnet);
    }
    let mime_lower = mime.unwrap_or("").to_ascii_lowercase();
    if mime_lower.contains("x-nzb") || mime_lower.contains("nzb") {
        return Some(PayloadKind::Nzb);
    }
    if mime_lower.contains("bittorrent") {
        return Some(PayloadKind::Torrent);
    }

    let lower = url.to_ascii_lowercase();
    let path_part = lower.split('?').next().unwrap_or(&lower);
    if path_part.ends_with(".nzb")
        || lower.contains("t=get&")
        || lower.contains("&t=get")
        || lower.contains("/getnzb/")
    {
        return Some(PayloadKind::Nzb);
    }
    if path_part.ends_with(".torrent") || lower.contains("download.php?") {
        return Some(PayloadKind::Torrent);
    }
    None
}

fn resolve_entry_details_url(
    links: &[&feed_rs::model::Link],
    comments_url: Option<&str>,
    item_id: &str,
    download_url: Option<&str>,
    raw_summary: Option<&str>,
) -> Option<String> {
    // Prefer an HTTP(S) alternate link that is distinct from a binary/magnet download link
    for l in links {
        if (l.href.starts_with("http://") || l.href.starts_with("https://"))
            && Some(l.href.as_str()) != download_url
            && classify_media_url_or_mime(&l.href, l.media_type.as_deref()).is_none()
        {
            return Some(l.href.clone());
        }
    }

    // Torznab / Newznab / Knaben feeds frequently place the human details URL in <comments>
    if let Some(c) = comments_url {
        let trimmed = c.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return Some(trimmed.to_string());
        }
    }

    // Or <guid isPermaLink="true">https://indexer/details/...</guid>
    let id_trimmed = item_id.trim();
    if (id_trimmed.starts_with("http://") || id_trimmed.starts_with("https://"))
        && Some(id_trimmed) != download_url
        && classify_media_url_or_mime(id_trimmed, None).is_none()
    {
        return Some(id_trimmed.to_string());
    }

    // Fallback: extract first non-media HTTP(S) link embedded in description/summary HTML
    if let Some(summary) = raw_summary
        && let Some(found) = extract_first_web_url(summary, download_url)
    {
        return Some(found);
    }

    // Finally, if download_url itself is a regular web page link, allow opening it
    if let Some(dl) = download_url
        && (dl.starts_with("http://") || dl.starts_with("https://"))
        && classify_media_url_or_mime(dl, None).is_none()
    {
        return Some(dl.to_string());
    }

    None
}

pub(crate) fn extract_first_web_url(raw: &str, download_url: Option<&str>) -> Option<String> {
    let re = regex::Regex::new(r#"https?://[^\s"'<>()]+[^\s"'<>().,;:]"#).ok()?;
    for m in re.find_iter(raw) {
        let candidate = m.as_str();
        if Some(candidate) != download_url && classify_media_url_or_mime(candidate, None).is_none()
        {
            return Some(candidate.to_string());
        }
    }
    None
}

fn is_valid_btih(hash: &str) -> bool {
    let h = hash.trim();
    (h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()))
        || (h.len() == 32 && h.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn match_item_extras<'a>(
    item: &feed_rs::model::Entry,
    idx: usize,
    extras: &'a [XmlItemExtras],
) -> Option<&'a XmlItemExtras> {
    if let Some(exact) = extras.get(idx) {
        if exact.guid.as_deref() == Some(item.id.as_str()) {
            return Some(exact);
        }
        if let Some(ref t) = item.title
            && exact.title.as_deref() == Some(t.content.trim())
        {
            return Some(exact);
        }
    }
    if !item.id.is_empty()
        && let Some(found) = extras
            .iter()
            .find(|x| x.guid.as_deref() == Some(item.id.as_str()))
    {
        return Some(found);
    }
    extras.get(idx)
}

fn extract_xml_item_extras(bytes: &[u8]) -> Vec<XmlItemExtras> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);

    let mut buf = Vec::new();
    let mut items = Vec::new();
    let mut current: Option<XmlItemExtras> = None;
    let mut active_tag: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let local = local_tag_name(e.name().as_ref());
                if local == "item" || local == "entry" {
                    current = Some(XmlItemExtras::default());
                    active_tag = None;
                } else if let Some(ref mut cur) = current {
                    match local.as_str() {
                        "guid" | "id" | "title" | "comments" | "link" => {
                            if local == "link" {
                                capture_link_or_enclosure_attrs(e, cur, false);
                            }
                            active_tag = Some(local);
                        }
                        "enclosure" => {
                            capture_link_or_enclosure_attrs(e, cur, true);
                        }
                        "attr" => {
                            capture_znab_attr(e, cur);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if let Some(ref mut cur) = current {
                    let local = local_tag_name(e.name().as_ref());
                    match local.as_str() {
                        "enclosure" => capture_link_or_enclosure_attrs(e, cur, true),
                        "link" => capture_link_or_enclosure_attrs(e, cur, false),
                        "attr" => capture_znab_attr(e, cur),
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(ref t)) => {
                if let (Some(cur), Some(tag)) = (current.as_mut(), active_tag.as_deref()) {
                    let text = t.xml_content(XmlVersion::Implicit1_0);
                    let val = text.trim();
                    if !val.is_empty() {
                        match tag {
                            "guid" | "id" => cur.guid = Some(val.to_string()),
                            "title" => cur.title = Some(val.to_string()),
                            "comments" => cur.comments = Some(val.to_string()),
                            "link" if cur.link.is_none() => cur.link = Some(val.to_string()),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::CData(ref c)) => {
                if let (Some(cur), Some(tag)) = (current.as_mut(), active_tag.as_deref()) {
                    let val = c.as_ref().trim();
                    if !val.is_empty() {
                        match tag {
                            "guid" | "id" => cur.guid = Some(val.to_string()),
                            "title" => cur.title = Some(val.to_string()),
                            "comments" => cur.comments = Some(val.to_string()),
                            "link" if cur.link.is_none() => cur.link = Some(val.to_string()),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let local = local_tag_name(e.name().as_ref());
                if local == "item" || local == "entry" {
                    if let Some(done) = current.take() {
                        items.push(done);
                    }
                    active_tag = None;
                } else if active_tag.as_deref() == Some(local.as_str()) {
                    active_tag = None;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    items
}

fn local_tag_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_ascii_lowercase()
}

fn capture_znab_attr(e: &BytesStart<'_>, cur: &mut XmlItemExtras) {
    let mut name: Option<String> = None;
    let mut value: Option<String> = None;
    for attr in e.attributes().flatten() {
        let key = local_tag_name(attr.key.as_ref());
        if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
            match key.as_str() {
                "name" => name = Some(val.trim().to_ascii_lowercase()),
                "value" => value = Some(val.into_owned()),
                _ => {}
            }
        }
    }
    if let (Some(k), Some(v)) = (name, value)
        && !k.is_empty()
    {
        cur.attrs.insert(k, v);
    }
}

fn capture_link_or_enclosure_attrs(
    e: &BytesStart<'_>,
    cur: &mut XmlItemExtras,
    is_enclosure: bool,
) {
    let mut url_val: Option<String> = None;
    let mut rel_val: Option<String> = None;
    let mut type_val: Option<String> = None;
    let mut len_val: Option<i64> = None;

    for attr in e.attributes().flatten() {
        let key = local_tag_name(attr.key.as_ref());
        if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
            match key.as_str() {
                "url" | "href" => url_val = Some(val.trim().to_string()),
                "rel" => rel_val = Some(val.trim().to_ascii_lowercase()),
                "type" => type_val = Some(val.trim().to_string()),
                "length" => len_val = val.trim().parse::<i64>().ok(),
                _ => {}
            }
        }
    }

    if is_enclosure || rel_val.as_deref() == Some("enclosure") {
        if let Some(u) = url_val.filter(|s| !s.is_empty()) {
            cur.enclosure_url = Some(u);
            cur.enclosure_type = type_val;
            cur.enclosure_length = len_val;
        }
    } else if cur.link.is_none()
        && let Some(u) = url_val.filter(|s| !s.is_empty())
    {
        cur.link = Some(u);
    }
}

fn format_summary_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(4096));
    let mut tag_buf = String::new();
    let mut in_tag = false;
    let mut prev_space = false;
    let mut consecutive_newlines = 0u8;

    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag_buf.clear();
            }
            '>' => {
                in_tag = false;
                let tag = tag_buf
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches('/')
                    .to_ascii_lowercase();
                let is_block_break = matches!(
                    tag.as_str(),
                    "br" | "p"
                        | "/p"
                        | "div"
                        | "/div"
                        | "li"
                        | "/li"
                        | "tr"
                        | "/tr"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                );
                if is_block_break {
                    if !out.is_empty() && consecutive_newlines < 2 {
                        if out.ends_with(' ') {
                            out.pop();
                        }
                        out.push('\n');
                        consecutive_newlines += 1;
                        prev_space = true;
                    }
                } else if !prev_space && !out.is_empty() {
                    out.push(' ');
                    prev_space = true;
                }
            }
            c if in_tag => {
                if tag_buf.len() < 32 {
                    tag_buf.push(c);
                }
            }
            '\n' | '\r' => {
                if !out.is_empty() && consecutive_newlines < 2 {
                    if out.ends_with(' ') {
                        out.pop();
                    }
                    out.push('\n');
                    consecutive_newlines += 1;
                    prev_space = true;
                }
            }
            c => {
                if c.is_whitespace() {
                    if !prev_space && !out.is_empty() {
                        out.push(' ');
                        prev_space = true;
                    }
                } else {
                    out.push(c);
                    prev_space = false;
                    consecutive_newlines = 0;
                }
            }
        }
        if out.len() >= 16_000 {
            out.push('…');
            break;
        }
    }
    out.trim().to_string()
}
