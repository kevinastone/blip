use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Json, Serialized, Toml};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::domain::{EntrySortOrder, PayloadKind};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub polling: PollingConfig,
    pub http: HttpClientConfig,
    pub retention: RetentionConfig,
    pub reconcile: ReconcileConfig,
    pub ui: UiConfig,
    pub metrics: MetricsConfig,
    pub watchlists: Vec<DeclarativeWatchlist>,
    pub targets: Vec<DeclarativeTarget>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub default_sort: EntrySortOrder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MetricsConfig {
    pub enabled: bool,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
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
    pub max_entries_per_watchlist: usize,
    pub sweep_interval_secs: u64,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries_per_watchlist: 1000,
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
#[serde(default)]
pub struct ReconcileConfig {
    pub mode: ReconcileMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
pub struct DeclarativeTarget {
    /// Stable identifier used in API dispatch calls (e.g. "sabnzbd", "qbit-movies").
    pub id: String,
    /// Display label for UI action buttons (e.g. "SABnzbd", "qBittorrent").
    pub name: String,
    pub kind: TargetKind,
    /// Base URL for SABnzbd/qBittorrent or full endpoint URL for Webhook.
    pub url: String,
    /// SABnzbd API key.
    #[serde(default)]
    pub api_key: Option<String>,
    /// qBittorrent WebUI username (optional if IP-whitelisted).
    #[serde(default)]
    pub username: Option<String>,
    /// qBittorrent WebUI password.
    #[serde(default)]
    pub password: Option<String>,
    /// Optional default category sent to SABnzbd or qBittorrent.
    #[serde(default)]
    pub category: Option<String>,
    /// Optional tags sent to qBittorrent (comma-joined).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional paused/stopped state for qBittorrent additions.
    #[serde(default)]
    pub paused: bool,
    /// When true, blip downloads the `.nzb` or `.torrent` bytes and uploads them directly
    /// instead of passing the remote URL to the downloader.
    #[serde(default)]
    pub proxy_fetch: bool,
    /// Optional custom HTTP headers (for Webhook targets).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Contextual payload kinds this target applies to; when empty, uses kind-specific defaults.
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

impl DeclarativeTarget {
    pub fn effective_payload_kinds(&self) -> Vec<PayloadKind> {
        if self.payload_kinds.is_empty() {
            self.kind.default_payload_kinds()
        } else {
            self.payload_kinds.clone()
        }
    }

    pub fn matches_entry(&self, payload_kind: PayloadKind, watchlist_tag: Option<&str>) -> bool {
        if !self.enabled {
            return false;
        }
        let kinds = self.effective_payload_kinds();
        if !kinds.contains(&payload_kind) {
            return false;
        }
        if !self.watchlist_tags.is_empty() {
            let Some(tag) = watchlist_tag else {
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

fn default_true() -> bool {
    true
}

impl AppConfig {
    /// Assembles configuration across multiple layered sources using `Figment`:
    /// 1. Application struct defaults
    /// 2. Zero or more config files / `conf.d` directories (`--config`, `BLIP_CONFIG`, or default paths),
    ///    combined via `admerge` so dictionaries deep-merge, later scalars override earlier ones,
    ///    and `watchlists` / `targets` arrays concatenate across `ConfigMap` + `Secret` files
    /// 3. Hierarchical `BLIP__<SECTION>__<KEY>` environment variables (e.g. `BLIP__POLLING__DEFAULT_INTERVAL_SECS=900`)
    /// 4. Top-level convenience environment aliases (`DATABASE_URL`, `BIND_ADDR`, `LOG_FORMAT`, `BLIP_WATCHLISTS`, `BLIP_TARGETS`, etc.)
    /// 5. `${VAR}` / `${VAR:-default}` placeholder expansion inside string fields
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

        // Hierarchical BLIP__<SECTION>__<KEY> environment variables (admerge appends arrays if set)
        figment = figment.admerge(Env::prefixed("BLIP__").split("__"));

        // Optional YAML/JSON watchlists array passed directly in BLIP_WATCHLISTS env secret
        if let Some(raw_wl) = non_empty_env("BLIP_WATCHLISTS") {
            let parsed: Vec<DeclarativeWatchlist> =
                serde_yaml_ng::from_str(&raw_wl).map_err(|e| {
                    anyhow::anyhow!("failed to parse BLIP_WATCHLISTS as YAML/JSON list: {e}")
                })?;
            figment = figment.admerge(Serialized::default("watchlists", parsed));
        }

        // Optional YAML/JSON targets array passed directly in BLIP_TARGETS env secret
        if let Some(raw_targets) = non_empty_env("BLIP_TARGETS") {
            let parsed: Vec<DeclarativeTarget> =
                serde_yaml_ng::from_str(&raw_targets).map_err(|e| {
                    anyhow::anyhow!("failed to parse BLIP_TARGETS as YAML/JSON list: {e}")
                })?;
            figment = figment.admerge(Serialized::default("targets", parsed));
        }

        let mut cfg: Self = figment
            .extract()
            .map_err(|e| anyhow::anyhow!("configuration error: {e}"))?;

        cfg.apply_legacy_env_aliases()?;
        cfg.expand_placeholders()?;
        cfg.validate()?;
        Ok(cfg)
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

        for target in &mut self.targets {
            target.url = expand_env_vars(&target.url)?;
            if let Some(ref key) = target.api_key {
                target.api_key = Some(expand_env_vars(key)?);
            }
            if let Some(ref user) = target.username {
                target.username = Some(expand_env_vars(user)?);
            }
            if let Some(ref pass) = target.password {
                target.password = Some(expand_env_vars(pass)?);
            }
            if let Some(ref cat) = target.category {
                target.category = Some(expand_env_vars(cat)?);
            }
            for val in target.headers.values_mut() {
                *val = expand_env_vars(val)?;
            }
        }
        Ok(())
    }

    /// Supports flat convenience env vars (e.g. CNPG's `DATABASE_URL`) alongside `BLIP__*`.
    fn apply_legacy_env_aliases(&mut self) -> anyhow::Result<()> {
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
        if let Some(v) = parse_opt_env::<usize>("RETENTION_MAX_ENTRIES")? {
            self.retention.max_entries_per_watchlist = v;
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
        if let Some(v) = non_empty_env("DEFAULT_SORT") {
            self.ui.default_sort = match v.to_ascii_lowercase().as_str() {
                "newest" | "published_desc" => EntrySortOrder::Newest,
                "oldest" | "published_asc" => EntrySortOrder::Oldest,
                "discovered_newest" | "discovered_desc" => EntrySortOrder::DiscoveredNewest,
                "discovered_oldest" | "discovered_asc" => EntrySortOrder::DiscoveredOldest,
                _ => anyhow::bail!(
                    "invalid DEFAULT_SORT '{v}' (expected 'newest', 'oldest', 'discovered_newest', or 'discovered_oldest')"
                ),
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
        self.retention.max_entries_per_watchlist = self.retention.max_entries_per_watchlist.max(1);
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

        let mut seen_target_ids = HashSet::new();
        for (idx, target) in self.targets.iter_mut().enumerate() {
            target.id = target.id.trim().to_string();
            target.name = target.name.trim().to_string();
            target.url = target.url.trim().to_string();

            if target.id.is_empty() {
                anyhow::bail!("declarative targets[{idx}] id cannot be empty");
            }
            if !seen_target_ids.insert(target.id.clone()) {
                anyhow::bail!("duplicate declarative target id '{}'", target.id);
            }
            if target.name.is_empty() {
                anyhow::bail!("declarative targets[{idx}] name cannot be empty");
            }
            let parsed = url::Url::parse(&target.url).map_err(|e| {
                anyhow::anyhow!(
                    "invalid URL in declarative targets[{idx}] ('{}'): {e}",
                    target.id
                )
            })?;
            if !matches!(parsed.scheme(), "http" | "https") {
                anyhow::bail!(
                    "declarative targets[{idx}] ('{}') URL must use http or https scheme",
                    target.id
                );
            }
            if target.kind == TargetKind::Sabnzbd
                && target
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_none()
            {
                anyhow::bail!(
                    "declarative targets[{idx}] ('{}') of kind 'sabnzbd' requires api_key",
                    target.id
                );
            }
        }
        Ok(())
    }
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
