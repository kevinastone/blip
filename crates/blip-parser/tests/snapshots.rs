use std::fs;

use blip_parser::parse_feed_bytes;

#[test]
fn snapshot_feed_fixtures() {
    insta::glob!("fixtures/*.xml", |path| {
        let bytes = fs::read(path).expect("read fixture xml");
        let feed = parse_feed_bytes(&bytes)
            .unwrap_or_else(|err| panic!("failed to parse {}: {err}", path.display()));
        insta::assert_yaml_snapshot!(feed);
    });
}
