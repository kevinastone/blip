use std::sync::OnceLock;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::Serialize;

use crate::domain::{HttpUrl, NewEntry, PayloadKind, PayloadUrl, SanitizedHtml};

#[derive(Debug, Clone, Serialize)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<HttpUrl>,
    pub entries: Vec<NewEntry>,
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
    feed_site_url: Option<HttpUrl>,
    entries: Vec<NewEntry>,
    current_item: Option<(usize, RawItem)>,
    capture_depth: Option<usize>,
    text_buf: String,
}

/// Single-pass streaming XML parser for RSS 1.0/2.0, Atom 1.0, Torznab, Newznab, and Knaben feeds.
pub fn parse_feed_bytes(bytes: &[u8]) -> Result<ParsedFeed, String> {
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
            Err(err) => return Err(format!("XML parse error: {err}")),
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

    fn open_tag(&mut self, e: &BytesStart<'_>, is_empty: bool) -> Result<(), String> {
        let local = local_name(e.name().as_ref());
        if !self.seen_root {
            self.seen_root = true;
            if !matches!(local.as_str(), "rss" | "feed" | "rdf") {
                return Err(format!("unsupported root XML element <{local}>"));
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

        if is_feed_header_field(&self.stack) {
            match tag {
                "title" if !is_empty && self.feed_title.is_none() => self.begin_capture(),
                "link" if self.feed_site_url.is_none() => {
                    if let Some(link) = parse_link_attrs(e, false) {
                        if !link.is_self && !link.is_enclosure {
                            self.feed_site_url = HttpUrl::parse(&link.href);
                        }
                    } else if !is_empty {
                        self.begin_capture();
                    }
                }
                _ => {}
            }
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
                } else {
                    match tag {
                        "title" if self.feed_title.is_none() => {
                            self.feed_title = Some(val.to_string());
                        }
                        "link" if self.feed_site_url.is_none() => {
                            self.feed_site_url = HttpUrl::parse(val);
                        }
                        _ => {}
                    }
                }
            }
            self.capture_depth = None;
            self.text_buf.clear();
        }

        if self.current_item.as_ref().is_some_and(|(d, _)| *d == depth)
            && let Some((_, item)) = self.current_item.take()
        {
            self.entries.push(item.into_new_entry());
        }

        self.stack.pop();
    }

    fn finish(self) -> Result<ParsedFeed, String> {
        if !self.seen_root {
            return Err("empty or unrecognized RSS/Atom feed".to_string());
        }
        if !self.stack.is_empty() {
            return Err("truncated XML feed: unclosed element".to_string());
        }
        Ok(ParsedFeed {
            title: self.feed_title,
            site_url: self.feed_site_url,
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
    fn into_new_entry(self) -> NewEntry {
        let title = self
            .title
            .as_deref()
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

        let summary = raw_summary.and_then(SanitizedHtml::from_raw);

        let guid = self
            .guid
            .filter(|s| !s.is_empty())
            .or_else(|| download_url.as_ref().map(|u| u.as_str().to_string()))
            .or_else(|| entry_url.as_ref().map(|u| u.as_str().to_string()))
            .unwrap_or_else(|| title.clone());

        NewEntry {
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
    } else if let Some(s) = resolve_xml_entity(r.as_ref()) {
        out.push_str(s);
    } else if r.as_ref() == "nbsp" {
        out.push('\u{00A0}');
    } else {
        out.push('&');
        out.push_str(r.as_ref());
        out.push(';');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_knaben_cdata_and_escaped_description_links() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed">
          <channel>
            <title><![CDATA[Knaben Search & Releases]]></title>
            <link>https://knaben.org</link>
            <image><title>Should Not Overwrite Channel Title</title></image>
            <item>
              <title><![CDATA[Ubuntu 24.04 LTS [amd64]]]></title>
              <guid>knaben-3000000</guid>
              <pubDate>Mon, 28 Dec 2026 12:30:00 GMT</pubDate>
              <size>4294967296</size>
              <description>&lt;p&gt;Source: &lt;a href="https://rss.knaben.org//3000000"&gt;Listing&lt;/a&gt;&lt;/p&gt;</description>
              <enclosure url="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&amp;dn=Ubuntu" type="application/x-bittorrent" />
              <torznab:attr name="seeders" value="42" />
              <torznab:attr name="leechers" value="7" />
            </item>
          </channel>
        </rss>"#;

        let feed = parse_feed_bytes(xml).expect("parse knaben feed");
        assert_eq!(feed.title.as_deref(), Some("Knaben Search & Releases"));
        assert_eq!(feed.site_url.as_deref(), Some("https://knaben.org"));
        assert_eq!(feed.entries.len(), 1);

        let e = &feed.entries[0];
        assert_eq!(e.title, "Ubuntu 24.04 LTS [amd64]");
        assert_eq!(e.payload_kind, PayloadKind::Magnet);
        assert_eq!(
            e.download_url.as_deref(),
            Some("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Ubuntu")
        );
        assert_eq!(
            e.entry_url.as_deref(),
            Some("https://rss.knaben.org//3000000")
        );
        assert_eq!(e.size_bytes, Some(4_294_967_296));
        assert_eq!(e.seeders, Some(42));
        assert_eq!(e.peers, Some(7));
        assert!(e.published_at.is_some());
        assert!(
            e.summary
                .as_ref()
                .unwrap()
                .as_str()
                .contains(r#"href="https://rss.knaben.org//3000000""#)
        );
    }

    #[test]
    fn parses_atom_feed_with_enclosure_and_ignores_nested_author_tags() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom">
          <title>Debian Releases</title>
          <link rel="self" href="https://example.org/feed.atom" />
          <link rel="alternate" href="https://example.org/" />
          <entry>
            <author><name>Release Team</name><uri>https://example.org/team</uri></author>
            <id>tag:example.org,2026:debian-13</id>
            <title>Debian 13.1 &#x2014; Stable</title>
            <updated>2026-12-28T15:00:00Z</updated>
            <link rel="alternate" href="https://example.org/releases/13.1" />
            <link rel="enclosure" href="https://example.org/dl/debian-13.1.torrent" type="application/x-bittorrent" length="700000000" />
            <category term="linux" label="Linux ISOs" />
            <summary>Short summary</summary>
            <content type="html">&lt;p&gt;Full &lt;strong&gt;release notes&lt;/strong&gt;&lt;/p&gt;</content>
          </entry>
        </feed>"#;

        let feed = parse_feed_bytes(xml).expect("parse atom");
        assert_eq!(feed.title.as_deref(), Some("Debian Releases"));
        assert_eq!(feed.site_url.as_deref(), Some("https://example.org/"));
        assert_eq!(feed.entries.len(), 1);

        let e = &feed.entries[0];
        assert_eq!(e.guid, "tag:example.org,2026:debian-13");
        assert_eq!(e.title, "Debian 13.1 \u{2014} Stable");
        assert_eq!(e.payload_kind, PayloadKind::Torrent);
        assert_eq!(
            e.download_url.as_deref(),
            Some("https://example.org/dl/debian-13.1.torrent")
        );
        assert_eq!(
            e.entry_url.as_deref(),
            Some("https://example.org/releases/13.1")
        );
        assert_eq!(e.category.as_deref(), Some("Linux ISOs"));
        assert_eq!(e.size_bytes, Some(700_000_000));
        assert!(
            e.summary
                .as_ref()
                .unwrap()
                .as_str()
                .contains("<strong>release notes</strong>")
        );
    }

    #[test]
    fn synthesizes_magnet_from_infohash_and_handles_magnet_in_guid() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed">
          <channel>
            <title>Infohash &amp; Magnet GUID</title>
            <item>
              <title>From Infohash</title>
              <guid>hash-only-1</guid>
              <torznab:attr name="infohash" value="abcdef0123456789abcdef0123456789abcdef01" />
            </item>
            <item>
              <title>Magnet In Guid</title>
              <guid>magnet:?xt=urn:btih:1111222233334444555566667777888899990000</guid>
            </item>
          </channel>
        </rss>"#;

        let feed = parse_feed_bytes(xml).expect("parse infohash feed");
        assert_eq!(feed.entries.len(), 2);
        assert_eq!(feed.entries[0].payload_kind, PayloadKind::Magnet);
        assert!(
            feed.entries[0]
                .download_url
                .as_deref()
                .unwrap()
                .starts_with("magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01")
        );
        assert_eq!(feed.entries[1].payload_kind, PayloadKind::Magnet);
        assert_eq!(
            feed.entries[1].download_url.as_deref(),
            Some("magnet:?xt=urn:btih:1111222233334444555566667777888899990000")
        );
    }

    #[test]
    fn parses_rdf_rss1_sibling_items_and_media_group() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="http://purl.org/rss/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:media="http://search.yahoo.com/mrss/">
          <channel>
            <title>RDF Feed</title>
            <link>https://rdf.example.org</link>
          </channel>
          <item>
            <title>RDF Release</title>
            <link>https://rdf.example.org/item/1</link>
            <dc:date>2026-12-28</dc:date>
            <media:group>
              <media:content url="https://rdf.example.org/dl/1.nzb" type="application/x-nzb" fileSize="123456" />
            </media:group>
          </item>
        </rdf:RDF>"#;

        let feed = parse_feed_bytes(xml).expect("parse rdf");
        assert_eq!(feed.title.as_deref(), Some("RDF Feed"));
        assert_eq!(feed.entries.len(), 1);
        assert_eq!(feed.entries[0].payload_kind, PayloadKind::Nzb);
        assert_eq!(feed.entries[0].size_bytes, Some(123_456));
        assert_eq!(
            feed.entries[0].entry_url.as_deref(),
            Some("https://rdf.example.org/item/1")
        );
        assert!(feed.entries[0].published_at.is_some());
    }

    #[test]
    fn rejects_non_feed_html_and_malformed_xml() {
        assert!(parse_feed_bytes(b"<html><body>Not a feed</body></html>").is_err());
        assert!(parse_feed_bytes(b"<rss><channel><item><title>unclosed").is_err());
        assert!(parse_feed_bytes(b"").is_err());
    }

    #[test]
    fn parses_various_feed_datetime_formats() {
        assert!(parse_feed_datetime("2026-12-28T15:00:00Z").is_some());
        assert!(parse_feed_datetime("Mon, 28 Dec 2026 12:00:00 +0000").is_some());
        assert!(parse_feed_datetime("Mon, 28 Dec 2026 12:00:00 GMT").is_some());
        assert!(parse_feed_datetime("Mon, 28 Dec 2026 12:00:00 UTC").is_some());
        assert!(parse_feed_datetime("2026-12-28 12:00:00").is_some());
        assert!(parse_feed_datetime("2026-12-28").is_some());
        assert!(parse_feed_datetime("not-a-date").is_none());
    }
}
