use blip_parser::{SanitizedHtml, Summary, parse_feed_bytes};
use proptest::prelude::*;

proptest! {
    #[test]
    fn parse_feed_bytes_never_panics_on_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let _ = parse_feed_bytes(&bytes);
    }

    #[test]
    fn parse_feed_bytes_preserves_security_invariants_on_arbitrary_rss_items(
        title in ".*",
        guid in ".*",
        link in ".*",
        enclosure_url in ".*",
        description in ".*",
    ) {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <rss version="2.0"><channel><title>Prop</title><item>
              <title><![CDATA[{t}]]></title>
              <guid><![CDATA[{g}]]></guid>
              <link><![CDATA[{l}]]></link>
              <enclosure url="{e}" type="application/x-bittorrent" />
              <description><![CDATA[{d}]]></description>
            </item></channel></rss>"#,
            t = title.replace("]]>", ""),
            g = guid.replace("]]>", ""),
            l = link.replace("]]>", ""),
            e = enclosure_url.replace(['"', '&', '<', '>'], ""),
            d = description.replace("]]>", ""),
        );

        if let Ok(feed) = parse_feed_bytes(xml.as_bytes()) {
            for entry in feed.entries {
                if let Some(url) = entry.entry_url {
                    prop_assert!(
                        url.starts_with("http://") || url.starts_with("https://"),
                        "unexpected entry_url scheme: {url}"
                    );
                }
                if let Some(url) = entry.download_url {
                    prop_assert!(
                        url.starts_with("http://")
                            || url.starts_with("https://")
                            || url.starts_with("magnet:"),
                        "unexpected download_url scheme: {url}"
                    );
                }
                if let Some(summary) = entry.summary {
                    let s = summary.as_str();
                    prop_assert!(!s.is_empty());
                    match summary {
                        Summary::Html(_) => {
                            let lower = s.to_ascii_lowercase();
                            prop_assert!(!lower.contains("<script"));
                            prop_assert!(!lower.contains("<iframe"));
                            prop_assert!(!lower.contains("<img"));
                        }
                        Summary::PlainText(_) => {
                            prop_assert!(!s.contains('<'));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sanitized_html_never_panics_and_strips_dangerous_tags(raw in ".*") {
        if let Some(cleaned) = SanitizedHtml::from_raw(&raw) {
            let s = cleaned.as_str();
            prop_assert!(!s.is_empty());
            let lower = s.to_ascii_lowercase();
            prop_assert!(!lower.contains("<script"));
            prop_assert!(!lower.contains("<iframe"));
            prop_assert!(!lower.contains("<img"));
            prop_assert!(!lower.contains("<svg"));
        }
    }
}
