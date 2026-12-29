use blip::domain::{PayloadKind, SanitizedHtml};
use blip::ingest::parse_feed_bytes;

use crate::fixtures::{SAMPLE_ATOM_XML, SAMPLE_NEWZNAB_XML, SAMPLE_TORZNAB_XML};

#[test]
fn parses_torznab_newznab_and_atom_feeds() {
    let torznab = parse_feed_bytes(SAMPLE_TORZNAB_XML).expect("parse torznab");
    assert_eq!(
        torznab.title.as_deref(),
        Some("Knaben Search - Linux 2160p")
    );
    assert_eq!(torznab.entries.len(), 2);

    let first = &torznab.entries[0];
    assert_eq!(first.payload_kind, PayloadKind::Magnet);
    assert!(
        first
            .download_url
            .as_deref()
            .unwrap()
            .starts_with("magnet:?xt=urn:btih:0123456789abcdef")
    );
    assert_eq!(
        first.entry_url.as_deref(),
        Some("https://knaben.example.org/details/ubuntu-2604")
    );
    assert_eq!(first.size_bytes, Some(5_368_709_120));
    assert_eq!(first.seeders, Some(84));
    assert_eq!(first.peers, Some(91));

    // Second Torznab item has no magneturl or enclosure, so magnet URI should be synthesized from infohash
    let second = &torznab.entries[1];
    assert_eq!(second.payload_kind, PayloadKind::Magnet);
    assert!(
        second
            .download_url
            .as_deref()
            .unwrap()
            .starts_with("magnet:?xt=urn:btih:fedcba9876543210fedcba9876543210fedcba98")
    );

    let newznab = parse_feed_bytes(SAMPLE_NEWZNAB_XML).expect("parse newznab");
    assert_eq!(newznab.entries.len(), 1);
    let nzb_item = &newznab.entries[0];
    assert_eq!(nzb_item.payload_kind, PayloadKind::Nzb);
    assert!(nzb_item.download_url.as_deref().unwrap().contains(".nzb"));
    // Details URL should resolve to comments/permalink rather than the binary .nzb download URL
    assert!(
        nzb_item
            .entry_url
            .as_deref()
            .unwrap()
            .starts_with("https://nzb.example.org/details/bbb-2160p")
    );
    assert_eq!(nzb_item.size_bytes, Some(19_327_352_832));

    let atom = parse_feed_bytes(SAMPLE_ATOM_XML).expect("parse atom");
    assert_eq!(atom.title.as_deref(), Some("Kernel Releases"));
    assert_eq!(atom.entries.len(), 1);
    assert_eq!(atom.entries[0].guid, "urn:kernel:6.19.2");
}

#[test]
fn sanitized_html_summary_preserves_safe_links_and_strips_xss() {
    let raw = r#"<p>Release <b>details</b>: <a href="https://rss.knaben.org//3000000" onclick="alert(1)">Source</a></p>
        <p><a href="javascript:alert(2)">Bad Link</a></p>
        <img src="https://tracker.example/pixel.gif" />
        <script>alert('xss')</script>
        <iframe src="https://evil.example"></iframe>"#;

    let cleaned = SanitizedHtml::from_raw(raw).unwrap();
    let cleaned = cleaned.as_str();
    assert!(cleaned.contains("<b>details</b>"));
    assert!(cleaned.contains(r#"href="https://rss.knaben.org//3000000""#));
    assert!(cleaned.contains(r#"rel="noopener noreferrer""#));
    assert!(cleaned.contains(r#"target="_blank""#));
    assert!(!cleaned.contains("onclick"));
    assert!(!cleaned.contains("javascript:"));
    assert!(!cleaned.contains("<script"));
    assert!(!cleaned.contains("<iframe"));
    assert!(!cleaned.contains("<img"));
}
