use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Json, Serialized, Toml};
use regex::Regex;

use crate::domain::clean_opt_str;

use super::AppConfig;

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
