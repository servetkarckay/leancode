use crate::util::{atomic_write, ensure_dir, read_json, sha256_hex, state_dir, unix_now, write_json};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

pub const HANDLE_PREFIX: &str = "lc1:";

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Stats {
    pub outputs_compressed: u64,
    pub chars_before: u64,
    pub chars_after: u64,
    pub est_tokens_before: u64,
    pub est_tokens_after: u64,
    pub bytes_stored: u64,
    pub retrievals: u64,
    #[serde(default)]
    pub blobs_evicted: u64,
    pub by_type: BTreeMap<String, u64>,
    pub updated_at: i64,
}

impl Stats {
    pub fn record_compression(
        &mut self,
        kind: &str,
        before_chars: usize,
        after_chars: usize,
        stored_bytes: usize,
    ) {
        self.outputs_compressed += 1;
        self.chars_before += before_chars as u64;
        self.chars_after += after_chars as u64;
        self.est_tokens_before += estimate_tokens_chars(before_chars) as u64;
        self.est_tokens_after += estimate_tokens_chars(after_chars) as u64;
        self.bytes_stored += stored_bytes as u64;
        *self.by_type.entry(kind.to_string()).or_insert(0) += 1;
        self.updated_at = unix_now();
    }
}

pub fn estimate_tokens_chars(chars: usize) -> usize {
    (chars + 3) / 4
}

pub fn estimate_tokens(text: &str) -> usize {
    estimate_tokens_chars(text.chars().count())
}

pub fn stats_path() -> PathBuf {
    state_dir().join("stats.json")
}

pub fn load_stats() -> Stats {
    read_json(&stats_path())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Read-modify-write `stats.json` under an exclusive file lock so parallel
/// sessions cannot overwrite each other's counters.
pub fn update_stats<T>(f: impl FnOnce(&mut Stats) -> T) -> Result<T> {
    let path = stats_path();
    let _lock = crate::util::lock_file(&path)?;
    let mut stats = read_json(&path)
        .and_then(|v| serde_json::from_value::<Stats>(v).ok())
        .unwrap_or_default();
    let result = f(&mut stats);
    stats.updated_at = unix_now();
    let value = serde_json::to_value(&stats)?;
    write_json(&path, &value)?;
    Ok(result)
}

pub fn blob_dir() -> PathBuf {
    state_dir().join("blobs")
}

pub fn handle_for(bytes: &[u8]) -> String {
    format!("{}{}", HANDLE_PREFIX, sha256_hex(bytes))
}

fn validate_hex(hex: &str) -> Result<()> {
    if hex.is_empty() || hex.len() > 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid LeanCode handle: expected {} followed by 8-64 hex characters", HANDLE_PREFIX);
    }
    Ok(())
}

pub fn handle_hex(handle: &str) -> Result<String> {
    let trimmed = handle.trim();
    let hex = trimmed
        .strip_prefix(HANDLE_PREFIX)
        .ok_or_else(|| anyhow!("invalid LeanCode handle: expected prefix {}", HANDLE_PREFIX))?;
    let hex = hex.to_ascii_lowercase();
    validate_hex(&hex)?;
    Ok(hex)
}

pub fn store_blob(bytes: &[u8], max_store_bytes: u64) -> Result<String> {
    ensure_dir(&blob_dir())?;
    let handle = handle_for(bytes);
    let hex = handle.trim_start_matches(HANDLE_PREFIX);
    let path = blob_dir().join(hex);
    if !path.exists() {
        atomic_write(&path, bytes)?;
    }
    let evicted = prune_store(max_store_bytes, hex, false);
    if evicted > 0 {
        let evicted = evicted as u64;
        let _ = update_stats(|stats| {
            stats.blobs_evicted += evicted;
        });
    }
    Ok(handle)
}

/// Least-recently-used eviction: when the blob store exceeds
/// `max_store_bytes`, blobs with the oldest modification time are removed
/// first (the just-stored blob is always kept). Returns the eviction count.
fn prune_store(max_store_bytes: u64, keep_hex: &str, dry_run: bool) -> usize {
    let dir = blob_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut items: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        total = total.saturating_add(meta.len());
        items.push((modified, meta.len(), path));
    }
    if total <= max_store_bytes {
        return 0;
    }
    items.sort_by_key(|(modified, _, _)| *modified);
    let mut evicted = 0usize;
    for (_, len, path) in items {
        if total <= max_store_bytes {
            break;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(keep_hex) {
            continue;
        }
        if dry_run {
            total = total.saturating_sub(len);
            evicted += 1;
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            evicted += 1;
        }
    }
    evicted
}

/// Total bytes and file count of the blob store.
pub fn store_usage() -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    if let Ok(entries) = fs::read_dir(blob_dir()) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    bytes = bytes.saturating_add(meta.len());
                    files += 1;
                }
            }
        }
    }
    (bytes, files)
}

/// Force a pruning pass against the configured quota (used by `leancode gc`).
pub fn gc_blobs(max_store_bytes: u64, dry_run: bool) -> Result<usize> {
    ensure_dir(&blob_dir())?;
    Ok(prune_store(max_store_bytes, "", dry_run))
}

pub fn resolve_blob(handle: &str) -> Result<PathBuf> {
    let hex = handle_hex(handle)?;
    let dir = blob_dir();
    let exact = dir.join(&hex);
    if exact.is_file() {
        return Ok(exact);
    }
    if hex.len() < 64 {
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut matches = Vec::new();
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if name.starts_with(&hex) && entry.path().is_file() {
                        matches.push(entry.path());
                    }
                }
            }
            if matches.len() == 1 {
                return Ok(matches.remove(0));
            }
            if matches.len() > 1 {
                bail!("handle prefix matches more than one stored output; use more hex characters");
            }
        }
    }
    bail!("no stored output found for handle {}", handle)
}

pub fn retrieve_bytes(handle: &str) -> Result<Vec<u8>> {
    let path = resolve_blob(handle)?;
    let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    // Rewrite the blob in place (same bytes) to bump its modification time so
    // LRU eviction keeps recently retrieved outputs.
    let _ = atomic_write(&path, &bytes);
    let _ = update_stats(|stats| {
        stats.retrievals += 1;
    });
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    // Env vars are process-global; serialize tests that need a temp home.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn with_temp_home(tag: &str) -> (MutexGuard<'static, ()>, PathBuf) {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir =
            std::env::temp_dir().join(format!("leancode-test-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("LEANCODE_HOME", &dir);
        (guard, dir)
    }

    #[test]
    fn validates_handles() {
        assert!(handle_hex("lc1:").is_err());
        assert!(handle_hex("lc1:zz").is_err());
        assert!(handle_hex("not-a-handle").is_err());
        let hex = handle_hex("lc1:ABCDEF01").unwrap();
        assert_eq!(hex, "abcdef01");
    }

    #[test]
    fn stores_and_resolves_exact_and_prefix() {
        let (_guard, _dir) = with_temp_home("store-resolve");
        let bytes = b"example terminal output for lean code tests";
        let handle = handle_for(bytes);
        let stored = store_blob(bytes, u64::MAX).unwrap();
        assert_eq!(stored, handle);
        assert_eq!(
            resolve_blob(&handle).unwrap(),
            blob_dir().join(&handle[HANDLE_PREFIX.len()..])
        );
        let prefix = &handle[HANDLE_PREFIX.len()..HANDLE_PREFIX.len() + 12];
        let resolved = resolve_blob(&format!("{}{}", HANDLE_PREFIX, prefix)).unwrap();
        assert_eq!(
            resolved.file_name().unwrap().to_str().unwrap(),
            &handle[HANDLE_PREFIX.len()..]
        );
    }

    #[test]
    fn ambiguous_prefix_is_rejected() {
        let (_guard, _dir) = with_temp_home("store-ambiguous");
        let base = b"alpha blob for prefix test leancode".to_vec();
        let a = store_blob(&base, u64::MAX).unwrap();
        let hex_a = a[HANDLE_PREFIX.len()..].to_string();
        // Probe variants until one shares at least 8 hex characters with `a`.
        for i in 1..100_000usize {
            let text = format!("{} variant {}", String::from_utf8_lossy(&base), i);
            let handle = handle_for(text.as_bytes());
            let hex = &handle[HANDLE_PREFIX.len()..];
            let shared = hex
                .bytes()
                .zip(hex_a.bytes())
                .take_while(|(x, y)| x == y)
                .count();
            if shared >= 2 {
                store_blob(text.as_bytes(), u64::MAX).unwrap();
                let prefix = format!("{}{}", HANDLE_PREFIX, &hex_a[..shared]);
                let err = resolve_blob(&prefix).unwrap_err().to_string();
                assert!(err.contains("more than one"), "unexpected error: {err}");
                return;
            }
        }
        panic!("no shared hex prefix found within 100k probes");
    }

    #[test]
    fn evicts_least_recently_used_blobs() {
        let (_guard, _dir) = with_temp_home("store-evict");
        let old = store_blob(b"old blob that should be evicted leancode", u64::MAX).unwrap();
        let keep = store_blob(b"new blob that must survive leancode", 60).unwrap();
        // The 60-byte quota forces eviction of the oldest blob; the blob just
        // stored is always kept.
        assert!(resolve_blob(&keep).is_ok());
        assert!(resolve_blob(&old).is_err(), "oldest blob should have been evicted");
        let stats = load_stats();
        assert!(stats.blobs_evicted >= 1);
    }

    #[test]
    fn gc_blobs_reports_usage() {
        let (_guard, _dir) = with_temp_home("store-gc");
        store_blob(b"gc usage blob leancode", u64::MAX).unwrap();
        let (bytes, files) = store_usage();
        assert!(bytes > 0 && files == 1);
        assert_eq!(gc_blobs(u64::MAX, false).unwrap(), 0);
    }
}
