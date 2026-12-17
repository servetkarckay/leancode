#[macro_use]
mod util;
mod compress;
mod config;
mod hook;
mod mode;
mod store;

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use config::{
    canonical_default_mode, config_to_json, get_key, init_config, load_config, set_key, unset_key,
};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use store::{load_stats, retrieve_bytes};
use util::{ensure_dir, state_dir, unix_now};

#[derive(Parser, Debug)]
#[command(
    name = "leancode",
    version,
    about = "LeanCode: terse agent voice and recoverable tool-output trimming for OpenCode"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// OpenCode hook dispatcher (JSON stdin -> JSON stdout, fail open)
    Hook {
        #[arg(long, default_value = "opencode")]
        host: String,
    },
    /// Inspect or change LeanCode voice mode
    Mode {
        #[command(subcommand)]
        command: Option<ModeCommands>,
        /// Session identifier for per-session mode
        #[arg(long)]
        session: Option<String>,
        /// Working directory recorded with the session
        #[arg(long)]
        cwd: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Compress text from stdin or a file and store the exact original
    Compress {
        /// Input file (default: stdin)
        #[arg(long)]
        file: Option<PathBuf>,
        /// Force content type: json, log, diff, terminal, test-report, code, search, table, text
        #[arg(long = "type", value_name = "KIND")]
        kind: Option<String>,
        /// Print only the compressed/unchanged output (default)
        #[arg(long)]
        quiet: bool,
    },
    /// Retrieve the exact original bytes stored for a handle
    Retrieve {
        /// Handle returned by compression, for example lc1:<sha256>
        handle: String,
    },
    /// Show compression statistics
    Stats {
        #[arg(long)]
        json: bool,
    },
    /// Enforce the blob-store quota and report blob usage
    Gc {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Install the embedded OpenCode plugin files and register the plugin
    InstallPlugin {
        #[arg(long)]
        config_dir: Option<PathBuf>,
        #[arg(long)]
        no_link: bool,
    },
    /// Inspect or update configuration
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    /// Show effective configuration, mode and statistics
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Check installation and configuration health
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Create the state directory and default configuration
    Init,
    /// Print version
    Version,
}

#[derive(Subcommand, Debug)]
enum ModeCommands {
    /// Set a mode: off, lean, minimal or ultra
    Set {
        mode: String,
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        cwd: Option<String>,
    },
    /// Show current mode
    Status {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ConfigCommands {
    /// Show all configuration values
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Get one dotted key
    Get { key: String },
    /// Set one dotted key
    Set { key: String, value: String },
    /// Reset one dotted key to its default
    Unset { key: String },
}

fn print_json(value: &Value) -> Result<()> {
    crate::outln!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn run_mode(
    command: Option<ModeCommands>,
    session: Option<String>,
    cwd: Option<String>,
    json_flag: bool,
) -> Result<()> {
    match command {
        Some(ModeCommands::Set { mode, session, cwd }) => {
            let Some(session) = session else {
                let canonical = canonical_default_mode(&mode)
                    .ok_or_else(|| anyhow!("expected off, lean, minimal or ultra"))?;
                set_key("default_mode", canonical)?;
                crate::outln!("LeanCode default mode: {}", canonical);
                return Ok(());
            };
            let out = hook::set_mode_for_session(&session, cwd.as_deref(), &mode);
            print_json(&out)
        }
        Some(ModeCommands::Status { session, cwd, json }) => {
            show_mode(session.as_deref(), cwd.as_deref(), json || json_flag)
        }
        None => show_mode(session.as_deref(), cwd.as_deref(), json_flag),
    }
}

fn show_mode(session: Option<&str>, cwd: Option<&str>, json: bool) -> Result<()> {
    let value = hook::mode_show_json(session, cwd);
    if json {
        return print_json(&value);
    }
    crate::outln!("default mode: {}", value["default_mode"].as_str().unwrap_or("lean"));
    if let Some(mode) = value["session_mode"].as_str() {
        crate::outln!("session mode: {}", mode);
    } else if session.is_some() {
        crate::outln!("session mode: unset (uses default on start)");
    }
    crate::outln!("available modes: off, lean, minimal, ultra");
    Ok(())
}

fn run_compress(file: Option<PathBuf>, kind: Option<String>) -> Result<()> {
    let config = load_config();
    let input = match file {
        Some(path) => fs::read_to_string(&path)
            .with_context(|| format!("read input file {}", path.display()))?,
        None => {
            let mut raw = Vec::new();
            io::stdin().read_to_end(&mut raw)?;
            String::from_utf8(raw).context("input must be valid UTF-8")?
        }
    };
    if !config.enabled || !config.compress.enabled {
        crate::out!("{}", input);
        return Ok(());
    }
    let outcome = compress::compress_output(&input, kind.as_deref(), &config.compress);
    match outcome {
        Some(result) => {
            crate::out!("{}", result.output);
            Ok(())
        }
        None => {
            crate::out!("{}", input);
            Ok(())
        }
    }
}

fn run_retrieve(handle: &str) -> Result<()> {
    let bytes = retrieve_bytes(handle)?;
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    lock.write_all(&bytes)?;
    lock.flush()?;
    Ok(())
}

const EMBEDDED_PLUGIN: &str = include_str!("../integrations/opencode/plugin/index.ts");
const EMBEDDED_COMMAND: &str = include_str!("../integrations/opencode/commands/leancode.md");
const EMBEDDED_SKILL: &str = include_str!("../integrations/opencode/skills/leancode/SKILL.md");

fn default_config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("OPENCODE_CONFIG_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    util::home_dir().join(".config").join("opencode")
}

fn run_gc(json: bool, dry_run: bool) -> Result<()> {
    let config = load_config();
    let quota = config.compress.max_store_bytes;
    let (bytes_before, files_before) = store::store_usage();
    let evicted = store::gc_blobs(quota, dry_run)?;
    if !dry_run && evicted > 0 {
        let evicted = evicted as u64;
        store::update_stats(|stats| {
            stats.blobs_evicted += evicted;
        })
        .ok();
    }
    let (bytes_after, files_after) = store::store_usage();
    let stats = store::load_stats();
    let report = json!({
        "quota_bytes": quota,
        "dry_run": dry_run,
        "bytes_before": bytes_before,
        "bytes_after": bytes_after,
        "files_before": files_before,
        "files_after": files_after,
        "evicted": evicted,
        "blobs_evicted_total": stats.blobs_evicted,
    });
    if json {
        return print_json(&report);
    }
    crate::outln!(
        "blob store: {} bytes across {} files (quota {} bytes)",
        bytes_after, files_after, quota
    );
    crate::outln!(
        "{} blobs ({} bytes freed); total evictions recorded: {}",
        if dry_run { "would evict" } else { "evicted" },
        bytes_before.saturating_sub(bytes_after),
        stats.blobs_evicted
    );
    Ok(())
}

fn cmd_install_plugin(config_dir: Option<PathBuf>, no_link: bool) -> Result<()> {
    let config_dir = config_dir
        .map(|p| fs::canonicalize(&p).unwrap_or(p))
        .unwrap_or_else(default_config_dir);
    let plugin_dir = config_dir.join("leancode").join("plugin");
    let command_path = config_dir.join("commands").join("leancode.md");
    let skill_path = config_dir.join("skills").join("leancode").join("SKILL.md");
    for dir in [
        plugin_dir.clone(),
        command_path.parent().unwrap().to_path_buf(),
        skill_path.parent().unwrap().to_path_buf(),
    ] {
        ensure_dir(&dir)?;
    }
    for (path, bytes) in [
        (plugin_dir.join("index.ts"), EMBEDDED_PLUGIN.as_bytes()),
        (command_path.clone(), EMBEDDED_COMMAND.as_bytes()),
        (skill_path.clone(), EMBEDDED_SKILL.as_bytes()),
    ] {
        fs::write(&path, bytes).with_context(|| format!("write {}", path.display()))?;
    }
    crate::outln!("installed OpenCode plugin files under {}", config_dir.display());

    // Install the running binary into <config>/bin/leancode when possible.
    let exe = std::env::current_exe().ok();
    let global_bin = config_dir.join("bin").join("leancode");
    if let Some(exe) = &exe {
        ensure_dir(&global_bin.parent().unwrap().to_path_buf())?;
        let same = fs::canonicalize(exe).ok() == fs::canonicalize(&global_bin).ok()
            && fs::canonicalize(&global_bin).is_ok();
        if !same {
            let bytes = fs::read(exe)?;
            let _lock = util::lock_file(&global_bin)?;
            util::atomic_write(&global_bin, &bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&global_bin, fs::Permissions::from_mode(0o755));
            }
            crate::outln!("installed binary to {}", global_bin.display());
        }
    }

    // Register the plugin in opencode.json, preserving all existing entries.
    let config_path = config_dir.join("opencode.json");
    let _lock = util::lock_file(&config_path)?;
    let original_text = match fs::read_to_string(&config_path) {
        Ok(t) => Some(t),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    let mut cfg_value: Value = match &original_text {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(text)
            .map_err(|err| anyhow!("cannot parse {}: {err}", config_path.display()))?,
        _ => json!({}),
    };
    if !cfg_value.is_object() {
        anyhow::bail!("{} must contain a JSON object", config_path.display());
    }
    let plugin_entry = plugin_dir.to_string_lossy().to_string();
    let mut changed = false;
    {
        let obj = cfg_value.as_object_mut().unwrap();
        let plugins = obj
            .entry("plugins")
            .or_insert_with(|| Value::Array(Vec::new()));
        if !plugins.is_array() {
            anyhow::bail!(
                "{} has a non-array \"plugins\" field; refusing to overwrite",
                config_path.display()
            );
        }
        let arr = plugins.as_array_mut().unwrap();
        if !arr.iter().any(|v| v.as_str() == Some(plugin_entry.as_str())) {
            arr.push(json!(plugin_entry));
            changed = true;
        }
    }
    if changed {
        if let Some(text) = &original_text {
            let backup = config_dir.join("opencode.json.bak");
            util::atomic_write(&backup, text.as_bytes())?;
            crate::outln!("backed up existing config to {}", backup.display());
        }
        let mut bytes = serde_json::to_vec_pretty(&cfg_value)?;
        bytes.push(b'\n');
        util::atomic_write(&config_path, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600));
        }
        crate::outln!("registered plugin in {}", config_path.display());
    } else {
        crate::outln!("plugin already registered in {}", config_path.display());
    }

    // Best-effort PATH symlink with a clear fallback message.
    #[cfg(unix)]
    if !no_link {
        let link = Path::new("/usr/local/bin/leancode");
        let dir = Path::new("/usr/local/bin");
        let dir_writable = fs::metadata(dir)
            .map(|m| m.is_dir() && !m.permissions().readonly())
            .unwrap_or(false);
        let mut linked = false;
        if dir_writable {
            let attempt = || -> std::io::Result<()> {
                match fs::symlink_metadata(link) {
                    Ok(meta) if meta.file_type().is_symlink() || meta.is_file() => {
                        let _ = fs::remove_file(link);
                    }
                    Ok(_) => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Other,
                            "existing path is not a file",
                        ))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                std::os::unix::fs::symlink(&global_bin, link)
            };
            if attempt().is_ok() {
                linked = true;
                crate::outln!("linked {}", link.display());
            }
        }
        if !linked {
            crate::outln!(
                "note: /usr/local/bin is not writable; symlink not installed. The binary remains at {}. Add its directory to PATH or run: sudo ln -sf {} {}",
                global_bin.display(),
                global_bin.display(),
                link.display()
            );
        }
    }
    let _ = init_config();
    Ok(())
}

fn run_stats(json: bool) -> Result<()> {
    let stats = load_stats();
    if json {
        return print_json(&serde_json::to_value(&stats)?);
    }
    let saved = stats
        .est_tokens_before
        .saturating_sub(stats.est_tokens_after);
    crate::outln!("outputs compressed: {}", stats.outputs_compressed);
    crate::outln!("chars: {} -> {}", stats.chars_before, stats.chars_after);
    crate::outln!(
        "tokens (estimated, local 4 chars/token): {} -> {} (delta {})",
        stats.est_tokens_before, stats.est_tokens_after, saved
    );
    crate::outln!("stored bytes: {}", stats.bytes_stored);
    crate::outln!("retrievals: {}", stats.retrievals);
    if !stats.by_type.is_empty() {
        let mut types: Vec<(&String, &u64)> = stats.by_type.iter().collect();
        types.sort_by_key(|(name, _)| (*name).clone());
        let rendered = types
            .iter()
            .map(|(name, count)| format!("{}={}", name, count))
            .collect::<Vec<_>>()
            .join(", ");
        crate::outln!("by type: {}", rendered);
    }
    Ok(())
}

fn config_get(key: &str) -> Result<()> {
    let config = load_config();
    let value = get_key(&config, key)?;
    match value {
        Value::String(s) => crate::outln!("{}", s),
        other => crate::outln!("{}", serde_json::to_string(&other)?),
    }
    Ok(())
}

fn run_config(command: ConfigCommands) -> Result<()> {
    match command {
        ConfigCommands::Show { .. } => {
            let config = load_config();
            print_json(&config_to_json(&config))
        }
        ConfigCommands::Get { key } => config_get(&key),
        ConfigCommands::Set { key, value } => {
            set_key(&key, &value)?;
            crate::outln!("updated {}", key);
            Ok(())
        }
        ConfigCommands::Unset { key } => {
            unset_key(&key)?;
            crate::outln!("reset {}", key);
            Ok(())
        }
    }
}

fn status_value() -> Value {
    let config = load_config();
    let stats = load_stats();
    json!({
        "state_directory": state_dir().display().to_string(),
        "config": config_to_json(&config),
        "stats": serde_json::to_value(&stats).unwrap_or_else(|_| json!({})),
        "estimated_tokens_saved": stats.est_tokens_before.saturating_sub(stats.est_tokens_after),
        "token_basis": "local 4 chars/token estimate; not provider usage"
    })
}

fn run_status(json_flag: bool) -> Result<()> {
    let value = status_value();
    if json_flag {
        return print_json(&value);
    }
    crate::outln!("state directory: {}", value["state_directory"].as_str().unwrap_or(""));
    crate::outln!(
        "default mode: {}",
        value["config"]["default_mode"].as_str().unwrap_or("lean")
    );
    crate::outln!(
        "enabled: {}  compress: {}",
        value["config"]["enabled"], value["config"]["compress"]["enabled"]
    );
    run_stats(false)
}

fn check_file_exists(path: &std::path::Path) -> Value {
    json!({
        "path": path.display().to_string(),
        "exists": path.exists()
    })
}

fn doctor_value() -> Value {
    let config = load_config();
    let state = state_dir();
    let writable = ensure_dir(&state).is_ok();
    let blobs_ok = state.join("blobs").exists() || ensure_dir(&state.join("blobs")).is_ok();
    let home = util::home_dir();
    let opencode_dir = std::env::var("OPENCODE_CONFIG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config").join("opencode"));
    let plugin_dir = opencode_dir.join("leancode").join("plugin");
    let plugin_entry = path_join_str(&plugin_dir);
    let json_path = opencode_dir.join("opencode.json");
    let registered = fs::read_to_string(&json_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.get("plugins").and_then(Value::as_array).map(|list| {
                list.iter().any(|item| {
                    item.as_str()
                        .map(|s| s == plugin_entry || s.ends_with("/leancode/plugin"))
                        .unwrap_or(false)
                })
            })
        })
        .unwrap_or(false);
    let binary = std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let binary_path = std::env::current_exe().ok();
    let binary_exec = binary_path
        .as_ref()
        .and_then(|p| fs::metadata(p).ok())
        .map(|m| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                let _ = m;
                true
            }
        })
        .unwrap_or(false);
    let plugin_file = plugin_dir.join("index.ts");
    let plugin_readable = fs::File::open(&plugin_file).is_ok();
    let (blob_bytes, blob_files) = store::store_usage();
    let state_mode = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(&state)
                .ok()
                .map(|m| format!("{:04o}", m.permissions().mode() & 0o777))
        }
        #[cfg(not(unix))]
        {
            None
        }
    };
    let disabled_reason = if util::env_truthy("LEANCODE_DISABLE") {
        Some("LEANCODE_DISABLE is set")
    } else if !config.enabled {
        Some("enabled=false in config")
    } else if !config.compress.enabled {
        Some("compress.enabled=false in config")
    } else {
        None
    };
    let checks = json!({
        "state_writable": writable,
        "blob_store_ready": blobs_ok,
        "config": check_file_exists(&config::config_path()),
        "plugin": {
            "path": path_join_str(&plugin_file),
            "exists": plugin_file.is_file(),
            "readable": plugin_readable,
            "ok": plugin_file.is_file() && plugin_readable,
        },
        "command": check_file_exists(&opencode_dir.join("commands").join("leancode.md")),
        "skill": check_file_exists(&opencode_dir.join("skills").join("leancode").join("SKILL.md")),
        "plugin_registered": {
            "path": json_path.display().to_string(),
            "registered": registered,
            "ok": registered,
            "detail": if registered { "plugin directory registered in opencode.json" } else { "run: leancode install-plugin" },
        },
        "binary_executable": {
            "path": binary,
            "ok": binary_exec,
        },
        "state_permissions": {
            "mode": state_mode,
            "ok": true,
        },
        "blob_usage": {
            "bytes": blob_bytes,
            "files": blob_files,
            "ok": true,
        },
        "disabled": {
            "reason": disabled_reason,
            "ok": true,
            "detail": disabled_reason.unwrap_or("no disabling settings active"),
        },
    });
    let all_ok = writable
        && blobs_ok
        && binary_exec
        && registered
        && plugin_file.is_file();
    json!({
        "ok": all_ok,
        "version": env!("CARGO_PKG_VERSION"),
        "binary": binary,
        "state_directory": state.display().to_string(),
        "config": config_to_json(&config),
        "checks": checks,
        "time": unix_now()
    })
}

fn path_join_str(path: &std::path::Path) -> String {
    path.display().to_string()
}

fn run_doctor(json_flag: bool) -> Result<()> {
    let value = doctor_value();
    if json_flag {
        return print_json(&value);
    }
    crate::outln!("LeanCode {} at {}", env!("CARGO_PKG_VERSION"), value["binary"]);
    crate::outln!("state directory: {}", value["state_directory"].as_str().unwrap_or(""));
    let checks = &value["checks"];
    let render = |name: &str, key: &str| {
        let item = &checks[key];
        let ok = item
            .as_bool()
            .or_else(|| item.get("ok").and_then(Value::as_bool))
            .or_else(|| item.get("exists").and_then(Value::as_bool))
            .unwrap_or(false);
        crate::outln!("{}: {}", name, if ok { "ok" } else { "missing" });
    };
    render("state writable", "state_writable");
    render("blob store", "blob_store_ready");
    render("binary executable", "binary_executable");
    render("config", "config");
    render("plugin", "plugin");
    render("command", "command");
    render("skill", "skill");
    render("plugin registered", "plugin_registered");
    let (blob_bytes, blob_files) = store::store_usage();
    crate::outln!(
        "blob usage: {} bytes across {} files (evictions recorded: {})",
        blob_bytes,
        blob_files,
        load_stats().blobs_evicted
    );
    if let Some(reason) = value["checks"]["disabled"]["reason"].as_str() {
        crate::outln!("note: compression/context disabled: {}", reason);
    }
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    let result: Result<()> = match cli.command {
        Commands::Hook { host } => {
            let code = hook::run_hook(&host);
            std::process::exit(code);
        }
        Commands::Mode { command, session, cwd, json } => run_mode(command, session, cwd, json),
        Commands::Compress { file, kind, quiet: _ } => run_compress(file, kind),
        Commands::Retrieve { handle } => run_retrieve(&handle),
        Commands::Stats { json } => run_stats(json),
        Commands::Gc { json, dry_run } => run_gc(json, dry_run),
        Commands::InstallPlugin { config_dir, no_link } => {
            cmd_install_plugin(config_dir, no_link)
        }
        Commands::Config { command } => run_config(command),
        Commands::Status { json } => run_status(json),
        Commands::Doctor { json } => run_doctor(json),
        Commands::Init => init_config().map(|created| {
            if created {
                crate::outln!("created {}", config::config_path().display());
            }
            crate::outln!("state directory ready at {}", state_dir().display());
        }),
        Commands::Version => {
            crate::outln!("leancode {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    };
    if let Err(error) = result {
        eprintln!("leancode: {:#}", error);
        std::process::exit(1);
    }
}
