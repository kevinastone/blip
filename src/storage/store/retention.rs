use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

use super::PruneReport;
use crate::error::AppResult;

const MIN_TOMBSTONE_WINDOW_PER_WATCHLIST: usize = 1000;

pub(super) async fn prune_excess_entries(
    db: &DatabaseConnection,
    max_per_watchlist: usize,
) -> AppResult<PruneReport> {
    let max_entries = (max_per_watchlist.max(1)) as i64;
    let max_tombstones = (max_per_watchlist
        .saturating_mul(2)
        .max(MIN_TOMBSTONE_WINDOW_PER_WATCHLIST)) as i64;

    let backend = db.get_database_backend();
    let placeholder = match backend {
        DbBackend::Postgres => "$1",
        _ => "?",
    };

    let entries_sql = format!(
        "DELETE FROM entries \
         WHERE id IN ( \
             SELECT id FROM ( \
                 SELECT id, is_read, is_starred, \
                        ROW_NUMBER() OVER ( \
                            PARTITION BY watchlist_id \
                            ORDER BY sort_at DESC, id DESC \
                        ) AS rn \
                 FROM entries \
             ) ranked \
             WHERE ranked.rn > {placeholder} \
               AND ranked.is_read = TRUE \
               AND ranked.is_starred = FALSE \
         )"
    );
    let entries_res = db
        .execute_raw(Statement::from_sql_and_values(
            backend,
            entries_sql,
            [max_entries.into()],
        ))
        .await?;

    let tombstones_sql = format!(
        "DELETE FROM seen_guids \
         WHERE (watchlist_id, guid) IN ( \
             SELECT watchlist_id, guid FROM ( \
                 SELECT sg.watchlist_id, sg.guid, \
                        ROW_NUMBER() OVER ( \
                            PARTITION BY sg.watchlist_id \
                            ORDER BY sg.last_seen_at DESC, sg.first_seen_at DESC, sg.guid DESC \
                        ) AS rn \
                 FROM seen_guids sg \
             ) ranked \
             WHERE ranked.rn > {placeholder} \
               AND NOT EXISTS ( \
                   SELECT 1 FROM entries e \
                   WHERE e.watchlist_id = ranked.watchlist_id \
                     AND e.guid = ranked.guid \
               ) \
         )"
    );
    let tombstones_res = db
        .execute_raw(Statement::from_sql_and_values(
            backend,
            tombstones_sql,
            [max_tombstones.into()],
        ))
        .await?;

    Ok(PruneReport {
        entries_pruned: entries_res.rows_affected(),
        tombstones_pruned: tombstones_res.rows_affected(),
    })
}
