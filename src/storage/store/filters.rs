use sea_orm::prelude::Expr;
use sea_orm::sea_query::{Func, LikeExpr, Query};
use sea_orm::{ColumnTrait, Condition, ExprTrait, Order};

use crate::domain::{
    BulkMarkReadInput, EntryFilter, EntryScope, EntrySortOrder, EntryStatusFilter,
};
use crate::storage::entities::{entries, watchlists};

impl EntrySortOrder {
    pub(super) fn order_spec(self) -> (entries::Column, Order) {
        match self {
            Self::Newest => (entries::Column::SortAt, Order::Desc),
            Self::Oldest => (entries::Column::SortAt, Order::Asc),
            Self::DiscoveredNewest => (entries::Column::DiscoveredAt, Order::Desc),
            Self::DiscoveredOldest => (entries::Column::DiscoveredAt, Order::Asc),
        }
    }
}

impl From<&EntryScope> for Condition {
    fn from(scope: &EntryScope) -> Self {
        Condition::all()
            .add_option(
                scope
                    .watchlist_id
                    .map(|id| entries::Column::WatchlistId.eq(id)),
            )
            .add_option(scope.tag.as_ref().map(|tag| {
                let subq = Query::select()
                    .column(watchlists::Column::Id)
                    .from(watchlists::Entity)
                    .and_where(ExprTrait::eq(
                        Expr::col(watchlists::Column::Tag),
                        tag.as_str(),
                    ))
                    .to_owned();
                entries::Column::WatchlistId.in_subquery(subq)
            }))
            .add_option(scope.q.as_ref().map(|q| {
                let pattern = format!("%{}%", escape_like_pattern(&q.to_lowercase()));
                Expr::expr(Func::lower(Expr::col((
                    entries::Entity,
                    entries::Column::Title,
                ))))
                .like(LikeExpr::new(pattern).escape('\\'))
            }))
    }
}

impl From<&EntryFilter> for Condition {
    fn from(filter: &EntryFilter) -> Self {
        let status_expr = match filter.status {
            EntryStatusFilter::Unread => Some(entries::Column::IsRead.eq(false)),
            EntryStatusFilter::Read => Some(entries::Column::IsRead.eq(true)),
            EntryStatusFilter::All => None,
        };
        Condition::from(&filter.scope)
            .add_option(status_expr)
            .add_option(
                filter
                    .starred_only
                    .then(|| entries::Column::IsStarred.eq(true)),
            )
    }
}

impl From<&BulkMarkReadInput> for Condition {
    fn from(input: &BulkMarkReadInput) -> Self {
        Condition::from(&input.scope)
            .add(entries::Column::IsRead.eq(false))
            .add_option(
                input
                    .entry_ids
                    .as_ref()
                    .map(|ids| entries::Column::Id.is_in(ids.clone())),
            )
            .add_option(input.before_id.map(|id| entries::Column::Id.lte(id)))
    }
}

fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::escape_like_pattern;

    #[test]
    fn escape_like_pattern_escapes_wildcards_and_backslash() {
        assert_eq!(escape_like_pattern("ubuntu 26.04"), "ubuntu 26.04");
        assert_eq!(escape_like_pattern("100%"), r"100\%");
        assert_eq!(escape_like_pattern("foo_bar"), r"foo\_bar");
        assert_eq!(escape_like_pattern(r"a\b%c_d"), r"a\\b\%c\_d");
    }
}
