use std::time::Duration;

use nutype::nutype;
use sea_orm::ConnectOptions;
use serde::{Deserialize, Serialize};

#[nutype(
    validate(greater_or_equal = 1),
    default = 10,
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Default,
        Display,
        Into,
        Serialize,
        Deserialize,
    )
)]
pub struct MaxConnections(u32);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: MaxConnections,
    pub min_connections: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: "sqlite://blip.db?mode=rwc".to_string(),
            max_connections: MaxConnections::default(),
            min_connections: 1,
        }
    }
}

impl DatabaseConfig {
    pub fn is_memory(&self) -> bool {
        self.url.contains(":memory:")
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let max = self.max_connections.into_inner();
        if self.min_connections > max {
            anyhow::bail!(
                "database.min_connections ({}) cannot exceed database.max_connections ({max})",
                self.min_connections
            );
        }
        Ok(())
    }
}

impl TryFrom<&DatabaseConfig> for ConnectOptions {
    type Error = anyhow::Error;

    fn try_from(cfg: &DatabaseConfig) -> Result<Self, Self::Error> {
        cfg.validate()?;

        let mut opt = ConnectOptions::new(&cfg.url);
        opt.sqlx_logging(false);
        if cfg.is_memory() {
            opt.max_connections(1)
                .min_connections(1)
                .idle_timeout(Duration::from_secs(3600))
                .max_lifetime(Duration::from_secs(3600));
        } else {
            opt.max_connections(cfg.max_connections.into_inner())
                .min_connections(cfg.min_connections);
        }
        Ok(opt)
    }
}
