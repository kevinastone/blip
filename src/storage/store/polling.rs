use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::prelude::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseTransaction, DbErr, DerivePartialModel, EntityTrait,
    QueryFilter, QuerySelect, Set, Unchanged,
};

use super::mapping::{entry_content_to_active_model, set_if_changed};
use crate::domain::{EntryContent, PollOutcome, PollRecord, SecretFeedUrl, clean_opt_str};
use crate::storage::entities::{entries, seen_guids, watchlists};

const GUID_LOOKUP_CHUNK_SIZE: usize = 500;
const TOMBSTONE_INSERT_CHUNK_SIZE: usize = 250;
const ENTRY_INSERT_CHUNK_SIZE: usize = 100;
const TOMBSTONE_TOUCH_INTERVAL_HOURS: i64 = 24;

#[derive(Debug, DerivePartialModel)]
#[sea_orm(entity = "entries::Entity")]
struct ExistingEntryDiffRow {
    id: i64,
    guid: String,
    title: String,
    entry_url: Option<String>,
    seeders: Option<i32>,
    peers: Option<i32>,
    summary: Option<String>,
    summary_format: Option<entries::SummaryFormat>,
}

pub(super) async fn record_poll_outcome_in_txn(
    txn: &DatabaseTransaction,
    watchlist_id: i64,
    record: PollRecord,
) -> Result<usize, DbErr> {
    let Some(wl) = watchlists::Entity::find_by_id(watchlist_id)
        .one(txn)
        .await?
    else {
        return Ok(0);
    };

    let polled_at = record.polled_at;
    let (active, incoming_entries) = apply_poll_outcome_to_watchlist(&wl, record);
    active.update(txn).await?;

    let Some(incoming) = incoming_entries.filter(|v| !v.is_empty()) else {
        return Ok(0);
    };

    let mut batch_seen = HashSet::with_capacity(incoming.len());
    let unique_incoming: Vec<EntryContent> = incoming
        .into_iter()
        .filter(|item| batch_seen.insert(item.guid.clone()))
        .collect();

    let all_guids: Vec<String> = unique_incoming.iter().map(|e| e.guid.clone()).collect();
    let existing_seen = fetch_seen_guids(txn, watchlist_id, &all_guids).await?;

    let stale_cutoff = polled_at - TimeDelta::hours(TOMBSTONE_TOUCH_INTERVAL_HOURS);
    let mut new_items = Vec::new();
    let mut repoll_items = Vec::new();
    let mut stale_seen_guids = Vec::new();

    for item in unique_incoming {
        if let Some(&last_seen) = existing_seen.get(&item.guid) {
            if last_seen < stale_cutoff {
                stale_seen_guids.push(item.guid.clone());
            }
            repoll_items.push(item);
        } else {
            new_items.push(item);
        }
    }

    let inserted_count = new_items.len();
    if !new_items.is_empty() {
        insert_new_entries(txn, watchlist_id, &new_items, polled_at).await?;
    }

    // Coarsely refresh `last_seen_at` at most once per 24h so steady-state polls do zero tombstone writes
    touch_stale_tombstones(txn, watchlist_id, &stale_seen_guids, polled_at).await?;

    // Diff-guarded metadata refresh for active entries: zero UPDATEs when nothing changed
    refresh_existing_entries(txn, watchlist_id, repoll_items).await?;

    Ok(inserted_count)
}

fn apply_poll_outcome_to_watchlist(
    wl: &watchlists::Model,
    record: PollRecord,
) -> (watchlists::ActiveModel, Option<Vec<EntryContent>>) {
    let mut active: watchlists::ActiveModel = wl.clone().into();
    active.last_polled_at = Set(Some(record.polled_at));
    active.next_poll_at = Set(record.next_poll_at);

    let incoming = match record.outcome {
        PollOutcome::NotModified => {
            active.last_error = Set(None);
            active.consecutive_failures = Set(0);
            None
        }
        PollOutcome::Failed { error } => {
            active.last_error = Set(Some(error));
            active.consecutive_failures = Set(wl.consecutive_failures.saturating_add(1));
            None
        }
        PollOutcome::Fetched { feed, cache } => {
            if !wl.managed_by_config
                && let Some(disc) = clean_opt_str(feed.title.as_deref())
                && wl.title == SecretFeedUrl::from_stored(wl.url.clone()).fallback_title()
            {
                active.title = Set(disc);
            }
            active.etag = Set(cache.etag);
            active.last_modified = Set(cache.last_modified);
            active.last_error = Set(None);
            active.consecutive_failures = Set(0);
            Some(feed.entries)
        }
    };

    (active, incoming)
}

async fn fetch_seen_guids(
    txn: &DatabaseTransaction,
    watchlist_id: i64,
    guids: &[String],
) -> Result<HashMap<String, DateTime<Utc>>, DbErr> {
    let mut seen = HashMap::with_capacity(guids.len());
    for chunk in guids.chunks(GUID_LOOKUP_CHUNK_SIZE) {
        let rows: Vec<(String, DateTime<Utc>)> = seen_guids::Entity::find()
            .select_only()
            .column(seen_guids::Column::Guid)
            .column(seen_guids::Column::LastSeenAt)
            .filter(seen_guids::Column::WatchlistId.eq(watchlist_id))
            .filter(seen_guids::Column::Guid.is_in(chunk.iter().cloned()))
            .into_tuple()
            .all(txn)
            .await?;
        seen.extend(rows);
    }
    Ok(seen)
}

async fn insert_new_entries(
    txn: &DatabaseTransaction,
    watchlist_id: i64,
    new_items: &[EntryContent],
    polled_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    for chunk in new_items.chunks(TOMBSTONE_INSERT_CHUNK_SIZE) {
        let tombstones: Vec<seen_guids::ActiveModel> = chunk
            .iter()
            .map(|item| seen_guids::ActiveModel {
                watchlist_id: Set(watchlist_id),
                guid: Set(item.guid.clone()),
                first_seen_at: Set(polled_at),
                last_seen_at: Set(polled_at),
            })
            .collect();
        seen_guids::Entity::insert_many(tombstones)
            .on_conflict_do_nothing_on([seen_guids::Column::WatchlistId, seen_guids::Column::Guid])
            .exec(txn)
            .await?;
    }

    for chunk in new_items.chunks(ENTRY_INSERT_CHUNK_SIZE) {
        let entry_rows: Vec<entries::ActiveModel> = chunk
            .iter()
            .map(|item| entry_content_to_active_model(watchlist_id, item, polled_at))
            .collect();
        entries::Entity::insert_many(entry_rows)
            .on_conflict_do_nothing_on([entries::Column::WatchlistId, entries::Column::Guid])
            .exec(txn)
            .await?;
    }
    Ok(())
}

async fn touch_stale_tombstones(
    txn: &DatabaseTransaction,
    watchlist_id: i64,
    stale_guids: &[String],
    polled_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    for chunk in stale_guids.chunks(GUID_LOOKUP_CHUNK_SIZE) {
        seen_guids::Entity::update_many()
            .col_expr(seen_guids::Column::LastSeenAt, Expr::value(polled_at))
            .filter(seen_guids::Column::WatchlistId.eq(watchlist_id))
            .filter(seen_guids::Column::Guid.is_in(chunk.iter().cloned()))
            .exec(txn)
            .await?;
    }
    Ok(())
}

async fn refresh_existing_entries(
    txn: &DatabaseTransaction,
    watchlist_id: i64,
    repoll_items: Vec<EntryContent>,
) -> Result<(), DbErr> {
    if repoll_items.is_empty() {
        return Ok(());
    }

    let repoll_guids: Vec<String> = repoll_items.iter().map(|e| e.guid.clone()).collect();
    let mut active_by_guid: HashMap<String, ExistingEntryDiffRow> =
        HashMap::with_capacity(repoll_guids.len());

    for chunk in repoll_guids.chunks(GUID_LOOKUP_CHUNK_SIZE) {
        let rows: Vec<ExistingEntryDiffRow> = entries::Entity::find()
            .filter(entries::Column::WatchlistId.eq(watchlist_id))
            .filter(entries::Column::Guid.is_in(chunk.iter().cloned()))
            .into_partial_model()
            .all(txn)
            .await?;
        for row in rows {
            active_by_guid.insert(row.guid.clone(), row);
        }
    }

    for item in repoll_items {
        let Some(existing) = active_by_guid.get(&item.guid) else {
            continue;
        };

        let mut active = entries::ActiveModel {
            id: Unchanged(existing.id),
            ..Default::default()
        };
        set_if_changed(&mut active.title, &existing.title, item.title);
        if let Some(s) = item.seeders {
            set_if_changed(&mut active.seeders, &existing.seeders, Some(s));
        }
        if let Some(p) = item.peers {
            set_if_changed(&mut active.peers, &existing.peers, Some(p));
        }
        if existing.entry_url.is_none()
            && let Some(url) = item.entry_url
        {
            active.entry_url = Set(Some(url.as_str().to_string()));
        }
        if let Some(summary) = item.summary {
            let fmt = entries::SummaryFormat::from_summary(&summary);
            let text = summary.as_str().to_string();
            if existing.summary.as_deref() != Some(text.as_str())
                || existing.summary_format != Some(fmt)
            {
                active.summary = Set(Some(text));
                active.summary_format = Set(Some(fmt));
            }
        }

        if active.is_changed() {
            active.update(txn).await?;
        }
    }

    Ok(())
}
