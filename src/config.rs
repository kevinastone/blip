use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub polling: PollingConfig,
    pub http: HttpClientConfig,
    pub retention: RetentionConfig,
    pub reconcile: ReconcileConfig,
    pub watchlists: Vec<DeclarativeWatchlist>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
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
#[serde(default)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub min_connections: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: "sqlite://blip.db?mode=rwc".to_string(),
            max_connections: 10,
            min_connections: 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PollingConfig {
    pub enabled: bool,
    pub default_interval_secs: i32,
    pub tick_secs: u64,
    pub concurrency: usize,
    pub jitter_ratio: f64,
    pub max_backoff_secs: i64,
}

impl Default for PollingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default_interval_secs: 1800,
            tick_secs: 15,
            concurrency: 4,
            jitter_ratio: 0.10,
            max_backoff_secs: 21_600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpClientConfig {
    pub timeout_secs: u64,
    pub user_agent: String,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 25,
            user_agent: format!(
                "blip/{} (+https://github.com/kevinastone/blip)",
                env!("CARGO_PKG_VERSION")
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RetentionConfig {
    pub enabled: bool,
    pub prune_read_after_days: i64,
    pub sweep_interval_secs: u64,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            prune_read_after_days: 30,
            sweep_interval_secs: 3600,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ReconcileMode {
    /// Upsert watchlists declared in config while preserving API/UI-added watchlists.
    #[default]
    Merge,
    /// Config file is the strict single source of truth; delete DB watchlists not in config.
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
#[serde(default)]
pub struct ReconcileConfig {
    pub mode: ReconcileMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeclarativeWatchlist {
    pub url: String,
    pub title: Option<String>,
    pub site_url: Option<String>,
    pub tag: Option<String>,
    /// Optional per-watchlist override; when omitted, dynamically inherits `polling.default_interval_secs`.
    pub poll_interval_secs: Option<i32>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl AppConfig {
    /// Loads configuration from an optional YAML/TOML file (`--config <path>` or `BLIP_CONFIG`),
    /// interpolates `${ENV_VAR}` / `${ENV_VAR:-default}` placeholders in string fields,
    /// and applies explicit environment variable overrides.
    pub fn load() -> anyhow::Result<Self> {
        let config_path = resolve_config_path_from_args_or_env()?;
        Self::load_from_path_and_env(config_path.as_deref())
    }

    pub fn load_from_path_and_env(path: Option<&Path>) -> anyhow::Result<Self> {
        let mut cfg = match path {
            Some(p) => Self::from_file(p)?,
            None => Self::default(),
        };

        cfg.expand_placeholders()?;
        cfg.apply_env_overrides()?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn from_file(path: &Path) -> anyhow::Result<Self> {
        let raw = fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("failed to read config file '{}': {e}", path.display()))?;

        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "toml" => toml::from_str(&raw).map_err(|e| {
                anyhow::anyhow!("failed to parse TOML config '{}': {e}", path.display())
            }),
            "yaml" | "yml" => serde_yaml_ng::from_str(&raw).map_err(|e| {
                anyhow::anyhow!("failed to parse YAML config '{}': {e}", path.display())
            }),
            _ => {
                // Try YAML first, then TOML
                serde_yaml_ng::from_str(&raw)
                    .or_else(|_| toml::from_str(&raw))
                    .map_err(|e| {
                        anyhow::anyhow!(
                            "failed to parse config '{}' as YAML or TOML: {e}",
                            path.display()
                        )
                    })
            }
        }
    }

    fn expand_placeholders(&mut self) -> anyhow::Result<()> {
        self.database.url = expand_env_vars(&self.database.url)?;
        self.http.user_agent = expand_env_vars(&self.http.user_agent)?;

        for wl in &mut self.watchlists {
            wl.url = expand_env_vars(&wl.url)?;
            if let Some(ref title) = wl.title {
                wl.title = Some(expand_env_vars(title)?);
            }
            if let Some(ref site) = wl.site_url {
                wl.site_url = Some(expand_env_vars(site)?);
            }
            if let Some(ref tag) = wl.tag {
                wl.tag = Some(expand_env_vars(tag)?);
            }
        }
        Ok(())
    }

    fn apply_env_overrides(&mut self) -> anyhow::Result<()> {
        if let Some(v) = non_empty_env("DATABASE_URL") {
            self.database.url = v;
        }
        if let Some(v) = non_empty_env("BIND_ADDR") {
            self.server.bind_addr = v
                .parse()
                .map_err(|e| anyhow::anyhow!("invalid BIND_ADDR '{v}': {e}"))?;
        }
        if let Some(v) = non_empty_env("LOG_FORMAT") {
            self.server.log_format = match v.to_ascii_lowercase().as_str() {
                "json" => LogFormat::Json,
                "compact" | "pretty" | "text" => LogFormat::Compact,
                _ => anyhow::bail!("invalid LOG_FORMAT '{v}' (expected 'compact' or 'json')"),
            };
        }
        if let Some(v) = parse_opt_env::<i32>("DEFAULT_POLL_INTERVAL_SECS")? {
            self.polling.default_interval_secs = v;
        }
        if let Some(v) = parse_opt_env::<u64>("POLL_TICK_SECS")? {
            self.polling.tick_secs = v;
        }
        if let Some(v) = parse_opt_env::<usize>("POLL_CONCURRENCY")? {
            self.polling.concurrency = v;
        }
        if let Some(v) = parse_opt_env::<bool>("POLLING_ENABLED")? {
            self.polling.enabled = v;
        }
        if let Some(v) = parse_opt_env::<u64>("HTTP_TIMEOUT_SECS")? {
            self.http.timeout_secs = v;
        }
        if let Some(v) = non_empty_env("USER_AGENT") {
            self.http.user_agent = v;
        }
        if let Some(v) = parse_opt_env::<i64>("RETENTION_DAYS")? {
            self.retention.prune_read_after_days = v;
        }
        if let Some(v) = parse_opt_env::<bool>("RETENTION_ENABLED")? {
            self.retention.enabled = v;
        }
        if let Some(v) = non_empty_env("RECONCILE_MODE") {
            self.reconcile.mode = match v.to_ascii_lowercase().as_str() {
                "merge" => ReconcileMode::Merge,
                "strict" | "prune" => ReconcileMode::Strict,
                _ => anyhow::bail!("invalid RECONCILE_MODE '{v}' (expected 'merge' or 'strict')"),
            };
        }
        Ok(())
    }

    pub fn validate(&mut self) -> anyhow::Result<()> {
        if self.polling.default_interval_secs < 30 {
            anyhow::bail!("polling.default_interval_secs must be >= 30");
        }
        self.polling.tick_secs = self.polling.tick_secs.max(1);
        self.polling.concurrency = self.polling.concurrency.clamp(1, 64);
        self.polling.jitter_ratio = self.polling.jitter_ratio.clamp(0.0, 0.5);
        self.polling.max_backoff_secs = self.polling.max_backoff_secs.max(60);
        self.http.timeout_secs = self.http.timeout_secs.max(2);
        self.retention.prune_read_after_days = self.retention.prune_read_after_days.max(1);
        self.retention.sweep_interval_secs = self.retention.sweep_interval_secs.max(60);

        for (idx, wl) in self.watchlists.iter().enumerate() {
            let parsed = url::Url::parse(wl.url.trim()).map_err(|e| {
                anyhow::anyhow!("invalid URL in declarative watchlists[{idx}]: {e}")
            })?;
            if !matches!(parsed.scheme(), "http" | "https") {
                anyhow::bail!("declarative watchlists[{idx}] URL must use http or https scheme");
            }
            if let Some(interval) = wl.poll_interval_secs
                && interval < 30
            {
                anyhow::bail!("declarative watchlists[{idx}] poll_interval_secs must be >= 30");
            }
        }
        Ok(())
    }
}

fn resolve_config_path_from_args_or_env() -> anyhow::Result<Option<PathBuf>> {
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config" || arg == "-c" {
            let val = args
                .next()
                .ok_or_else(|| anyhow::anyhow!("missing file path after {arg}"))?;
            return Ok(Some(PathBuf::from(val)));
        }
        if let Some(val) = arg.strip_prefix("--config=") {
            return Ok(Some(PathBuf::from(val)));
        }
    }

    if let Some(env_path) = non_empty_env("BLIP_CONFIG") {
        return Ok(Some(PathBuf::from(env_path)));
    }

    for candidate in [
        "blip.yaml",
        "blip.yml",
        "blip.toml",
        "/etc/blip/blip.yaml",
        "/etc/blip/blip.toml",
    ] {
        let p = Path::new(candidate);
        if p.is_file() {
            return Ok(Some(p.to_path_buf()));
        }
    }

    Ok(None)
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_opt_env<T>(key: &str) -> anyhow::Result<Option<T>>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match non_empty_env(key) {
        Some(val) => val
            .parse::<T>()
            .map(Some)
            .map_err(|e| anyhow::anyhow!("invalid {key}='{val}': {e}")),
        None => Ok(None),
    }
}

/// Expands `${VAR}` and `${VAR:-default}` placeholders from process environment variables.
pub fn expand_env_vars(input: &str) -> anyhow::Result<String> {
    if !input.contains("${") {
        return Ok(input.to_string());
    }
    let re = Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-(.*?))?\}").expect("valid regex");
    let mut result = String::with_capacity(input.len());
    let mut last_end = 0;

    for caps in re.captures_iter(input) {
        let m = caps.get(0).expect("full match");
        result.push_str(&input[last_end..m.start()]);
        let var_name = &caps[1];
        let fallback = caps.get(2).map(|m| m.as_str());

        match env::var(var_name) {
            Ok(val) if !val.is_empty() => result.push_str(&val),
            _ => match fallback {
                Some(def) => result.push_str(def),
                None => {
                    anyhow::bail!(
                        "missing required environment variable '{var_name}' referenced in config placeholder '{}'",
                        m.as_str()
                    );
                }
            },
        }
        last_end = m.end();
    }
    result.push_str(&input[last_end..]);
    Ok(result)
}
