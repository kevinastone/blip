mod fetcher;
mod parser;
mod poller;

pub use crate::domain::ParsedFeed;
pub use fetcher::{FeedFetcher, FetchError, FetchResult};
pub use parser::parse_feed_bytes;
pub use poller::{
    PollEvent, PollerHandle, poll_due_batch, poll_due_batch_with_metrics, poll_single_watchlist,
    spawn_background_workers,
};
