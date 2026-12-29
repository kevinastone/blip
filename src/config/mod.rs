mod database;
mod loader;
mod targets;

use std::collections::HashSet;
use std::net::SocketAddr;

use nutype::nutype;
use serde::{Deserialize, Serialize};

pub use crate::domain::NonEmptyString;
use crate::domain::{EntrySortOrder, PollInterval, WatchlistSpec};

pub use database::{DatabaseConfig, MaxConnections};
pub use loader::{expand_config_paths, expand_env_vars};
pub use targets::{
    DeclarativeTarget, QbittorrentAuth, QbittorrentTarget, SabnzbdTarget, TargetDriver, TargetKind,
    TargetRouting, WebhookTarget,
};

#[nutype(
    validate(greater_or_equal = 1),
    default = 15,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct TickSecs(u64);

#[nutype(
    validate(greater_or_equal = 1, less_or_equal = 64),
    default = 4,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct PollConcurrency(usize);

#[nutype(
    validate(finite, greater_or_equal = 0.0, less_or_equal = 0.5),
    default = 0.10,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct JitterRatio(f64);

#[nutype(
    validate(greater_or_equal = 60),
    default = 21_600,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct MaxBackoffSecs(i64);

#[nutype(
    validate(greater_or_equal = 2),
    default = 25,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct HttpTimeoutSecs(u64);

#[nutype(
    validate(greater_or_equal = 1),
    default = 1000,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct MaxEntriesPerWatchlist(usize);

#[nutype(
    validate(greater_or_equal = 60),
    default = 3600,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct SweepIntervalSecs(u64);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub polling: PollingConfig,
    pub http: HttpClientConfig,
    pub retention: RetentionConfig,
    pub reconcile: ReconcileConfig,
    pub ui: UiConfig,
    pub metrics: MetricsConfig,
    pub watchlists: Vec<WatchlistSpec>,
    pub targets: Vec<DeclarativeTarget>,
}

impl AppConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        self.database.validate()?;

        let mut seen_target_ids = HashSet::new();
        for target in &self.targets {
            if !seen_target_ids.insert(&target.id) {
                anyhow::bail!("duplicate declarative target id '{}'", target.id);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    pub default_sort: EntrySortOrder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MetricsConfig {
    pub enabled: bool,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub log_format: LogFormat,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:8080".parse().expect("valid default socket addr"),
            log_format: LogFormat::Compact,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Compact,
    Json,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PollingConfig {
    pub enabled: bool,
    pub default_interval_secs: PollInterval,
    pub tick_secs: TickSecs,
    pub concurrency: PollConcurrency,
    pub jitter_ratio: JitterRatio,
    pub max_backoff_secs: MaxBackoffSecs,
}

impl Default for PollingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default_interval_secs: PollInterval::default(),
            tick_secs: TickSecs::default(),
            concurrency: PollConcurrency::default(),
            jitter_ratio: JitterRatio::default(),
            max_backoff_secs: MaxBackoffSecs::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpClientConfig {
    pub timeout_secs: HttpTimeoutSecs,
    pub user_agent: String,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            timeout_secs: HttpTimeoutSecs::default(),
            user_agent: format!(
                "blip/{} (+https://github.com/kevinastone/blip)",
                env!("CARGO_PKG_VERSION")
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RetentionConfig {
    pub enabled: bool,
    pub max_entries_per_watchlist: MaxEntriesPerWatchlist,
    pub sweep_interval_secs: SweepIntervalSecs,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries_per_watchlist: MaxEntriesPerWatchlist::default(),
            sweep_interval_secs: SweepIntervalSecs::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ReconcileMode {
    /// Upsert watchlists declared in config while preserving API/UI-added watchlists.
    #[default]
    Merge,
    /// Config sources are the strict single source of truth; delete DB watchlists not declared.
    Strict,
}

impl ReconcileMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Strict => "strict",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ReconcileConfig {
    pub mode: ReconcileMode,
}
