use std::borrow::Cow;
use std::sync::OnceLock;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use quick_xml::escape::{resolve_html5_entity, resolve_xml_entity};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use thiserror::Error;

use crate::sanitize::{SanitizedHtml, truncate_utf8};
use crate::types::{EntryContent, HttpUrl, ParsedFeed, PayloadKind, PayloadUrl, Summary};

/// Error returned when a byte slice cannot be parsed as a supported RSS, Atom, or RDF feed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("XML parse error: {0}")]
    Xml(String),
    #[error("unsupported root XML element <{0}>")]
    UnsupportedRoot(String),
    #[error("empty or unrecognized RSS/Atom feed")]
    EmptyFeed,
    #[error("truncated XML feed: unclosed element")]
    Truncated,
}

#[derive(Debug, Clone)]
struct RawLink {
    href: String,
    is_enclosure: bool,
    is_self: bool,
    media_type: Option<String>,
    length: Option<i64>,
}

#[derive(Debug, Default)]
struct RawItem {
    guid: Option<String>,
    title: Option<String>,
    comments: Option<String>,
    category: Option<String>,
    znab_category: Option<String>,
    znab_category_id: Option<String>,
    description: Option<String>,
    content: Option<String>,
    published: Option<String>,
    updated: Option<String>,
    direct_size: Option<i64>,
    attr_size: Option<i64>,
    attr_magnet: Option<String>,
    infohash: Option<String>,
    seeders: Option<i32>,
    peers: Option<i32>,
    leechers: Option<i32>,
    links: Vec<RawLink>,
}

#[derive(Default)]
struct FeedXmlParser {
    stack: Vec<String>,
    seen_root: bool,
    feed_title: Option<String>,
    entries: Vec<EntryContent>,
    current_item: Option<(usize, RawItem)>,
    capture_depth: Option<usize>,
    text_buf: String,
}

/// Single-pass streaming XML parser for RSS 1.0/2.0, Atom 1.0, Torznab, Newznab, and Knaben feeds.
pub fn parse_feed_bytes(bytes: &[u8]) -> Result<ParsedFeed, ParseError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);

    let mut buf = Vec::new();
    let mut state = FeedXmlParser {
        stack: Vec::with_capacity(8),
        ..Default::default()
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => state.open_tag(e, false)?,
            Ok(Event::Empty(ref e)) => {
                state.open_tag(e, true)?;
                state.stack.pop();
            }
            Ok(Event::Text(ref t)) if state.is_capturing() => {
                state
                    .text_buf
                    .push_str(&t.xml_content(XmlVersion::Implicit1_0));
            }
            Ok(Event::CData(ref c)) if state.is_capturing() => {
                state.text_buf.push_str(c.as_ref());
            }
            Ok(Event::GeneralRef(ref r)) if state.is_capturing() => {
                decode_general_ref(r, &mut state.text_buf);
            }
            Ok(Event::End(_)) => state.close_tag(),
            Ok(Event::Eof) => break,
            Err(err) => return Err(ParseError::Xml(err.to_string())),
            _ => {}
        }
        buf.clear();
    }

    state.finish()
}

impl FeedXmlParser {
    fn is_capturing(&self) -> bool {
        self.capture_depth == Some(self.stack.len())
    }

    fn begin_capture(&mut self) {
        self.capture_depth = Some(self.stack.len());
        self.text_buf.clear();
    }

    fn open_tag(&mut self, e: &BytesStart<'_>, is_empty: bool) -> Result<(), ParseError> {
        let local = local_name(e.name().as_ref());
        if !self.seen_root {
            self.seen_root = true;
            if !matches!(local.as_str(), "rss" | "feed" | "rdf") {
                return Err(ParseError::UnsupportedRoot(local));
            }
        }
        self.stack.push(local);
        let depth = self.stack.len();
        let tag = self.stack[depth - 1].as_str();

        if let Some((item_depth, item)) = self.current_item.as_mut() {
            let is_direct_child = depth == *item_depth + 1;
            let mut should_capture = false;
            match tag {
                "enclosure" => {
                    if let Some(enc) = parse_link_attrs(e, true) {
                        item.links.push(enc);
                    }
                }
                "attr" => capture_znab_attr(e, item),
                "content" => {
                    if let Some(enc) = parse_link_attrs(e, true) {
                        item.links.push(enc);
                    } else if is_direct_child && !is_empty {
                        should_capture = true;
                    }
                }
                "link" if is_direct_child => {
                    if let Some(link) = parse_link_attrs(e, false) {
                        if !link.is_self {
                            item.links.push(link);
                        }
                    } else if !is_empty {
                        should_capture = true;
                    }
                }
                "category" if is_direct_child => {
                    if let Some(cat) = parse_category_attr(e) {
                        if item.category.is_none() {
                            item.category = Some(cat);
                        }
                    } else if !is_empty {
                        should_capture = true;
                    }
                }
                "guid" | "id" | "title" | "comments" | "description" | "summary" | "encoded"
                | "pubdate" | "published" | "updated" | "date" | "size"
                    if is_direct_child && !is_empty =>
                {
                    should_capture = true;
                }
                _ => {}
            }
            if should_capture {
                self.begin_capture();
            }
            return Ok(());
        }

        if is_item_path(&self.stack) {
            if !is_empty {
                self.current_item = Some((depth, RawItem::default()));
            }
            return Ok(());
        }

        if is_feed_header_field(&self.stack)
            && tag == "title"
            && !is_empty
            && self.feed_title.is_none()
        {
            self.begin_capture();
        }
        Ok(())
    }

    fn close_tag(&mut self) {
        let depth = self.stack.len();
        if self.capture_depth == Some(depth) {
            let val = self.text_buf.trim();
            if !val.is_empty()
                && let Some(tag) = self.stack.last().map(String::as_str)
            {
                if let Some((_, ref mut item)) = self.current_item {
                    commit_item_text(item, tag, val);
                } else if tag == "title" && self.feed_title.is_none() {
                    let decoded = decode_html_entities(val);
                    let decoded = decoded.trim();
                    if !decoded.is_empty() {
                        self.feed_title = Some(decoded.to_string());
                    }
                }
            }
            self.capture_depth = None;
            self.text_buf.clear();
        }

        if self.current_item.as_ref().is_some_and(|(d, _)| *d == depth)
            && let Some((_, item)) = self.current_item.take()
        {
            self.entries.push(item.into_entry_content());
        }

        self.stack.pop();
    }

    fn finish(self) -> Result<ParsedFeed, ParseError> {
        if !self.seen_root {
            return Err(ParseError::EmptyFeed);
        }
        if !self.stack.is_empty() {
            return Err(ParseError::Truncated);
        }
        Ok(ParsedFeed {
            title: self.feed_title,
            entries: self.entries,
        })
    }
}

fn is_feed_header_field(stack: &[String]) -> bool {
    match stack {
        [root, chan, _] => (root == "rss" || root == "rdf") && chan == "channel",
        [root, _] => root == "feed",
        _ => false,
    }
}

fn is_item_path(stack: &[String]) -> bool {
    match stack {
        [root, chan, tag] => (root == "rss" || root == "rdf") && chan == "channel" && tag == "item",
        [root, tag] => (root == "rdf" && tag == "item") || (root == "feed" && tag == "entry"),
        _ => false,
    }
}

fn commit_item_text(item: &mut RawItem, tag: &str, val: &str) {
    match tag {
        "guid" | "id" => item.guid = Some(val.to_string()),
        "title" if item.title.is_none() => item.title = Some(val.to_string()),
        "comments" if item.comments.is_none() => item.comments = Some(val.to_string()),
        "link" => item.links.push(RawLink {
            href: val.to_string(),
            is_enclosure: false,
            is_self: false,
            media_type: None,
            length: None,
        }),
        "category" if item.category.is_none() => item.category = Some(val.to_string()),
        "description" | "summary" if item.description.is_none() => {
            item.description = Some(val.to_string());
        }
        "content" | "encoded" if item.content.is_none() => {
            item.content = Some(val.to_string());
        }
        "pubdate" | "published" | "date" if item.published.is_none() => {
            item.published = Some(val.to_string());
        }
        "updated" if item.updated.is_none() => item.updated = Some(val.to_string()),
        "size" if item.direct_size.is_none() => {
            item.direct_size = val.parse::<i64>().ok().filter(|&n| n > 0);
        }
        _ => {}
    }
}

impl RawItem {
    fn into_entry_content(self) -> EntryContent {
        let title = self
            .title
            .as_deref()
            .map(decode_html_entities)
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("(untitled release)")
            .to_string();

        let (raw_dl, raw_kind) = self.resolve_download_payload(&title);
        let download_url = raw_dl.as_deref().and_then(PayloadUrl::parse);
        let payload_kind = if download_url.is_some() {
            raw_kind
        } else {
            PayloadKind::Link
        };

        let raw_summary = self.content.as_deref().or(self.description.as_deref());
        let entry_url = self.resolve_entry_details_url(download_url.as_deref(), raw_summary);

        let size_bytes = self.attr_size.or(self.direct_size).or_else(|| {
            self.links
                .iter()
                .filter(|l| l.is_enclosure)
                .find_map(|l| l.length)
        });

        let published_at = self
            .published
            .as_deref()
            .and_then(parse_feed_datetime)
            .or_else(|| self.updated.as_deref().and_then(parse_feed_datetime));

        let summary = raw_summary.and_then(parse_summary);

        let guid = self
            .guid
            .filter(|s| !s.is_empty())
            .or_else(|| download_url.as_ref().map(|u| u.as_str().to_string()))
            .or_else(|| entry_url.as_ref().map(|u| u.as_str().to_string()))
            .unwrap_or_else(|| title.clone());

        EntryContent {
            guid,
            title,
            entry_url,
            download_url,
            payload_kind,
            size_bytes,
            seeders: self.seeders,
            peers: self.peers.or(self.leechers),
            category: self
                .category
                .or(self.znab_category)
                .or(self.znab_category_id),
            infohash: self.infohash,
            summary,
            published_at,
        }
    }

    fn resolve_download_payload(&self, title: &str) -> (Option<String>, PayloadKind) {
        let enclosures = || self.links.iter().filter(|l| l.is_enclosure);
        let alternates = || self.links.iter().filter(|l| !l.is_enclosure);

        // 1. Explicit magnet attribute or magnet URI anywhere
        if let Some(m) = self
            .attr_magnet
            .as_deref()
            .or_else(|| {
                enclosures()
                    .chain(alternates())
                    .map(|l| l.href.as_str())
                    .find(|u| u.starts_with("magnet:"))
            })
            .or_else(|| self.guid.as_deref().filter(|g| g.starts_with("magnet:")))
        {
            return (Some(m.to_string()), PayloadKind::Magnet);
        }

        // 2. NZB / Torrent enclosures, then direct NZB / Torrent <link>s
        if let Some((url, kind)) = enclosures()
            .chain(alternates())
            .find_map(|l| classify_media(&l.href, l.media_type.as_deref()).map(|k| (&l.href, k)))
        {
            return (Some(url.clone()), kind);
        }

        // 3. Non-empty generic enclosure
        if let Some(enc) = enclosures().next() {
            return (Some(enc.href.clone()), PayloadKind::Link);
        }

        // 4. Synthesize magnet link from valid BTIH infohash
        if let Some(hash) = self.infohash.as_deref().filter(|h| is_valid_btih(h)) {
            let dn: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
            return (
                Some(format!("magnet:?xt=urn:btih:{hash}&dn={dn}")),
                PayloadKind::Magnet,
            );
        }

        // 5. Fallback to primary alternate <link>
        if let Some(first) = alternates().next() {
            return (Some(first.href.clone()), PayloadKind::Link);
        }

        (None, PayloadKind::Link)
    }

    fn resolve_entry_details_url(
        &self,
        download_url: Option<&str>,
        raw_summary: Option<&str>,
    ) -> Option<HttpUrl> {
        let is_distinct_web_url = |u: &str, mime: Option<&str>| {
            Some(u) != download_url && classify_media(u, mime).is_none()
        };

        self.links
            .iter()
            .filter(|l| !l.is_enclosure && is_distinct_web_url(&l.href, l.media_type.as_deref()))
            .find_map(|l| HttpUrl::parse(&l.href))
            .or_else(|| self.comments.as_deref().and_then(HttpUrl::parse))
            .or_else(|| {
                self.guid
                    .as_deref()
                    .filter(|g| is_distinct_web_url(g, None))
                    .and_then(HttpUrl::parse)
            })
            .or_else(|| {
                raw_summary
                    .and_then(|s| extract_first_web_url(s, download_url))
                    .and_then(|u| HttpUrl::parse(&u))
            })
            .or_else(|| {
                download_url
                    .filter(|dl| classify_media(dl, None).is_none())
                    .and_then(HttpUrl::parse)
            })
    }
}

fn classify_media(url: &str, mime: Option<&str>) -> Option<PayloadKind> {
    if url.starts_with("magnet:") {
        return Some(PayloadKind::Magnet);
    }
    if let Some(m) = mime {
        if m.eq_ignore_ascii_case("application/x-nzb") || m.to_ascii_lowercase().contains("nzb") {
            return Some(PayloadKind::Nzb);
        }
        if m.to_ascii_lowercase().contains("bittorrent") {
            return Some(PayloadKind::Torrent);
        }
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

fn extract_first_web_url(raw: &str, download_url: Option<&str>) -> Option<String> {
    static WEB_URL_RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = WEB_URL_RE.get_or_init(|| {
        regex::Regex::new(r#"https?://[^\s"'<>()]+[^\s"'<>().,;:]"#).expect("valid web URL regex")
    });
    re.find_iter(raw)
        .map(|m| m.as_str())
        .find(|&u| Some(u) != download_url && classify_media(u, None).is_none())
        .map(str::to_string)
}

fn parse_feed_datetime(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(s)
        .or_else(|_| DateTime::parse_from_rfc2822(s))
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            s.strip_suffix(" UTC")
                .and_then(|base| DateTime::parse_from_rfc2822(&format!("{base} +0000")).ok())
                .map(|dt| dt.with_timezone(&Utc))
        })
        .or_else(|| {
            [
                "%Y-%m-%d %H:%M:%S",
                "%Y-%m-%dT%H:%M:%S",
                "%a, %d %b %Y %H:%M:%S",
            ]
            .into_iter()
            .find_map(|fmt| NaiveDateTime::parse_from_str(s, fmt).ok())
            .map(|ndt| ndt.and_utc())
        })
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|ndt| ndt.and_utc())
        })
}

fn is_valid_btih(hash: &str) -> bool {
    let h = hash.trim();
    (h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()))
        || (h.len() == 32 && h.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn local_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_ascii_lowercase()
}

fn read_attrs<F: FnMut(&str, &str)>(e: &BytesStart<'_>, mut f: F) {
    for attr in e.attributes().flatten() {
        let key = local_name(attr.key.as_ref());
        if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                f(&key, trimmed);
            }
        }
    }
}

fn capture_znab_attr(e: &BytesStart<'_>, item: &mut RawItem) {
    let (mut name, mut val) = (None, None);
    read_attrs(e, |k, v| match k {
        "name" => name = Some(v.to_ascii_lowercase()),
        "value" => val = Some(v.to_string()),
        _ => {}
    });
    let (Some(k), Some(v)) = (name, val) else {
        return;
    };
    match k.as_str() {
        "magneturl" if v.starts_with("magnet:") => item.attr_magnet = Some(v),
        "infohash" => item.infohash = Some(v),
        "size" => item.attr_size = v.parse::<i64>().ok().filter(|&n| n > 0),
        "seeders" => item.seeders = v.parse::<i32>().ok(),
        "peers" => item.peers = v.parse::<i32>().ok(),
        "leechers" => item.leechers = v.parse::<i32>().ok(),
        "category_name" => item.znab_category = Some(v),
        "category" => item.znab_category_id = Some(v),
        _ => {}
    }
}

fn parse_category_attr(e: &BytesStart<'_>) -> Option<String> {
    let (mut label, mut term) = (None, None);
    read_attrs(e, |k, v| match k {
        "label" => label = Some(v.to_string()),
        "term" => term = Some(v.to_string()),
        _ => {}
    });
    label.or(term)
}

fn parse_link_attrs(e: &BytesStart<'_>, force_enclosure: bool) -> Option<RawLink> {
    let (mut href, mut rel, mut media_type, mut length) = (None, None, None, None);
    read_attrs(e, |k, v| match k {
        "url" | "href" => href = Some(v.to_string()),
        "rel" => rel = Some(v.to_ascii_lowercase()),
        "type" => media_type = Some(v.to_string()),
        "length" | "filesize" => length = v.parse::<i64>().ok().filter(|&n| n > 0),
        _ => {}
    });
    Some(RawLink {
        href: href?,
        is_enclosure: force_enclosure || rel.as_deref() == Some("enclosure"),
        is_self: rel.as_deref() == Some("self"),
        media_type,
        length,
    })
}

fn decode_general_ref(r: &BytesRef<'_>, out: &mut String) {
    if let Ok(Some(ch)) = r.resolve_char_ref() {
        out.push(ch);
    } else if let Some(s) =
        resolve_xml_entity(r.as_ref()).or_else(|| resolve_html5_entity(r.as_ref()))
    {
        out.push_str(s);
    } else {
        out.push('&');
        out.push_str(r.as_ref());
        out.push(';');
    }
}

/// Decodes HTML5 named entities and numeric character references in plain-text strings
/// (e.g. CDATA or double-escaped XML text), leaving bare `&` and unknown `&foo;` untouched.
fn decode_html_entities(input: &str) -> Cow<'_, str> {
    const MAX_ENTITY_LEN: usize = 32;

    if !input.contains('&') {
        return Cow::Borrowed(input);
    }

    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];

        if let Some(semi_idx) = after_amp
            .as_bytes()
            .iter()
            .take(MAX_ENTITY_LEN + 1)
            .position(|&b| b == b';')
        {
            let candidate = &after_amp[..semi_idx];
            if let Some(decoded) = resolve_entity_ref(candidate) {
                out.push_str(&decoded);
                rest = &after_amp[semi_idx + 1..];
                continue;
            }
        }

        out.push('&');
        rest = after_amp;
    }

    out.push_str(rest);
    Cow::Owned(out)
}

fn resolve_entity_ref(entity: &str) -> Option<Cow<'static, str>> {
    if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        if code == 0 {
            return None;
        }
        return char::from_u32(code).map(|c| Cow::Owned(c.to_string()));
    }

    resolve_xml_entity(entity)
        .or_else(|| resolve_html5_entity(entity))
        .map(Cow::Borrowed)
}

fn parse_summary(raw: &str) -> Option<Summary> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('<') {
        SanitizedHtml::from_raw(trimmed).map(Summary::Html)
    } else {
        let bounded = truncate_utf8(trimmed, SanitizedHtml::DEFAULT_MAX_INPUT_BYTES);
        let decoded = decode_html_entities(bounded);
        let decoded = decoded.trim();
        if decoded.is_empty() {
            return None;
        }
        if decoded.contains('<') {
            SanitizedHtml::from_raw(decoded).map(Summary::Html)
        } else {
            Some(Summary::PlainText(decoded.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::empty("", None)]
    #[case::whitespace("  \n\t ", None)]
    #[case::plain_text("Line 1\nLine 2", Some(("plaintext", "Line 1\nLine 2")))]
    #[case::html("<p>Hello <b>world</b></p>", Some(("html", "<p>Hello <b>world</b></p>")))]
    #[case::script_only("<script>alert(1)</script>", None)]
    fn parse_summary_classifies_plain_text_and_html(
        #[case] raw: &str,
        #[case] expected: Option<(&str, &str)>,
    ) {
        let got = parse_summary(raw);
        assert_eq!(got.as_ref().map(|s| (s.kind_str(), s.as_str())), expected);
    }

    #[rstest]
    #[case::rfc3339_utc("2026-12-28T12:00:00Z", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::rfc3339_plus_offset("2026-12-28T14:00:00+02:00", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::rfc3339_minus_offset("2026-12-28T07:00:00-05:00", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::rfc2822_offset("Mon, 28 Dec 2026 12:00:00 +0000", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::rfc2822_gmt("Mon, 28 Dec 2026 12:00:00 GMT", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::rfc2822_utc_suffix("Mon, 28 Dec 2026 12:00:00 UTC", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::naive_sql("2026-12-28 12:00:00", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::naive_iso("2026-12-28T12:00:00", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::naive_rfc2822("Mon, 28 Dec 2026 12:00:00", Some((2026, 12, 28, 12, 0, 0)))]
    #[case::date_only_trimmed("  2026-12-28  ", Some((2026, 12, 28, 0, 0, 0)))]
    #[case::empty("", None)]
    #[case::whitespace("   ", None)]
    #[case::garbage("not-a-date", None)]
    #[case::invalid_calendar("2026-99-99", None)]
    fn parses_various_feed_datetime_formats(
        #[case] raw: &str,
        #[case] expected: Option<(i32, u32, u32, u32, u32, u32)>,
    ) {
        let expected_dt = expected
            .map(|(y, m, d, hh, mm, ss)| Utc.with_ymd_and_hms(y, m, d, hh, mm, ss).unwrap());
        assert_eq!(parse_feed_datetime(raw), expected_dt);
    }

    #[rstest]
    #[case::magnet_no_mime(
        "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        None,
        Some(PayloadKind::Magnet)
    )]
    #[case::magnet_overrides_torrent_mime(
        "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        Some("application/x-bittorrent"),
        Some(PayloadKind::Magnet)
    )]
    #[case::nzb_mime(
        "https://indexer.example/download/42",
        Some("application/x-nzb"),
        Some(PayloadKind::Nzb)
    )]
    #[case::nzb_mime_uppercase(
        "https://indexer.example/download/42",
        Some("APPLICATION/NZB+XML"),
        Some(PayloadKind::Nzb)
    )]
    #[case::torrent_mime(
        "https://tracker.example/file/42",
        Some("application/x-bittorrent"),
        Some(PayloadKind::Torrent)
    )]
    #[case::nzb_ext_with_query(
        "https://indexer.example/files/release.NZB?apikey=secret",
        None,
        Some(PayloadKind::Nzb)
    )]
    #[case::newznab_t_get_start(
        "https://indexer.example/api?t=get&id=12345",
        None,
        Some(PayloadKind::Nzb)
    )]
    #[case::newznab_t_get_middle(
        "https://indexer.example/api?apikey=abc&t=get&id=12345",
        None,
        Some(PayloadKind::Nzb)
    )]
    #[case::getnzb_path(
        "https://indexer.example/getnzb/abc123?i=1&r=key",
        None,
        Some(PayloadKind::Nzb)
    )]
    #[case::torrent_ext_with_query(
        "https://tracker.example/files/release.TORRENT?passkey=abc",
        None,
        Some(PayloadKind::Torrent)
    )]
    #[case::download_php_query(
        "https://tracker.example/download.php?id=99&passkey=abc",
        None,
        Some(PayloadKind::Torrent)
    )]
    #[case::html_page("https://example.org/details/release-1", Some("text/html"), None)]
    #[case::plain_web_url("https://example.org/blog/post", None, None)]
    fn classifies_media_urls_and_mime_types(
        #[case] url: &str,
        #[case] mime: Option<&str>,
        #[case] expected: Option<PayloadKind>,
    ) {
        assert_eq!(classify_media(url, mime), expected);
    }

    #[rstest]
    #[case::hex_lower("0123456789abcdef0123456789abcdef01234567", true)]
    #[case::hex_upper("ABCDEF0123456789ABCDEF0123456789ABCDEF01", true)]
    #[case::hex_trimmed("  0123456789abcdef0123456789abcdef01234567  ", true)]
    #[case::base32("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", true)]
    #[case::empty("", false)]
    #[case::too_short("1234", false)]
    #[case::len_39("0123456789abcdef0123456789abcdef0123456", false)]
    #[case::len_41("0123456789abcdef0123456789abcdef012345678", false)]
    #[case::non_hex_40("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", false)]
    #[case::punctuation_32("ABCDEFGHIJKLMNOPQRSTUVWXYZ23456!", false)]
    fn validates_btih_infohashes(#[case] hash: &str, #[case] expected: bool) {
        assert_eq!(is_valid_btih(hash), expected);
    }

    #[rstest]
    #[case::skips_media_urls(
        r#"<p>Torrent: https://tracker.example/dl/1.torrent
            Download: https://indexer.example/getnzb/abc
            Details: <a href="https://details.example/item/42">here</a>.</p>"#,
        None,
        Some("https://details.example/item/42")
    )]
    #[case::skips_download_url_and_strips_trailing_punctuation(
        "Primary https://example.org/file.bin, mirror: (https://example.org/page/1).",
        Some("https://example.org/file.bin"),
        Some("https://example.org/page/1")
    )]
    #[case::only_media_returns_none(
        "https://example.org/a.nzb https://example.org/b.torrent",
        None,
        None
    )]
    fn extracts_first_non_media_web_url_from_summary(
        #[case] raw: &str,
        #[case] download_url: Option<&str>,
        #[case] expected: Option<&str>,
    ) {
        assert_eq!(
            extract_first_web_url(raw, download_url).as_deref(),
            expected
        );
    }
}
