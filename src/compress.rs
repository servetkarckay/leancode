use crate::store::{estimate_tokens, store_blob, update_stats};
use crate::util::{char_len, head_tail_chars};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct CompressionOutcome {
    pub output: String,
    pub kind: String,
    pub method: String,
    pub handle: String,
    pub lossless: bool,
    pub before_chars: usize,
    pub after_chars: usize,
    pub tokens_before: usize,
    pub tokens_after: usize,
}

fn ansi_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*(?:\x07|\x1b\\)").unwrap())
}

fn strip_ansi(text: &str) -> String {
    ansi_regex().replace_all(text, "").into_owned()
}

fn lines_of(text: &str) -> Vec<&str> {
    text.lines().collect()
}

fn lower_line_count(lines: &[&str]) -> usize {
    lines.iter().filter(|l| !l.trim().is_empty()).count()
}

fn looks_like_test_report(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("<testsuite") || lower.contains("<testcase") {
        return true;
    }
    let summary_re = Regex::new(
        r"(?i)\b\d+\s+(?:passed|failed|skipped|errors?)\b|\btest result:\s*(?:ok|failed)\b|\btests? run:\s*\d+",
    )
    .unwrap();
    if summary_re.is_match(&lower)
        && (lower.contains("failed") || lower.contains("assert") || lower.contains("error"))
    {
        return true;
    }
    if lower.contains("failure:") && lower.contains("assert") {
        return true;
    }
    if lower.contains("traceback (most recent call last)") && lower.contains("assert") {
        return true;
    }
    false
}

fn looks_like_diff(text: &str) -> bool {
    let has_header = text.contains("\ndiff --git ") || text.starts_with("diff --git ");
    let has_unified = (text.contains("\n--- ") || text.starts_with("--- "))
        && (text.contains("\n+++ ") || text.contains("+++ "));
    let has_hunk = text.contains("\n@@ ") || text.starts_with("@@ ");
    if !(has_header || has_unified || has_hunk) {
        return false;
    }
    lines_of(text)
        .iter()
        .filter(|l| {
            (l.starts_with('+') && !l.starts_with("+++"))
                || (l.starts_with('-') && !l.starts_with("---"))
        })
        .count()
        >= 1
}

fn looks_like_terminal(text: &str) -> bool {
    if text.contains('\x1b') {
        return true;
    }
    if !text.contains('\n') {
        return false;
    }
    let crs = text.matches('\r').count();
    let crlf = text.matches("\r\n").count();
    crs.saturating_sub(crlf) >= 3
}

fn looks_like_log(text: &str) -> bool {
    let lines = lines_of(text);
    let total = lower_line_count(&lines);
    if total < 3 {
        return false;
    }
    let re = Regex::new(
        r"(?i)(\b(?:TRACE|DEBUG|INFO|WARN|WARNING|ERROR|FATAL|PANIC|CRIT|CRITICAL|ALERT|EMERG)\b|^\s*\[[A-Z]+\]|\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}|\b\d{2}:\d{2}:\d{2}\b)",
    )
    .unwrap();
    let count = lines.iter().filter(|l| re.is_match(l)).count();
    count >= 2 && count * 5 >= total
}

fn looks_like_search(text: &str) -> bool {
    let re = Regex::new(r"(?m)^[^\s:][^:\n]{0,200}:\d+(?::\d+)?:").unwrap();
    re.find_iter(text).count() >= 3
}

fn looks_like_code(text: &str) -> bool {
    if looks_like_log(text) {
        return false;
    }
    if text.trim_start().starts_with("#!") {
        return true;
    }
    let kw = Regex::new(
        r"\b(?:func|package|import|def|class|function|return|const|let|var|public|private|protected|static|void|struct|interface|namespace|module|fn|impl|trait|export|async|await)\b",
    )
    .unwrap();
    let sym = Regex::new(r"(=>|::|->|\)\s*\{|;\s*$|^\s*#include|^\s*from\s+.+\s+import\s)").unwrap();
    let keywords = kw.find_iter(text).count();
    let symbols = sym.find_iter(text).count();
    let structural = symbols >= 1
        || text.contains('{')
        || (text.contains("def ") && text.contains(':'))
        || text.contains("\n    ");
    keywords >= 3 && structural
}

fn looks_like_table(text: &str) -> bool {
    let lines = lines_of(text);
    if lines.iter().any(|l| {
        let t = l.trim();
        t.starts_with('|') && t.ends_with('|') && t.matches('|').count() >= 3
            && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '+' | '='))
    }) {
        return true;
    }
    let non_empty: Vec<&str> = lines.iter().filter(|l| !l.trim().is_empty()).copied().collect();
    if non_empty.len() < 4 {
        return false;
    }
    for delim in [',', '\t'] {
        let counts: Vec<usize> = non_empty.iter().take(8).map(|l| l.matches(delim).count()).collect();
        if counts[0] >= 2 && counts.iter().all(|c| *c == counts[0]) {
            return true;
        }
    }
    false
}

pub fn detect_type(input: &str) -> &'static str {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "text";
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_ok()
    {
        return "json";
    }
    if looks_like_test_report(input) {
        return "test-report";
    }
    if looks_like_diff(input) {
        return "diff";
    }
    if looks_like_terminal(input) {
        return "terminal";
    }
    if looks_like_log(input) {
        return "log";
    }
    if looks_like_search(input) {
        return "search";
    }
    if looks_like_code(input) {
        return "code";
    }
    if looks_like_table(input) {
        return "table";
    }
    "text"
}

fn normalize_type(raw: Option<&str>) -> Option<&'static str> {
    let raw = raw?.trim().to_ascii_lowercase();
    let kind = match raw.as_str() {
        "json" => "json",
        "log" | "logs" => "log",
        "diff" | "patch" => "diff",
        "terminal" | "term" => "terminal",
        "code" | "source" => "code",
        "test-report" | "tests" | "test" => "test-report",
        "search" | "search-result" | "grep" => "search",
        "table" | "tabular" | "csv" => "table",
        "text" => "text",
        _ => return None,
    };
    Some(kind)
}

fn elide_json(value: &mut Value, depth: usize) {
    match value {
        Value::Array(items) => {
            if items.len() > 10 {
                let total = items.len();
                let mut kept: Vec<Value> = Vec::new();
                for item in items.iter().take(3) {
                    let mut copy = item.clone();
                    elide_json(&mut copy, depth + 1);
                    kept.push(copy);
                }
                kept.push(Value::String(format!(
                    "... {} items omitted (leancode) ...",
                    total - 5
                )));
                for item in items.iter().skip(total - 2) {
                    let mut copy = item.clone();
                    elide_json(&mut copy, depth + 1);
                    kept.push(copy);
                }
                *items = kept;
            } else {
                for item in items.iter_mut() {
                    elide_json(item, depth + 1);
                }
            }
        }
        Value::Object(map) => {
            for (_, val) in map.iter_mut() {
                elide_json(val, depth + 1);
            }
        }
        Value::String(s) => {
            let chars = char_len(s);
            let limit = if depth == 0 { 2000 } else { 400 };
            if chars > limit {
                let head: String = s.chars().take(limit * 2 / 3).collect();
                let tail: String = s
                    .chars()
                    .skip(chars.saturating_sub(limit / 3))
                    .collect();
                *s = format!("{}... [{} chars elided] ...{}", head, chars - limit, tail);
            }
        }
        _ => {}
    }
}

fn compress_json(input: &str) -> Option<(String, String, bool)> {
    let trimmed = input.trim();
    let mut value: Value = serde_json::from_str(trimmed).ok()?;
    let minified = serde_json::to_string(&value).ok()?;
    if minified.len() < input.len() * 85 / 100 {
        // Minification keeps every value; it is lossless to the model.
        return Some((minified, "minify".to_string(), true));
    }
    elide_json(&mut value, 0);
    let elided = serde_json::to_string(&value).ok()?;
    if elided.len() < input.len() && elided != minified {
        Some((elided, "elide".to_string(), false))
    } else if minified.len() < input.len() {
        Some((minified, "minify".to_string(), true))
    } else {
        None
    }
}

fn important_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    const WORDS: [&str; 26] = [
        "error",
        "fatal",
        "panic",
        "exception",
        "traceback",
        "fail",
        "warn",
        "crit",
        "alert",
        "emerg",
        "assert",
        "denied",
        "not found",
        "no such file",
        "modulenotfound",
        "exit code",
        "exit status",
        "at ",
        "file \"",
        "caused by",
        "expected",
        "actual",
        "diff ",
        "refused",
        "timeout",
        "segmentation",
    ];
    WORDS.iter().any(|w| lower.contains(w))
}

fn dedupe_consecutive_lines(lines: &[&str]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for line in lines {
        if let Some(last) = out.last_mut() {
            if last.0 == *line {
                last.1 += 1;
                continue;
            }
        }
        out.push(((*line).to_string(), 1));
    }
    out
}

fn emit_deduped(items: &[(String, usize)]) -> Vec<String> {
    let mut out = Vec::new();
    for (line, count) in items {
        if *count > 1 {
            out.push(format!("{} [repeated {}x]", line, count));
        } else {
            out.push(line.clone());
        }
    }
    out
}

fn soft_line_cap(lines: Vec<String>, head: usize, tail: usize, marker: &str) -> String {
    if lines.len() <= head + tail {
        return lines.join("\n");
    }
    let omitted = lines.len() - head - tail;
    let mut out = Vec::new();
    out.extend(lines.iter().take(head).cloned());
    out.push(format!("... {} {} (leancode) ...", omitted, marker));
    out.extend(lines.iter().skip(lines.len() - tail).cloned());
    out.join("\n")
}

fn compress_log(input: &str) -> Option<(String, String, bool)> {
    let lines = lines_of(input);
    if lines.len() < 4 {
        return None;
    }
    let deduped = dedupe_consecutive_lines(&lines);
    let expanded = emit_deduped(&deduped);
    let mut important_indices: Vec<usize> = expanded
        .iter()
        .enumerate()
        .filter(|(_, line)| important_line(line))
        .map(|(i, _)| i)
        .collect();
    if important_indices.len() > 60 {
        let total = important_indices.len();
        let mut capped = important_indices[..30].to_vec();
        capped.extend_from_slice(&important_indices[total - 25..]);
        important_indices = capped;
    }
    let total = expanded.len();
    let mut keep = vec![false; total];
    for i in 0..total.min(3) {
        keep[i] = true;
    }
    for i in total.saturating_sub(3)..total {
        keep[i] = true;
    }
    for i in important_indices {
        keep[i] = true;
    }
    let mut out: Vec<String> = Vec::new();
    let mut elided = 0usize;
    for (i, line) in expanded.iter().enumerate() {
        if keep[i] {
            if elided > 0 {
                out.push(format!("... {} lines elided (leancode) ...", elided));
                elided = 0;
            }
            out.push(line.clone());
        } else {
            elided += 1;
        }
    }
    if elided > 0 {
        out.push(format!("... {} lines elided (leancode) ...", elided));
    }
    if out.len() >= lines.len() {
        return None;
    }
    Some((out.join("\n"), "important-lines".to_string(), false))
}

fn compress_terminal(input: &str) -> Option<(String, String, bool)> {
    let stripped = strip_ansi(input);
    let mut logical: Vec<String> = Vec::new();
    for raw_line in stripped.lines() {
        let last = raw_line
            .rsplit('\r')
            .find(|s| !s.trim().is_empty())
            .unwrap_or("");
        let line = last.trim_end().to_string();
        if line.is_empty() && logical.last().map(|l| l.is_empty()).unwrap_or(false) {
            continue;
        }
        logical.push(line);
    }
    let borrowed: Vec<&str> = logical.iter().map(String::as_str).collect();
    let deduped = dedupe_consecutive_lines(&borrowed);
    let expanded = emit_deduped(&deduped);
    let result = soft_line_cap(expanded, 40, 25, "lines elided");
    if result.len() < input.len() {
        Some((result, "strip-ansi-headtail".to_string(), false))
    } else {
        None
    }
}

fn compress_diff(input: &str) -> Option<(String, String, bool)> {
    let lines = lines_of(input);
    let mut kept: Vec<String> = Vec::new();
    let mut context_dropped = 0usize;
    for line in &lines {
        let keep = line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("@@")
            || line.starts_with("new file")
            || line.starts_with("deleted file")
            || line.starts_with("rename ")
            || line.starts_with("\\ No newline")
            || ((line.starts_with('+') || line.starts_with('-'))
                && !line.starts_with("+++")
                && !line.starts_with("---"));
        if keep {
            if context_dropped > 0 {
                kept.push(format!("... {} context lines omitted (leancode) ...", context_dropped));
                context_dropped = 0;
            }
            kept.push((*line).to_string());
        } else {
            context_dropped += 1;
        }
    }
    if context_dropped > 0 {
        kept.push(format!("... {} context lines omitted (leancode) ...", context_dropped));
    }
    let capped = soft_line_cap(kept, 220, 60, "diff lines elided");
    if capped.len() < input.len() {
        Some((capped, "changed-lines".to_string(), false))
    } else {
        None
    }
}

fn test_report_line(line: &str) -> bool {
    if important_line(line) {
        return true;
    }
    let lower = line.to_ascii_lowercase();
    let has_digit = line.chars().any(|c| c.is_ascii_digit());
    if lower.contains("test result")
        || lower.contains("tests run")
        || lower.contains("collected")
        || lower.contains("short test summary")
        || lower.contains("test suites")
        || lower.starts_with("failed ")
        || lower.starts_with("fail ")
        || lower.starts_with("error ")
    {
        return true;
    }
    let summary_re = Regex::new(r"(?i)\b\d+\s+(?:passed|failed|skipped|errors?)\b").unwrap();
    has_digit && summary_re.is_match(line)
}

fn compress_test_report(input: &str) -> Option<(String, String, bool)> {
    let lines = lines_of(input);
    let mut kept: Vec<String> = Vec::new();
    let mut dropped = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let keep = i < 2 || test_report_line(line) || line.trim().starts_with("FAILED ");
        if keep {
            if dropped > 0 {
                kept.push(format!("... {} passing lines elided (leancode) ...", dropped));
                dropped = 0;
            }
            kept.push((*line).to_string());
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 {
        kept.push(format!("... {} passing lines elided (leancode) ...", dropped));
    }
    let capped = soft_line_cap(kept, 180, 60, "test lines elided");
    if capped.len() < input.len() {
        Some((capped, "failures-and-summary".to_string(), false))
    } else {
        None
    }
}

fn compress_code(input: &str) -> Option<(String, String, bool)> {
    let cleaned: Vec<String> = input
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();
    let mut collapsed: Vec<String> = Vec::with_capacity(cleaned.len());
    let mut blank_run = 0usize;
    for line in cleaned {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
            collapsed.push(String::new());
        } else {
            blank_run = 0;
            collapsed.push(line);
        }
    }
    let result = soft_line_cap(collapsed, 100, 80, "code lines elided");
    if result.len() < input.len() {
        Some((result, "headtail-collapse".to_string(), false))
    } else {
        None
    }
}

fn compress_table(input: &str) -> Option<(String, String, bool)> {
    let lines = lines_of(input);
    let non_empty: Vec<&str> = lines.iter().copied().filter(|l| !l.trim().is_empty()).collect();
    if non_empty.len() < 6 {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    out.extend(non_empty.iter().take(10).map(|s| (*s).to_string()));
    let omitted = non_empty.len().saturating_sub(13);
    if omitted > 0 {
        out.push(format!("... {} table rows omitted (leancode) ...", omitted));
    }
    out.extend(
        non_empty
            .iter()
            .skip(non_empty.len().saturating_sub(3))
            .map(|s| (*s).to_string()),
    );
    let result = out.join("\n");
    if result.len() < input.len() {
        Some((result, "sample-rows".to_string(), false))
    } else {
        None
    }
}

fn compress_search(input: &str) -> Option<(String, String, bool)> {
    let lines = lines_of(input);
    let deduped = dedupe_consecutive_lines(&lines);
    let expanded = emit_deduped(&deduped);
    let mut seen = std::collections::HashSet::new();
    let mut unique: Vec<String> = Vec::new();
    for line in expanded {
        if seen.insert(line.clone()) {
            unique.push(line);
        }
    }
    let before_unique = lines.len();
    let result = soft_line_cap(unique, 120, 20, "matches elided");
    let omitted = before_unique.saturating_sub(result.lines().count());
    let final_text = if omitted > 0 && !result.contains("matches elided") {
        format!("{}\n... {} duplicate/extra matches elided (leancode) ...", result, omitted)
    } else {
        result
    };
    if final_text.len() < input.len() {
        Some((final_text, "dedupe-cap".to_string(), false))
    } else {
        None
    }
}

fn compress_text(input: &str) -> Option<(String, String, bool)> {
    let stripped = strip_ansi(input);
    let lines = lines_of(&stripped);
    if lines.len() <= 1 {
        let char_total = char_len(&stripped);
        if char_total <= 1200 {
            return None;
        }
        let head = (char_total * 65 / 100).max(800);
        let tail = (char_total * 15 / 100).max(200);
        let result = head_tail_chars(&stripped, head, tail);
        if result.len() < input.len() {
            return Some((result, "headtail".to_string(), false));
        }
        return None;
    }
    let deduped = dedupe_consecutive_lines(&lines);
    let mut expanded: Vec<String> = Vec::new();
    for (line, count) in deduped {
        expanded.push(line.clone());
        if count > 1 {
            expanded.push(format!("... previous line repeated {}x (leancode) ...", count - 1));
        }
    }
    let mut collapsed: Vec<String> = Vec::new();
    let mut blank = 0usize;
    for line in expanded {
        let trimmed = line.trim_end().to_string();
        if trimmed.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
            collapsed.push(String::new());
        } else {
            blank = 0;
            collapsed.push(trimmed);
        }
    }
    let result = soft_line_cap(collapsed, 45, 25, "lines elided");
    if result.len() < input.len() {
        Some((result, "dedupe-headtail".to_string(), false))
    } else {
        None
    }
}

fn compress_by_kind(input: &str, kind: &str) -> Option<(String, String, bool)> {
    let result = match kind {
        "json" => compress_json(input),
        "log" => compress_log(input),
        "terminal" => compress_terminal(input),
        "diff" => compress_diff(input),
        "test-report" => compress_test_report(input),
        "code" => compress_code(input),
        "table" => compress_table(input),
        "search" => compress_search(input),
        _ => compress_text(input),
    };
    if result.is_some() {
        return result;
    }
    if kind == "text" {
        None
    } else {
        compress_text(input)
    }
}

pub fn compress_output(
    input: &str,
    forced_type: Option<&str>,
    compress: &crate::config::CompressConfig,
) -> Option<CompressionOutcome> {
    let min_chars = compress.min_chars;
    let max_output_chars = compress.max_output_chars;
    let before_chars = char_len(input);
    if before_chars < min_chars {
        return None;
    }
    if input.bytes().filter(|b| *b == 0).count() > 0 {
        return None;
    }
    let kind = normalize_type(forced_type).unwrap_or_else(|| detect_type(input));
    let (mut compressed, mut method, mut lossless) = compress_by_kind(input, kind)?;
    if char_len(&compressed) > max_output_chars {
        let head = max_output_chars * 70 / 100;
        let tail = max_output_chars.saturating_sub(head + 120);
        compressed = head_tail_chars(&compressed, head, tail);
        method = format!("{}+cap", method);
        lossless = false;
    }
    let handle = store_blob(input.as_bytes(), compress.max_store_bytes).ok()?;
    let tokens_before = estimate_tokens(input);
    let tokens_after_est = estimate_tokens(&compressed);
    let note = format!(
        "\n\n[leancode: {}/{} trimmed {} -> {} chars ({} -> {} tokens estimated, not provider usage). Exact original stored as {}. Recover with: leancode retrieve {}]",
        kind,
        method,
        before_chars,
        char_len(&compressed),
        tokens_before,
        tokens_after_est,
        handle,
        handle
    );
    let output = format!("{}{}", compressed, note);
    let after_chars = char_len(&output);
    // Meaningful-shrink rule: compression replaces the output only when the
    // result saves at least `min_saving_chars` characters AND reduces the
    // length by at least `min_saving_ratio` percent of the original.
    let saving = before_chars.saturating_sub(after_chars);
    let ratio_ok = after_chars.saturating_mul(100)
        <= before_chars.saturating_mul(100 - compress.min_saving_ratio as usize);
    if saving < compress.min_saving_chars || !ratio_ok {
        return None;
    }
    let _ = update_stats(|stats| {
        stats.record_compression(kind, before_chars, after_chars, input.len());
    });
    let tokens_after = estimate_tokens(&output);
    Some(CompressionOutcome {
        output,
        kind: kind.to_string(),
        method,
        handle,
        lossless,
        before_chars,
        after_chars,
        tokens_before,
        tokens_after,
    })
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CompressConfig;
    use std::path::PathBuf;
    use std::sync::{Mutex, MutexGuard};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn with_temp_home(tag: &str) -> (MutexGuard<'static, ()>, PathBuf) {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir =
            std::env::temp_dir().join(format!("leancode-test-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("LEANCODE_HOME", &dir);
        (guard, dir)
    }

    fn cfg() -> CompressConfig {
        let mut c = CompressConfig::default();
        c.min_chars = 10;
        c
    }

    #[test]
    fn detects_the_documented_types() {
        assert_eq!(detect_type("{\"a\": [1, 2, 3]}"), "json");
        assert_eq!(
            detect_type("INFO service starting\nERROR connection refused\nWARN retrying in 2s"),
            "log"
        );
        assert_eq!(
            detect_type("diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+b"),
            "diff"
        );
        assert_eq!(
            detect_type("running tests\ntest result: ok. 12 passed; 0 failed"),
            "test-report"
        );
    }

    #[test]
    fn terminal_strips_ansi_and_resolves_carriage_returns() {
        let input = "\x1b[38;2;255;0;0m10%\x1b[0m\r\x1b[32m50%\r100% done\x1b[K\nfinal line";
        let (out, method, _) = compress_terminal(input).unwrap();
        assert_eq!(method, "strip-ansi-headtail");
        assert!(!out.contains('\x1b'), "ANSI escapes must be removed");
        assert!(!out.contains('\r'), "carriage returns must be resolved");
        assert!(out.contains("100% done"));
        assert!(!out.contains("10%"), "superseded progress states must collapse");
    }

    #[test]
    fn compress_output_is_utf8_safe_on_multibyte_input() {
        let (_guard, _dir) = with_temp_home("compress-utf8");
        let mut input = String::new();
        for i in 0..400 {
            input.push_str(&format!("çağ NoelÑ–{} line\n", i));
        }
        let outcome = compress_output(&input, None, &cfg())
            .expect("multibyte text should compress without panicking");
        assert!(outcome.after_chars < outcome.before_chars);
        let handle = outcome.handle;
        let stored = crate::store::retrieve_bytes(&handle).unwrap();
        assert_eq!(stored, input.as_bytes(), "blob must keep exact original bytes");
    }

    #[test]
    fn meaningful_shrink_gate_is_configurable() {
        let (_guard, _dir) = with_temp_home("compress-gate");
        let mut strict = CompressConfig::default();
        strict.min_chars = 10;
        strict.min_saving_ratio = 90;
        strict.min_saving_chars = 10_000;
        let input = "x".repeat(4000);
        assert!(
            compress_output(&input, None, &strict).is_none(),
            "strict thresholds must reject small savings"
        );
        let mut loose = CompressConfig::default();
        loose.min_chars = 10;
        loose.min_saving_ratio = 0;
        loose.min_saving_chars = 0;
        let outcome = compress_output(&input, None, &loose)
            .expect("loose thresholds should accept the compressed form");
        assert!(outcome.after_chars < outcome.before_chars);
    }
}
