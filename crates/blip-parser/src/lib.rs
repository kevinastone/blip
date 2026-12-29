//! Streaming XML feed parser for RSS 1.0 (RDF), RSS 2.0, Atom 1.0, Torznab, Newznab, and Knaben feeds.

mod parser;
mod sanitize;
mod types;

pub use parser::{ParseError, parse_feed_bytes};
pub use sanitize::SanitizedHtml;
pub use types::{EntryContent, HttpUrl, ParsedFeed, PayloadKind, PayloadUrl, Summary};
