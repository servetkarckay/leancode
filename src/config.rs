use crate::util::{atomic_write, ensure_dir, env_truthy, parse_bool, read_json, state_dir, write_json};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::env;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompressConfig {
    pub enabled: bool,
    pub tool_output: bool,
    pub min_chars: usize,
    pub max_output_chars: usize,
    pub max_store_bytes: u64,
    /// Minimum character saving required before a compressed form replaces the
    /// original output (absolute floor).
    #[serde(default)]
    pub min_saving_chars: usize,
    /// Minimum saving expressed as a percentage of the original length
    /// (0-90). Compression only applies when both floors are met.
    #[serde(default)]
    pub min_saving_ratio: u32,
}

impl Default for CompressConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            tool_output: true,
            min_chars: 1500,
            max_output_chars: 12000,
            max_store_bytes: 256 * 1024 * 1024,
            min_saving_chars: 0,
            min_saving_ratio: 5,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub default_mode: String,
    pub voice_reinforce: bool,
    pub compress: CompressConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            default_mode: "lean".to_string(),
            voice_reinforce: true,
            compress: CompressConfig::default(),
        }
    }
}

pub fn config_path() -> PathBuf {
    state_dir().join("config.json")
}

pub fn canonical_default_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "disabled" => Some("off"),
        "lean" | "on" | "terse" | "default" | "brief" => Some("lean"),
        "minimal" | "yagni" | "smallest" | "ponytail" | "lazy" => Some("minimal"),
        "ultra" | "max" | "maximum" | "aggressive" => Some("ultra"),
        _ => None,
    }
}

fn normalize(mut config: Config) -> Config {
    config.default_mode = canonical_default_mode(&config.default_mode)
        .unwrap_or("lean")
        .to_string();
    if config.compress.min_chars < 100 {
        config.compress.min_chars = 100;
    }
    if config.compress.max_output_chars < 500 {
        config.compress.max_output_chars = 500;
    }
    if config.compress.max_store_bytes < 4096 {
        config.compress.max_store_bytes = 4096;
    }
    config.compress.min_saving_ratio = config.compress.min_saving_ratio.min(90);
    config.compress.min_saving_chars = config
        .compress
        .min_saving_chars
        .min(config.compress.max_output_chars);
    config
}

fn merge_file(raw: Value, config: &mut Config) -> Result<()> {
    let object = raw
        .as_object()
        .ok_or_else(|| anyhow!("config.json must contain a JSON object"))?;
    if let Some(v) = object.get("enabled").and_then(Value::as_bool) {
        config.enabled = v;
    }
    if let Some(v) = object.get("default_mode").and_then(Value::as_str) {
        config.default_mode = v.to_string();
    }
    if let Some(v) = object.get("voice_reinforce").and_then(Value::as_bool) {
        config.voice_reinforce = v;
    }
    if let Some(compress) = object.get("compress") {
        let c = compress
            .as_object()
            .ok_or_else(|| anyhow!("compress must be a JSON object"))?;
        if let Some(v) = c.get("enabled").and_then(Value::as_bool) {
            config.compress.enabled = v;
        }
        if let Some(v) = c.get("tool_output").and_then(Value::as_bool) {
            config.compress.tool_output = v;
        }
        if let Some(v) = c.get("min_chars").and_then(Value::as_u64) {
            config.compress.min_chars = v as usize;
        }
        if let Some(v) = c.get("max_output_chars").and_then(Value::as_u64) {
            config.compress.max_output_chars = v as usize;
        }
        if let Some(v) = c.get("max_store_bytes").and_then(Value::as_u64) {
            config.compress.max_store_bytes = v;
        }
        if let Some(v) = c.get("min_saving_chars").and_then(Value::as_u64) {
            config.compress.min_saving_chars = v as usize;
        }
        if let Some(v) = c.get("min_saving_ratio").and_then(Value::as_u64) {
            config.compress.min_saving_ratio = v.min(90) as u32;
        }
    }
    Ok(())
}

pub fn load_config() -> Config {
    let mut config = Config::default();
    if let Some(raw) = read_json(&config_path()) {
        let _ = merge_file(raw, &mut config);
    }
    if let Ok(v) = env::var("LEANCODE_DEFAULT_MODE") {
        if let Some(mode) = canonical_default_mode(&v) {
            config.default_mode = mode.to_string();
        }
    }
    if let Ok(v) = env::var("LEANCODE_MODE") {
        if let Some(mode) = canonical_default_mode(&v) {
            config.default_mode = mode.to_string();
        }
    }
    if env_truthy("LEANCODE_DISABLE") {
        config.enabled = false;
    }
    if let Ok(v) = env::var("LEANCODE_COMPRESS") {
        if let Some(flag) = parse_bool(&v) {
            config.compress.enabled = flag;
        }
    }
    if let Ok(v) = env::var("LEANCODE_MIN_CHARS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            config.compress.min_chars = n;
        }
    }
    if let Ok(v) = env::var("LEANCODE_MAX_OUTPUT_CHARS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            config.compress.max_output_chars = n;
        }
    }
    if let Ok(v) = env::var("LEANCODE_MAX_STORE_BYTES") {
        if let Ok(n) = v.trim().parse::<u64>() {
            config.compress.max_store_bytes = n;
        }
    }
    if let Ok(v) = env::var("LEANCODE_VOICE_REINFORCE") {
        if let Some(flag) = parse_bool(&v) {
            config.voice_reinforce = flag;
        }
    }
    if let Ok(v) = env::var("LEANCODE_MIN_SAVING_CHARS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            config.compress.min_saving_chars = n;
        }
    }
    if let Ok(v) = env::var("LEANCODE_MIN_SAVING_RATIO") {
        if let Ok(n) = v.trim().parse::<u32>() {
            config.compress.min_saving_ratio = n.min(90);
        }
    }
    normalize(config)
}

pub fn write_config_file(config: &Config) -> Result<()> {
    let path = config_path();
    let _lock = crate::util::lock_file(&path)?;
    let value = serde_json::to_value(config)?;
    write_json(&path, &value)
}

pub fn init_config() -> Result<bool> {
    let dir = state_dir();
    ensure_dir(&dir)?;
    ensure_dir(&dir.join("blobs"))?;
    ensure_dir(&dir.join("sessions"))?;
    let path = config_path();
    if path.exists() {
        return Ok(false);
    }
    let mut bytes = serde_json::to_vec_pretty(&Config::default())?;
    bytes.push(b'\n');
    let _lock = crate::util::lock_file(&path)?;
    atomic_write(&path, &bytes)?;
    Ok(true)
}

pub fn config_to_json(config: &Config) -> Value {
    serde_json::to_value(config).unwrap_or_else(|_| json!({}))
}

pub fn get_key(config: &Config, key: &str) -> Result<Value> {
    let value = serde_json::to_value(config)?;
    let normalized = match key {
        "mode" => "default_mode",
        "min_chars" => "compress.min_chars",
        "max_output_chars" => "compress.max_output_chars",
        "max_store_bytes" => "compress.max_store_bytes",
        "min_saving" => "compress.min_saving_ratio",
        other => other,
    };
    let mut current = &value;
    for part in normalized.split('.') {
        current = current
            .get(part)
            .ok_or_else(|| anyhow!("unknown config key: {}", key))?;
    }
    Ok(current.clone())
}

pub fn set_key(key: &str, raw: &str) -> Result<()> {
    let mut config = load_config();
    let normalized = match key {
        "mode" => "default_mode",
        "min_chars" => "compress.min_chars",
        "max_output_chars" => "compress.max_output_chars",
        "max_store_bytes" => "compress.max_store_bytes",
        "min_saving" => "compress.min_saving_ratio",
        other => other,
    };
    match normalized {
        "enabled" => {
            config.enabled = parse_bool(raw).ok_or_else(|| anyhow!("expected true or false"))?;
        }
        "default_mode" => {
            config.default_mode = canonical_default_mode(raw)
                .ok_or_else(|| anyhow!("expected off, lean, minimal or ultra"))?
                .to_string();
        }
        "voice_reinforce" => {
            config.voice_reinforce =
                parse_bool(raw).ok_or_else(|| anyhow!("expected true or false"))?;
        }
        "compress.enabled" => {
            config.compress.enabled =
                parse_bool(raw).ok_or_else(|| anyhow!("expected true or false"))?;
        }
        "compress.tool_output" => {
            config.compress.tool_output =
                parse_bool(raw).ok_or_else(|| anyhow!("expected true or false"))?;
        }
        "compress.min_chars" => {
            config.compress.min_chars = raw
                .trim()
                .parse::<usize>()
                .context("expected a non-negative integer")?;
        }
        "compress.max_output_chars" => {
            config.compress.max_output_chars = raw
                .trim()
                .parse::<usize>()
                .context("expected a non-negative integer")?;
        }
        "compress.max_store_bytes" => {
            config.compress.max_store_bytes = raw
                .trim()
                .parse::<u64>()
                .context("expected a non-negative integer")?;
        }
        "compress.min_saving_chars" => {
            config.compress.min_saving_chars = raw
                .trim()
                .parse::<usize>()
                .context("expected a non-negative integer")?;
        }
        "compress.min_saving_ratio" => {
            let ratio = raw
                .trim()
                .parse::<u32>()
                .context("expected a percentage between 0 and 90")?;
            if ratio > 90 {
                bail!("min_saving_ratio must be 0-90");
            }
            config.compress.min_saving_ratio = ratio;
        }
        _ => bail!("unknown config key: {}", key),
    }
    config = normalize(config);
    write_config_file(&config)
}

pub fn unset_key(key: &str) -> Result<()> {
    let defaults = Config::default();
    let normalized = match key {
        "mode" => "default_mode",
        "min_chars" => "compress.min_chars",
        "max_output_chars" => "compress.max_output_chars",
        "max_store_bytes" => "compress.max_store_bytes",
        "min_saving" => "compress.min_saving_ratio",
        other => other,
    };
    let mut config = load_config();
    match normalized {
        "enabled" => config.enabled = defaults.enabled,
        "default_mode" => config.default_mode = defaults.default_mode,
        "voice_reinforce" => config.voice_reinforce = defaults.voice_reinforce,
        "compress.enabled" => config.compress.enabled = defaults.compress.enabled,
        "compress.tool_output" => config.compress.tool_output = defaults.compress.tool_output,
        "compress.min_chars" => config.compress.min_chars = defaults.compress.min_chars,
        "compress.max_output_chars" => {
            config.compress.max_output_chars = defaults.compress.max_output_chars
        }
        "compress.max_store_bytes" => {
            config.compress.max_store_bytes = defaults.compress.max_store_bytes
        }
        "compress.min_saving_chars" => {
            config.compress.min_saving_chars = defaults.compress.min_saving_chars
        }
        "compress.min_saving_ratio" => {
            config.compress.min_saving_ratio = defaults.compress.min_saving_ratio
        }
        _ => bail!("unknown config key: {}", key),
    }
    config = normalize(config);
    write_config_file(&config)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_default_mode_accepts_the_documented_set() {
        for raw in ["off", "lean", "minimal", "ultra", "ponytail", "yagni"] {
            assert!(canonical_default_mode(raw).is_some(), "{} should be valid", raw);
        }
        assert!(canonical_default_mode("wat").is_none());
    }

    #[test]
    fn merge_file_normalizes_nested_keys() {
        let raw = serde_json::json!({
            "enabled": false,
            "default_mode": "PONYTAIL",
            "voice_reinforce": false,
            "compress": {
                "enabled": false,
                "tool_output": false,
                "min_chars": 10,
                "max_output_chars": 1,
                "max_store_bytes": 1,
                "min_saving_chars": 9,
                "min_saving_ratio": 200
            }
        });
        let mut config = Config::default();
        merge_file(raw, &mut config).unwrap();
        let config = normalize(config);
        assert_eq!(config.default_mode, "minimal");
        assert_eq!(config.compress.min_chars, 100);
        assert_eq!(config.compress.max_output_chars, 500);
        assert_eq!(config.compress.max_store_bytes, 4096);
        assert_eq!(config.compress.min_saving_ratio, 90);
        assert_eq!(config.compress.min_saving_chars, 9);
    }

    #[test]
    fn env_overrides_beat_file_and_defaults() {
        // Layered resolution: defaults < config file < environment.
        let mut config = Config::default();
        merge_file(
            serde_json::json!({"default_mode": "ultra", "compress": {"min_chars": 900}}),
            &mut config,
        )
        .unwrap();
        assert_eq!(config.default_mode, "ultra");
        // The env layer (mirrored here from load_config) wins over the file.
        if let Some(mode) = canonical_default_mode("minimal") {
            config.default_mode = mode.to_string();
        }
        if let Ok(n) = "420".parse::<usize>() {
            config.compress.min_chars = n;
        }
        let config = normalize(config);
        assert_eq!(config.default_mode, "minimal");
        assert_eq!(config.compress.min_chars, 420);
    }

    #[test]
    fn get_key_supports_aliases() {
        let config = Config::default();
        assert_eq!(get_key(&config, "mode").unwrap(), "lean");
        assert_eq!(get_key(&config, "min_saving").unwrap(), 5);
        assert_eq!(get_key(&config, "compress.min_saving_chars").unwrap(), 0);
    }
}
