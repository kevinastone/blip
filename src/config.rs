use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Json, Serialized, Toml};
use nutype::nutype;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::domain::{
    Entry, EntrySortOrder, HttpUrl, PayloadKind, PollInterval, WatchlistSpec, clean_opt_str,
    deserialize_opt_trimmed,
};

fn default_true() -> bool {
    true
}

#[nutype(
    sanitize(trim),
    validate(not_empty),
    derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        Hash,
        Display,
        AsRef,
        Deref,
        Into,
        Serialize,
        Deserialize,
    )
)]
pub struct NonEmptyString(String);

#[nutype(
    validate(greater_or_equal = 1),
    default = 15,
    derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, Into, Serialize, Deserialize)
)]
pub struct TickSecs(u64);

#[nutype(
    validate(greater_or_equal = 1, less_or_equal = 64),
    default = 4,
    derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, Into, Serialize, Deserialize)
)]
pub struct PollConcurrency(usize);

#[nutype(
    validate(finite, greater_or_equal = 0.0, less_or_equal = 0.5),
    default = 0.10,
    derive(Debug, Clone, Copy, PartialEq, Default, Display, Into, Serialize, Deserialize)
)]
pub struct JitterRatio(f64);

#[nutype(
    validate(greater_or_equal = 60),
    default = 21_600,
    derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, Into, Serialize, Deserialize)
)]
pub struct MaxBackoffSecs(i64);

#[nutype(
    validate(greater_or_equal = 2),
    default = 25,
    derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, Into, Serialize, Deserialize)
)]
pub struct HttpTimeoutSecs(u64);

#[nutype(
    validate(greater_or_equal = 1),
    default = 1000,
    derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, Into, Serialize, Deserialize)
)]
pub struct MaxEntriesPerWatchlist(usize);

#[nutype(
    validate(greater_or_equal = 60),
    default = 3600,
    derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display, Into, Serialize, Deserialize)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Sabnzbd,
    Qbittorrent,
    Webhook,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sabnzbd => "sabnzbd",
            Self::Qbittorrent => "qbittorrent",
            Self::Webhook => "webhook",
        }
    }

    pub fn default_payload_kinds(self) -> Vec<PayloadKind> {
        match self {
            Self::Sabnzbd => vec![PayloadKind::Nzb],
            Self::Qbittorrent => vec![PayloadKind::Magnet, PayloadKind::Torrent],
            Self::Webhook => vec![
                PayloadKind::Magnet,
                PayloadKind::Nzb,
                PayloadKind::Torrent,
                PayloadKind::Link,
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRouting {
    /// Contextual payload kinds this target applies to; when empty, uses driver-specific defaults.
    #[serde(default)]
    pub payload_kinds: Vec<PayloadKind>,
    /// Optional watchlist tag scoping; when non-empty, only shown on entries whose watchlist tag matches.
    #[serde(default)]
    pub watchlist_tags: Vec<String>,
    /// When true, automatically marks the entry as read after a successful dispatch.
    #[serde(default)]
    pub auto_mark_read: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for TargetRouting {
    fn default() -> Self {
        Self {
            payload_kinds: Vec::new(),
            watchlist_tags: Vec::new(),
            auto_mark_read: false,
            enabled: true,
        }
    }
}

impl TargetRouting {
    pub fn resolved(&self, kind: TargetKind) -> Self {
        Self {
            payload_kinds: if self.payload_kinds.is_empty() {
                kind.default_payload_kinds()
            } else {
                self.payload_kinds.clone()
            },
            watchlist_tags: self.watchlist_tags.clone(),
            auto_mark_read: self.auto_mark_read,
            enabled: self.enabled,
        }
    }

    pub fn matches_entry(&self, kind: TargetKind, entry: &Entry) -> bool {
        if !self.enabled || entry.primary_action_url().is_none() {
            return false;
        }
        let allowed = if self.payload_kinds.is_empty() {
            kind.default_payload_kinds()
        } else {
            self.payload_kinds.clone()
        };
        if !allowed.contains(&entry.payload_kind) {
            return false;
        }
        if !self.watchlist_tags.is_empty() {
            let Some(tag) = entry.watchlist.tag.as_deref() else {
                return false;
            };
            if !self
                .watchlist_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case(tag))
            {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SabnzbdTarget {
    pub url: HttpUrl,
    pub api_key: NonEmptyString,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub category: Option<String>,
    /// When true, blip downloads the `.nzb` bytes and uploads via `mode=addfile`.
    #[serde(default)]
    pub proxy_fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum QbittorrentAuth {
    ApiKey {
        api_key: String,
    },
    Credentials {
        username: String,
        #[serde(default)]
        password: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QbittorrentTarget {
    pub url: HttpUrl,
    #[serde(default)]
    pub auth: Option<QbittorrentAuth>,
    #[serde(default, deserialize_with = "deserialize_opt_trimmed")]
    pub category: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub paused: bool,
    /// When true, blip downloads `.torrent` bytes and uploads multipart instead of passing URL.
    #[serde(default)]
    pub proxy_fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookTarget {
    pub url: HttpUrl,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetDriver {
    Sabnzbd(SabnzbdTarget),
    Qbittorrent(QbittorrentTarget),
    Webhook(WebhookTarget),
}

impl TargetDriver {
    pub fn kind(&self) -> TargetKind {
        match self {
            Self::Sabnzbd(_) => TargetKind::Sabnzbd,
            Self::Qbittorrent(_) => TargetKind::Qbittorrent,
            Self::Webhook(_) => TargetKind::Webhook,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeTarget {
    /// Stable identifier used in API dispatch calls (e.g. "sabnzbd", "qbit-movies").
    pub id: NonEmptyString,
    /// Display label for UI action buttons (e.g. "SABnzbd", "qBittorrent").
    pub name: NonEmptyString,
    #[serde(flatten)]
    pub routing: TargetRouting,
    #[serde(flatten)]
    pub driver: TargetDriver,
}

impl DeclarativeTarget {
    pub fn kind(&self) -> TargetKind {
        self.driver.kind()
    }

    pub fn matches_entry(&self, entry: &Entry) -> bool {
        self.routing.matches_entry(self.kind(), entry)
    }
}

impl AppConfig {
    /// Assembles configuration across multiple layered sources using `Figment`:
    /// 1. Application struct defaults
    /// 2. Zero or more config files / `conf.d` directories (`--config`, `BLIP_CONFIG`, or default paths),
    ///    combined via `admerge` so dictionaries deep-merge, later scalars override earlier ones,
    ///    and `watchlists` / `targets` arrays concatenate across `ConfigMap` + `Secret` files
    /// 3. Hierarchical `BLIP__<SECTION>__<KEY>` environment variables (plus `DATABASE_URL`, `BLIP_WATCHLISTS`, `BLIP_TARGETS`)
    /// 4. Tree-wide `${VAR}` / `${VAR:-default}` placeholder expansion prior to typed deserialization
    pub fn load() -> anyhow::Result<Self> {
        let paths = resolve_config_sources_from_args_or_env()?;
        let path_refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        Self::load_from_paths_and_env(&path_refs)
    }

    pub fn load_from_path_and_env(path: Option<&Path>) -> anyhow::Result<Self> {
        match path {
            Some(p) => Self::load_from_paths_and_env(&[p]),
            None => Self::load_from_paths_and_env(&[]),
        }
    }

    pub fn load_from_paths_and_env(paths: &[&Path]) -> anyhow::Result<Self> {
        let files = expand_config_paths(paths)?;
        let mut figment = Figment::from(Serialized::defaults(Self::default()));

        for file in &files {
            figment = merge_file_into_figment(figment, file)?;
        }

        // Hierarchical BLIP__<SECTION>__<KEY> environment variables
        figment = figment.admerge(Env::prefixed("BLIP__").split("__"));

        // Standard CloudNativePG / Kubernetes secret convention for database connection URI
        if let Some(db_url) = non_empty_env("DATABASE_URL") {
            figment = figment.merge(Serialized::default("database.url", db_url));
        }

        // Optional YAML/JSON watchlists array passed directly in BLIP_WATCHLISTS env secret
        if let Some(raw_wl) = non_empty_env("BLIP_WATCHLISTS") {
            let parsed: serde_json::Value = serde_yaml_ng::from_str(&raw_wl).map_err(|e| {
                anyhow::anyhow!("failed to parse BLIP_WATCHLISTS as YAML/JSON list: {e}")
            })?;
            figment = figment.admerge(Serialized::default("watchlists", parsed));
        }

        // Optional YAML/JSON targets array passed directly in BLIP_TARGETS env secret
        if let Some(raw_targets) = non_empty_env("BLIP_TARGETS") {
            let parsed: serde_json::Value = serde_yaml_ng::from_str(&raw_targets).map_err(|e| {
                anyhow::anyhow!("failed to parse BLIP_TARGETS as YAML/JSON list: {e}")
            })?;
            figment = figment.admerge(Serialized::default("targets", parsed));
        }

        let mut raw_tree: serde_json::Value = figment
            .extract()
            .map_err(|e| anyhow::anyhow!("configuration error: {e}"))?;

        expand_value_placeholders(&mut raw_tree)?;

        let cfg: Self = serde_json::from_value(raw_tree)
            .map_err(|e| anyhow::anyhow!("configuration error: {e}"))?;

        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let mut seen_target_ids = HashSet::new();
        for target in &self.targets {
            if !seen_target_ids.insert(&target.id) {
                anyhow::bail!("duplicate declarative target id '{}'", target.id);
            }
        }
        Ok(())
    }
}

fn expand_value_placeholders(val: &mut serde_json::Value) -> anyhow::Result<()> {
    match val {
        serde_json::Value::String(s) => {
            if s.contains("${") {
                *s = expand_env_vars(s)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                expand_value_placeholders(item)?;
            }
        }
        serde_json::Value::Object(map) => {
            for entry in map.values_mut() {
                expand_value_placeholders(entry)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn merge_file_into_figment(figment: Figment, path: &Path) -> anyhow::Result<Figment> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "toml" => Ok(figment.admerge(Toml::file(path).search(false))),
        "json" => Ok(figment.admerge(Json::file(path).search(false))),
        "yaml" | "yml" => {
            let raw = fs::read_to_string(path).map_err(|e| {
                anyhow::anyhow!("failed to read YAML config '{}': {e}", path.display())
            })?;
            // Empty YAML files (e.g. commented-out templates) deserialize as Null; skip cleanly
            let yaml_val: serde_json::Value = serde_yaml_ng::from_str(&raw).map_err(|e| {
                anyhow::anyhow!("failed to parse YAML config '{}': {e}", path.display())
            })?;
            if yaml_val.is_null() {
                return Ok(figment);
            }
            Ok(figment.admerge(Serialized::defaults(yaml_val)))
        }
        _ => {
            let raw = fs::read_to_string(path).map_err(|e| {
                anyhow::anyhow!("failed to read config file '{}': {e}", path.display())
            })?;
            if let Ok(yaml_val) = serde_yaml_ng::from_str::<serde_json::Value>(&raw)
                && yaml_val.is_object()
            {
                return Ok(figment.admerge(Serialized::defaults(yaml_val)));
            }
            Ok(figment.admerge(Toml::string(&raw)))
        }
    }
}

/// Expands a list of file and/or directory paths into an ordered list of concrete files.
/// Directories are scanned in lexical filename order for `.yaml`, `.yml`, `.toml`, and `.json`
/// files (following Kubernetes `ConfigMap`/`Secret` symlinks while skipping hidden `..data` entries).
pub fn expand_config_paths(paths: &[&Path]) -> anyhow::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for &p in paths {
        if !p.exists() {
            anyhow::bail!("config path '{}' does not exist", p.display());
        }
        if p.is_dir() {
            let mut dir_files = Vec::new();
            for entry in fs::read_dir(p).map_err(|e| {
                anyhow::anyhow!("failed to read config directory '{}': {e}", p.display())
            })? {
                let entry = entry?;
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                // Skip hidden dotfiles and Kubernetes `..data` / `..2026_...` volume mount internals
                if name_str.starts_with('.') {
                    continue;
                }
                let entry_path = entry.path();
                // `Path::is_file()` follows symlinks, which is required for k8s ConfigMap/Secret mounts
                if entry_path.is_file() && is_supported_config_ext(&entry_path) {
                    dir_files.push(entry_path);
                }
            }
            dir_files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            files.extend(dir_files);
        } else {
            files.push(p.to_path_buf());
        }
    }
    Ok(files)
}

fn is_supported_config_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("yaml" | "yml" | "toml" | "json")
    )
}

fn resolve_config_sources_from_args_or_env() -> anyhow::Result<Vec<PathBuf>> {
    let mut cli_paths = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config" || arg == "-c" {
            let val = args
                .next()
                .ok_or_else(|| anyhow::anyhow!("missing file or directory path after {arg}"))?;
            cli_paths.extend(split_config_path_list(&val));
        } else if let Some(val) = arg.strip_prefix("--config=") {
            cli_paths.extend(split_config_path_list(val));
        }
    }
    if !cli_paths.is_empty() {
        return Ok(cli_paths);
    }

    if let Some(env_paths) = non_empty_env("BLIP_CONFIG") {
        let parsed = split_config_path_list(&env_paths);
        if !parsed.is_empty() {
            return Ok(parsed);
        }
    }

    let mut discovered = Vec::new();
    for candidate in [
        "blip.yaml",
        "blip.yml",
        "blip.toml",
        "/etc/blip/blip.yaml",
        "/etc/blip/blip.toml",
    ] {
        let p = Path::new(candidate);
        if p.is_file() {
            discovered.push(p.to_path_buf());
            break;
        }
    }
    let conf_d = Path::new("/etc/blip/conf.d");
    if conf_d.is_dir() {
        discovered.push(conf_d.to_path_buf());
    }

    Ok(discovered)
}

fn split_config_path_list(raw: &str) -> Vec<PathBuf> {
    env::split_paths(raw)
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

fn non_empty_env(key: &str) -> Option<String> {
    clean_opt_str(env::var(key).ok().as_deref())
}

/// Expands `${VAR}` and `${VAR:-default}` placeholders from process environment variables.
pub fn expand_env_vars(input: &str) -> anyhow::Result<String> {
    static PLACEHOLDER_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    if !input.contains("${") {
        return Ok(input.to_string());
    }
    let re = PLACEHOLDER_RE.get_or_init(|| {
        Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-(.*?))?\}").expect("valid regex")
    });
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
