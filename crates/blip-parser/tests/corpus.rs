use blip_parser::{EntryContent, ParseError, ParsedFeed, PayloadKind, parse_feed_bytes};
use chrono::{TimeZone, Utc};
use rstest::rstest;

fn wrap_rss(item_xml: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"
             xmlns:torznab="http://torznab.com/schemas/2015/feed"
             xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"
             xmlns:content="http://purl.org/rss/1.0/modules/content/"
             xmlns:dc="http://purl.org/dc/elements/1.1/"
             xmlns:media="http://search.yahoo.com/mrss/">
          <channel>
            <title>Test Feed</title>
            <link>https://feed.example.org</link>
            <item>{item_xml}</item>
          </channel>
        </rss>"#
    )
    .into_bytes()
}

fn parse_single_rss_item(item_xml: &str) -> EntryContent {
    let feed = parse_feed_bytes(&wrap_rss(item_xml)).expect("valid RSS feed");
    assert_eq!(feed.entries.len(), 1, "expected exactly one entry");
    feed.entries.into_iter().next().unwrap()
}

#[rstest]
#[case::torznab_magneturl_overrides_enclosure(
    r#"
        <title>Release A</title>
        <link>https://tracker.example/details/1</link>
        <enclosure url="https://tracker.example/dl/1.torrent" type="application/x-bittorrent" />
        <torznab:attr name="magneturl" value="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567" />
    "#,
    PayloadKind::Magnet,
    Some("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567")
)]
#[case::magnet_in_enclosure_overrides_torrent_enclosure(
    r#"
        <title>Release B</title>
        <enclosure url="https://tracker.example/dl/1.torrent" type="application/x-bittorrent" />
        <enclosure url="magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" type="application/x-bittorrent" />
    "#,
    PayloadKind::Magnet,
    Some("magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
)]
#[case::magnet_in_link_overrides_torrent_enclosure(
    r#"
        <title>Release C</title>
        <link>magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</link>
        <enclosure url="https://tracker.example/dl/1.torrent" type="application/x-bittorrent" />
    "#,
    PayloadKind::Magnet,
    Some("magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
)]
#[case::magnet_in_guid_overrides_torrent_enclosure(
    r#"
        <title>Release D</title>
        <guid>magnet:?xt=urn:btih:1111222233334444555566667777888899990000</guid>
        <enclosure url="https://tracker.example/dl/1.torrent" type="application/x-bittorrent" />
    "#,
    PayloadKind::Magnet,
    Some("magnet:?xt=urn:btih:1111222233334444555566667777888899990000")
)]
#[case::media_enclosure_beats_earlier_generic_enclosure(
    r#"
        <title>Release E</title>
        <enclosure url="https://cdn.example/cover.jpg" type="image/jpeg" length="50000" />
        <enclosure url="https://indexer.example/dl/release.nzb" type="application/x-nzb" length="999999" />
    "#,
    PayloadKind::Nzb,
    Some("https://indexer.example/dl/release.nzb")
)]
#[case::direct_media_link_beats_generic_enclosure(
    r#"
        <title>Release F</title>
        <link>https://tracker.example/download.php?id=77</link>
        <enclosure url="https://cdn.example/preview.png" type="image/png" />
    "#,
    PayloadKind::Torrent,
    Some("https://tracker.example/download.php?id=77")
)]
#[case::generic_enclosure_beats_infohash_synthesis(
    r#"
        <title>Release G</title>
        <enclosure url="https://cdn.example/archive.tar.xz" type="application/x-xz" />
        <torznab:attr name="infohash" value="abcdef0123456789abcdef0123456789abcdef01" />
    "#,
    PayloadKind::Link,
    Some("https://cdn.example/archive.tar.xz")
)]
#[case::synthesizes_magnet_from_hex_infohash(
    r#"
        <title>Ubuntu 26.04 LTS</title>
        <guid>hash-hex</guid>
        <torznab:attr name="infohash" value="abcdef0123456789abcdef0123456789abcdef01" />
    "#,
    PayloadKind::Magnet,
    Some("magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=Ubuntu+26.04+LTS")
)]
#[case::synthesizes_magnet_from_base32_infohash(
    r#"
        <title>Base32 Release</title>
        <guid>hash-b32</guid>
        <torznab:attr name="infohash" value="ABCDEFGHIJKLMNOPQRSTUVWXYZ234567" />
    "#,
    PayloadKind::Magnet,
    Some("magnet:?xt=urn:btih:ABCDEFGHIJKLMNOPQRSTUVWXYZ234567&dn=Base32+Release")
)]
#[case::invalid_infohash_falls_back_to_alternate_link(
    r#"
        <title>Bad Hash</title>
        <link>https://example.org/release/bad-hash</link>
        <torznab:attr name="infohash" value="not-a-valid-hash" />
    "#,
    PayloadKind::Link,
    Some("https://example.org/release/bad-hash")
)]
#[case::no_links_or_infohash(
    r#"<title>Text Only</title><guid>text-1</guid>"#,
    PayloadKind::Link,
    None
)]
fn download_payload_resolution(
    #[case] item_xml: &str,
    #[case] expected_kind: PayloadKind,
    #[case] expected_url: Option<&str>,
) {
    let entry = parse_single_rss_item(item_xml);
    assert_eq!(entry.payload_kind, expected_kind);
    assert_eq!(entry.download_url.as_deref(), expected_url);
}

#[rstest]
#[case::distinct_alternate_link_wins(
    r#"
        <title>Item</title>
        <guid>https://example.org/guid</guid>
        <link>https://example.org/details/1</link>
        <comments>https://example.org/comments/1</comments>
        <enclosure url="https://example.org/dl/1.torrent" type="application/x-bittorrent" />
    "#,
    Some("https://example.org/details/1")
)]
#[case::comments_wins_when_link_is_media(
    r#"
        <title>Item</title>
        <guid>https://example.org/guid</guid>
        <link>https://indexer.example/getnzb/123.nzb</link>
        <comments>https://indexer.example/details/123#comments</comments>
        <enclosure url="https://indexer.example/getnzb/123.nzb" type="application/x-nzb" />
    "#,
    Some("https://indexer.example/details/123#comments")
)]
#[case::non_media_http_guid_wins(
    r#"
        <title>Item</title>
        <guid isPermaLink="true">https://indexer.example/details/99</guid>
        <link>https://indexer.example/dl/99.torrent</link>
    "#,
    Some("https://indexer.example/details/99")
)]
#[case::escaped_url_in_description(
    r#"
        <title>Item</title>
        <guid>opaque-id-1</guid>
        <description>&lt;p&gt;Download &lt;a href="https://tracker.example/dl/1.torrent"&gt;torrent&lt;/a&gt; or view &lt;a href="https://tracker.example/info/1"&gt;details&lt;/a&gt;&lt;/p&gt;</description>
        <enclosure url="https://tracker.example/dl/1.torrent" type="application/x-bittorrent" />
    "#,
    Some("https://tracker.example/info/1")
)]
#[case::content_encoded_beats_description(
    r#"
        <title>Item</title>
        <guid>opaque-id-2</guid>
        <description>Fallback https://fallback.example/1</description>
        <content:encoded><![CDATA[<p>Details at <a href="https://content.example/post/2">post</a></p>]]></content:encoded>
        <enclosure url="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567" />
    "#,
    Some("https://content.example/post/2")
)]
#[case::non_media_download_url_reused_as_entry_url(
    r#"
        <title>Blog Post</title>
        <guid>post-42</guid>
        <link>https://blog.example.org/posts/42</link>
    "#,
    Some("https://blog.example.org/posts/42")
)]
#[case::binary_media_never_promoted_to_entry_url(
    r#"
        <title>NZB Only</title>
        <guid>nzb-only-1</guid>
        <enclosure url="https://indexer.example/files/release.nzb" type="application/x-nzb" />
    "#,
    None
)]
fn entry_details_url_resolution(#[case] item_xml: &str, #[case] expected_entry_url: Option<&str>) {
    let entry = parse_single_rss_item(item_xml);
    assert_eq!(entry.entry_url.as_deref(), expected_entry_url);
}

#[rstest]
#[case::relative_links(
    r#"
        <title>Relative</title>
        <guid>rel-1</guid>
        <link>/releases/1.0</link>
        <enclosure url="/downloads/1.0.torrent" type="application/x-bittorrent" />
    "#
)]
#[case::javascript_and_data(
    r#"
        <title>XSS</title>
        <guid>xss-1</guid>
        <link>javascript:alert(1)</link>
        <comments>javascript:void(0)</comments>
        <enclosure url="data:text/html,&lt;script&gt;alert(1)&lt;/script&gt;" type="application/x-nzb" />
    "#
)]
#[case::file_and_ftp(
    r#"
        <title>Local</title>
        <guid>local-1</guid>
        <link>file:///etc/passwd</link>
        <enclosure url="ftp://mirror.example/file.torrent" type="application/x-bittorrent" />
    "#
)]
#[case::non_magnet_torznab_attr(
    r#"
        <title>Bad Magnet Attr</title>
        <guid>bad-mag</guid>
        <torznab:attr name="magneturl" value="javascript:alert(1)" />
    "#
)]
fn relative_and_unsafe_urls_are_rejected(#[case] item_xml: &str) {
    let entry = parse_single_rss_item(item_xml);
    assert!(entry.download_url.is_none());
    assert!(entry.entry_url.is_none());
    assert_eq!(entry.payload_kind, PayloadKind::Link);
}

#[rstest]
#[case::missing_guid_uses_download_url(
    r#"<title>Release 1</title><enclosure url="https://example.org/1.torrent" type="application/x-bittorrent" />"#,
    "Release 1",
    "https://example.org/1.torrent"
)]
#[case::missing_guid_and_download_uses_entry_url(
    r#"<title>Release 2</title><comments>https://example.org/comments/2</comments>"#,
    "Release 2",
    "https://example.org/comments/2"
)]
#[case::missing_guid_and_urls_uses_title(r#"<title>Release 3</title>"#, "Release 3", "Release 3")]
#[case::missing_title_and_guid_uses_untitled(
    r#"<description>Just a description</description>"#,
    "(untitled release)",
    "(untitled release)"
)]
#[case::whitespace_title_uses_untitled(
    r#"<title>   </title><guid>g-empty-title</guid>"#,
    "(untitled release)",
    "g-empty-title"
)]
fn guid_and_title_fallbacks(
    #[case] item_xml: &str,
    #[case] expected_title: &str,
    #[case] expected_guid: &str,
) {
    let entry = parse_single_rss_item(item_xml);
    assert_eq!(entry.title, expected_title);
    assert_eq!(entry.guid, expected_guid);
}

#[rstest]
#[case::attr_size_wins(
    r#"
        <title>Size Attr Wins</title>
        <size>200</size>
        <enclosure url="https://example.org/a.nzb" length="300" type="application/x-nzb" />
        <newznab:attr name="size" value="100" />
    "#,
    Some(100)
)]
#[case::direct_size_beats_enclosure_when_attr_zero(
    r#"
        <title>Direct Size Beats Enclosure</title>
        <size>200</size>
        <enclosure url="https://example.org/a.nzb" length="300" type="application/x-nzb" />
        <newznab:attr name="size" value="0" />
    "#,
    Some(200)
)]
#[case::invalid_sizes_ignored(
    r#"
        <title>Invalid Sizes Ignored</title>
        <size>-50</size>
        <enclosure url="https://example.org/a.nzb" length="not-a-number" type="application/x-nzb" />
        <newznab:attr name="size" value="-1" />
    "#,
    None
)]
fn size_precedence(#[case] item_xml: &str, #[case] expected_size: Option<i64>) {
    assert_eq!(parse_single_rss_item(item_xml).size_bytes, expected_size);
}

#[rstest]
#[case::first_category_element_wins(
    r#"
        <title>Cat 1</title>
        <category>First Cat</category>
        <category>Second Cat</category>
        <newznab:attr name="category_name" value="Movies > UHD" />
        <newznab:attr name="category" value="2045" />
    "#,
    Some("First Cat")
)]
#[case::znab_category_name_beats_id(
    r#"
        <title>Cat 2</title>
        <newznab:attr name="category_name" value="Movies > UHD" />
        <newznab:attr name="category" value="2045" />
    "#,
    Some("Movies > UHD")
)]
#[case::znab_category_id_fallback(
    r#"
        <title>Cat 3</title>
        <newznab:attr name="category" value="2045" />
    "#,
    Some("2045")
)]
fn category_precedence(#[case] item_xml: &str, #[case] expected_category: Option<&str>) {
    assert_eq!(
        parse_single_rss_item(item_xml).category.as_deref(),
        expected_category
    );
}

#[test]
fn peers_and_date_precedence() {
    let e = parse_single_rss_item(
        r#"
        <title>Peers &amp; Date</title>
        <pubDate>not-a-valid-date</pubDate>
        <updated>2026-12-28T09:00:00Z</updated>
        <torznab:attr name="SEEDERS" value="15" />
        <torznab:attr name="Peers" value="30" />
        <torznab:attr name="leechers" value="12" />
        "#,
    );
    assert_eq!(e.seeders, Some(15));
    assert_eq!(e.peers, Some(30));
    assert_eq!(
        e.published_at,
        Some(Utc.with_ymd_and_hms(2026, 12, 28, 9, 0, 0).unwrap())
    );
}

#[test]
fn decodes_xml_entities_char_refs_nbsp_and_mixed_cdata() {
    let e = parse_single_rss_item(
        r#"
        <title>Alpha &amp; <![CDATA[Beta <2>]]> &quot;Gamma&quot;&apos;s&nbsp;&#8212;&#x2013;&unknown;</title>
        <guid>entity-test</guid>
        "#,
    );
    assert_eq!(
        e.title,
        "Alpha & Beta <2> \"Gamma\"'s\u{00A0}\u{2014}\u{2013}&unknown;"
    );
}

#[test]
fn decodes_html5_entities_in_titles_and_descriptions() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0">
          <channel>
            <title>Bob&rsquo;s &amp; Alice&amp;rsquo;s Feed</title>
            <item>
              <title>Don&rsquo;t Stop &mdash; &ldquo;Part 1&rdquo; &hellip;</title>
              <guid>html5-1</guid>
              <description>It&rsquo;s plain text &amp; doesn&amp;rsquo;t have tags.</description>
            </item>
            <item>
              <title><![CDATA[CDATA: It&rsquo;s &#8217; &#x2019; &amp; R&D &unknown;]]></title>
              <guid>html5-2</guid>
              <description><![CDATA[It&rsquo;s CDATA plain text &mdash; &copy; 2026]]></description>
            </item>
            <item>
              <title>Double-escaped HTML in CDATA</title>
              <guid>html5-3</guid>
              <description><![CDATA[&lt;p&gt;Safe &rsquo;text&rsquo;&lt;/p&gt;&lt;script&gt;alert(1)&lt;/script&gt;]]></description>
            </item>
            <item>
              <title>HTML with entities</title>
              <guid>html5-4</guid>
              <description><![CDATA[<p>It&rsquo;s &lt;script&gt;safe&lt;/script&gt;</p>]]></description>
            </item>
          </channel>
        </rss>"#;

    let feed = parse_feed_bytes(xml).expect("valid RSS feed");
    assert_eq!(
        feed.title.as_deref(),
        Some("Bob\u{2019}s & Alice\u{2019}s Feed")
    );
    assert_eq!(feed.entries.len(), 4);

    assert_eq!(
        feed.entries[0].title,
        "Don\u{2019}t Stop \u{2014} \u{201C}Part 1\u{201D} \u{2026}"
    );
    assert_eq!(
        feed.entries[0]
            .summary
            .as_ref()
            .map(|s| (s.kind_str(), s.as_str())),
        Some((
            "plaintext",
            "It\u{2019}s plain text & doesn\u{2019}t have tags."
        ))
    );

    assert_eq!(
        feed.entries[1].title,
        "CDATA: It\u{2019}s \u{2019} \u{2019} & R&D &unknown;"
    );
    assert_eq!(
        feed.entries[1]
            .summary
            .as_ref()
            .map(|s| (s.kind_str(), s.as_str())),
        Some((
            "plaintext",
            "It\u{2019}s CDATA plain text \u{2014} \u{00A9} 2026"
        ))
    );

    assert_eq!(
        feed.entries[2]
            .summary
            .as_ref()
            .map(|s| (s.kind_str(), s.as_str())),
        Some(("html", "<p>Safe \u{2019}text\u{2019}</p>"))
    );

    assert_eq!(
        feed.entries[3]
            .summary
            .as_ref()
            .map(|s| (s.kind_str(), s.as_str())),
        Some((
            "html",
            "<p>It\u{2019}s &lt;script&gt;safe&lt;/script&gt;</p>"
        ))
    );
}

#[rstest]
#[case::empty_rss_with_self_closing_item(
    b"<rss version=\"2.0\"><channel><title>Empty</title><item /></channel></rss>",
    Some("Empty")
)]
#[case::self_closing_atom_feed(b"<feed xmlns=\"http://www.w3.org/2005/Atom\" />", None)]
fn handles_empty_feeds_and_self_closing_items(
    #[case] xml: &[u8],
    #[case] expected_title: Option<&str>,
) {
    let feed = parse_feed_bytes(xml).expect("empty feed should parse");
    assert_eq!(feed.title.as_deref(), expected_title);
    assert!(feed.entries.is_empty());
}

#[rstest]
#[case::empty_bytes(b"", ParseError::EmptyFeed)]
#[case::whitespace_only(b"   \n\t  ", ParseError::EmptyFeed)]
#[case::xml_decl_only(br#"<?xml version="1.0" encoding="UTF-8"?>"#, ParseError::EmptyFeed)]
#[case::html_root(
    b"<html><body>Not a feed</body></html>",
    ParseError::UnsupportedRoot("html".to_string())
)]
#[case::opml_root(
    b"<opml version=\"2.0\"><body/></opml>",
    ParseError::UnsupportedRoot("opml".to_string())
)]
#[case::znab_error_root(
    b"<error code=\"100\" description=\"Incorrect user credentials\"/>",
    ParseError::UnsupportedRoot("error".to_string())
)]
#[case::truncated_unclosed(b"<rss><channel><item><title>unclosed", ParseError::Truncated)]
fn invalid_feed_errors(#[case] input: &[u8], #[case] expected: ParseError) {
    assert_eq!(parse_feed_bytes(input), Err(expected));
}

#[test]
fn mismatched_xml_tags_return_xml_error() {
    assert!(matches!(
        parse_feed_bytes(b"<rss><channel><item><title>bad</guid></item></channel></rss>"),
        Err(ParseError::Xml(_))
    ));
}

#[test]
fn parsed_feed_serializes_cleanly_to_json() {
    let feed = parse_feed_bytes(&wrap_rss(
        r#"
        <title>JSON Check</title>
        <guid>json-1</guid>
        <link>https://example.org/details/1</link>
        <enclosure url="https://example.org/dl/1.torrent" length="1024" type="application/x-bittorrent" />
        "#,
    ))
    .unwrap();

    let json = serde_json::to_string(&feed).expect("serialize ParsedFeed");
    let round_trip: ParsedFeed = serde_json::from_str(&json).expect("deserialize ParsedFeed");
    assert_eq!(round_trip, feed);
}
