use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;

use crate::domain::{SanitizedHtml, Summary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "String(StringLen::None)")]
pub enum SummaryFormat {
    #[sea_orm(string_value = "html")]
    Html,
    #[sea_orm(string_value = "plaintext")]
    PlainText,
}

impl SummaryFormat {
    pub fn from_summary(summary: &Summary) -> Self {
        match summary {
            Summary::Html(_) => Self::Html,
            Summary::PlainText(_) => Self::PlainText,
        }
    }

    pub fn into_summary(self, content: String) -> Option<Summary> {
        if content.is_empty() {
            return None;
        }
        match self {
            Self::PlainText => Some(Summary::PlainText(content)),
            Self::Html => SanitizedHtml::from_stored(content).map(Summary::Html),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "entries")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub watchlist_id: i64,
    pub guid: String,
    pub title: String,
    #[sea_orm(column_type = "Text", nullable)]
    pub entry_url: Option<String>,
    #[sea_orm(column_type = "Text", nullable)]
    pub download_url: Option<String>,
    pub payload_kind: String,
    pub size_bytes: Option<i64>,
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
    pub category: Option<String>,
    pub infohash: Option<String>,
    #[sea_orm(column_type = "Text", nullable)]
    pub summary: Option<String>,
    pub summary_format: Option<SummaryFormat>,
    pub published_at: Option<DateTime<Utc>>,
    pub discovered_at: DateTime<Utc>,
    pub sort_at: DateTime<Utc>,
    pub is_read: bool,
    pub is_starred: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::watchlists::Entity",
        from = "Column::WatchlistId",
        to = "super::watchlists::Column::Id",
        on_delete = "Cascade"
    )]
    Watchlists,
}

impl Related<super::watchlists::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Watchlists.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
