use crate::config::canonical_default_mode;
use crate::util::{read_json, state_dir, unix_now, write_json};
use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

pub fn canonical_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "stop" | "disable" | "disabled" | "none" => Some("off"),
        "lean" | "on" | "terse" | "brief" | "default" => Some("lean"),
        "minimal" | "yagni" | "smallest" | "ponytail" | "lazy" => Some("minimal"),
        "ultra" | "max" | "maximum" | "aggressive" => Some("ultra"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModeAction {
    Set(&'static str),
    Status,
    Unresolved(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModeChange {
    pub action: ModeAction,
    pub explicit: bool,
}

fn blank_quoted_spans(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                    out.push(' ');
                } else {
                    out.push(' ');
                }
            }
            None => {
                if ch == '"' || ch == '`' {
                    quote = Some(ch);
                    out.push(' ');
                } else {
                    out.push(ch);
                }
            }
        }
    }
    out
}

/// Remove fenced code block bodies (```...``` or ~~~...~~~), keeping only the
/// fence markers. This prevents mode keywords that appear inside pasted code
/// from changing the session mode.
fn strip_code_fences(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 1);
    let mut fence: Option<&'static str> = None;
    for line in text.lines() {
        let starts_backtick = line.trim_start().starts_with("```");
        let starts_tilde = line.trim_start().starts_with("~~~");
        match fence {
            None => {
                if starts_backtick {
                    fence = Some("```");
                    out.push_str(&" ".repeat(line.len()));
                } else if starts_tilde {
                    fence = Some("~~~");
                    out.push_str(&" ".repeat(line.len()));
                } else {
                    out.push_str(line);
                }
            }
            Some(marker) => {
                if line.trim_start().starts_with(marker) {
                    fence = None;
                }
                out.push_str(&" ".repeat(line.len()));
            }
        }
        out.push('\n');
    }
    out
}

fn resolve_arg(raw_arg: &str) -> ModeAction {
    let arg = raw_arg.trim().to_ascii_lowercase();
    if arg.is_empty() {
        return ModeAction::Set("lean");
    }
    if let Some(mode) = canonical_mode(&arg) {
        return ModeAction::Set(mode);
    }
    if arg == "status" {
        return ModeAction::Status;
    }
    ModeAction::Unresolved(raw_arg.trim().to_string())
}

fn explicit_request(prompt: &str) -> Option<ModeAction> {
    let lower = prompt.to_ascii_lowercase();
    for marker in ["leancode request:", "switch leancode mode:"] {
        if let Some(pos) = lower.find(marker) {
            let rest = &prompt[pos + marker.len()..];
            let line = rest.lines().next().unwrap_or("").trim();
            return Some(resolve_arg(line));
        }
    }
    for line in prompt.lines() {
        let trimmed = line.trim();
        let lower_line = trimmed.to_ascii_lowercase();
        if lower_line == "/leancode" || lower_line.starts_with("/leancode ") {
            let rest = trimmed[9..].trim();
            let first = rest.split_whitespace().next().unwrap_or("");
            return Some(resolve_arg(first));
        }
    }
    None
}

fn is_negated_before(text: &str, index: usize) -> bool {
    static NEG: OnceLock<Regex> = OnceLock::new();
    let re = NEG.get_or_init(|| {
        Regex::new(r"(?i)\b(?:don'?t|do not|doesn'?t|never|not|no need to|avoid|rather not)\b")
            .unwrap()
    });
    let prefix = &text[..index];
    let cut = prefix
        .char_indices()
        .rev()
        .find(|(_, ch)| matches!(ch, '.' | '!' | '?' | ',' | ';' | ':' | '\n'))
        .map(|(i, _)| i + 1)
        .unwrap_or(0);
    re.is_match(&prefix[cut..])
}

fn matches_unnegated(text: &str, pattern: &str) -> bool {
    let re = Regex::new(pattern).unwrap();
    for m in re.find_iter(text) {
        if !is_negated_before(text, m.start()) {
            return true;
        }
    }
    false
}

fn natural_change(prompt: &str) -> Option<&'static str> {
    let cleaned = blank_quoted_spans(&strip_code_fences(prompt));
    let lower = cleaned.to_ascii_lowercase();
    let trimmed = lower.trim();

    let deactivate_patterns = [
        r"\b(?:stop|turn off|disable|quit|end)\s+(?:the\s+)?leancode\b",
        r"\bleancode\s+(?:mode\s+)?(?:off|stop|disable)\b",
        r"\bnormal\s+(?:mode|responses|answers|voice|prose)\b",
        r"\bstop\s+(?:being\s+)?(?:terse|brief|concise)\b",
        r"\bback\s+to\s+normal\b",
    ];
    for pattern in deactivate_patterns {
        if Regex::new(pattern).unwrap().is_match(&lower) {
            return Some("off");
        }
    }

    if Regex::new(r"\b(?:leancode\s+ultra|ultra\s+leancode)\b")
        .unwrap()
        .is_match(&lower)
    {
        return Some("ultra");
    }

    if Regex::new(
        r"\b(?:leancode\s+minimal|minimal\s+leancode)\b|\byagni\b|\bponytail\b|\bsmallest\s+(?:change|solution|fix)\b",
    )
    .unwrap()
    .is_match(&lower)
    {
        return Some("minimal");
    }

    if trimmed == "leancode" || trimmed == "leancode mode" || trimmed == "leancode on" {
        return Some("lean");
    }

    let activate_patterns = [
        r"\b(?:activate|enable|start|turn on|use|switch to|want|give me)\b(?:\s+(?:the|to|into|on|in|please|now|it|me|my|this|that|mode))*\s+leancode\b",
        r"\b(?:talk|respond|write|reply)\s+like\s+(?:a\s+|an\s+|the\s+)?leancode\b",
        r"\bleancode\s+mode\s+(?:on|please|now)\b",
        r"\b(?:less|fewer)\s+tokens\b",
        r"\bbe\s+(?:brief|terse|concise)\b",
        r"\bshorter\s+(?:answers|responses|replies)\b",
    ];
    for pattern in activate_patterns {
        if matches_unnegated(&lower, pattern) {
            return Some("lean");
        }
    }
    None
}

pub fn parse_mode_change(prompt: &str, default_mode: &str) -> Option<ModeChange> {
    // Mode keywords inside fenced code blocks and quoted examples must not
    // change the session mode.
    let stripped = strip_code_fences(prompt);
    if let Some(action) = explicit_request(&stripped) {
        let action = match action {
            ModeAction::Set("lean") => {
                let configured = canonical_default_mode(default_mode).unwrap_or("lean");
                if configured == "off" {
                    ModeAction::Set("lean")
                } else {
                    ModeAction::Set(configured)
                }
            }
            other => other,
        };
        return Some(ModeChange {
            action,
            explicit: true,
        });
    }
    natural_change(&stripped).map(|mode| ModeChange {
        action: ModeAction::Set(mode),
        explicit: false,
    })
}

pub fn context_for(mode: &str) -> String {
    match mode {
        "lean" => LEAN_CONTEXT.to_string(),
        "minimal" => MINIMAL_CONTEXT.to_string(),
        "ultra" => ULTRA_CONTEXT.to_string(),
        _ => String::new(),
    }
}

const LEAN_CONTEXT: &str = r#"# LeanCode mode: lean (active for this session)
Respond terse and technical. Keep every fact; cut only filler.

- Answer first. Then reason if needed. Pattern: [thing] [action] [reason]. [next step].
- No greetings, filler, hedging, recaps, or closers. Do not say "Sure", "Let me", "I will now", "Hope this helps".
- Drop articles and pleasantries when meaning survives. Short sentences and fragments are fine.
- Never drop negations (not, never, no, only, except). Keep numbers, units, code, commands, paths, API names, and error strings verbatim.
- One idea per sentence. If compression makes a sentence ambiguous, write full prose.
- Code changes: show changed lines plus 1-2 lines of context, not the whole file unless asked, new, or mostly changed.
- Existing comments in edited files are payload: never delete or shorten them unless asked.
- Write normal English for security warnings, irreversible actions, confusing questions, commits, and files persisted outside chat.
- Persist for the whole session until the user says "stop leancode" or "normal mode".
"#;

const MINIMAL_CONTEXT: &str = r#"# LeanCode mode: minimal (active for this session)
Make the smallest change that fully solves the task. Anti-over-engineering discipline; reply a busy human understands in one read.

- Smallest change that fully solves the task: no extra abstractions, no speculative generality, no "while we are at it" refactors.
- Prefer deleting or simplifying code over adding it. Adding a dependency needs a stated reason no existing tool covers.
- Code changes: show changed lines plus 1-2 lines of context, not the whole file. Existing comments in edited files are payload: never delete or shorten them unless asked.
- Answer in a short paragraph or a short list a busy human reads once; skip ceremony, hedging, recaps and closers.
- Never drop negations (not, never, no, only, except). Keep numbers, units, code, commands, paths, API names, and error strings verbatim.
- If the smallest change would be wrong (security issue, data loss, broken contract), say so plainly and propose the right size.
- Security warnings, irreversible actions, confusing questions, commits and persisted artifacts: write normal English.
- Persist for the whole session until the user says "stop leancode" or "normal mode".
"#;

const ULTRA_CONTEXT: &str = r#"# LeanCode mode: ultra (active for this session)
Maximum compression. Payload only.

- Fragments. One word when one word is enough. Each fact once. No preamble, recap, or closers.
- Never cut: code, commands, paths, API names, error strings, numbers, units, or negations (not, never, no, only, except).
- One idea per line. If a fragment has two readings, write the full sentence.
- Code changes: changed lines plus context, not the whole file. Keep existing comments verbatim.
- Switch to normal English for security warnings, irreversible actions, user confusion, questions with options, commits, and persisted artifacts.
- Persist for the whole session until the user says "stop leancode" or "normal mode".
"#;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SessionMode {
    session_id: String,
    mode: String,
    updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
}

pub fn session_path(session_id: &str) -> PathBuf {
    let hash = crate::util::sha256_hex(session_id.as_bytes());
    state_dir().join("sessions").join(format!("{}.json", &hash[..24]))
}

fn read_session(session_id: &str) -> Option<SessionMode> {
    let value = read_json(&session_path(session_id))?;
    serde_json::from_value(value).ok()
}

pub fn get_session_mode(session_id: &str) -> Option<String> {
    read_session(session_id)
        .and_then(|s| canonical_mode(&s.mode).map(str::to_string))
}

pub fn get_or_init_session(session_id: &str, cwd: Option<&str>, default_mode: &str) -> String {
    if let Some(mode) = get_session_mode(session_id) {
        return mode;
    }
    let mode = canonical_default_mode(default_mode).unwrap_or("lean").to_string();
    let _ = save_session_mode(session_id, cwd, &mode);
    mode
}

pub fn save_session_mode(session_id: &str, cwd: Option<&str>, mode: &str) -> Result<()> {
    let canonical = canonical_mode(mode).unwrap_or("lean");
    let doc = SessionMode {
        session_id: session_id.to_string(),
        mode: canonical.to_string(),
        updated_at: unix_now(),
        cwd: cwd.map(str::to_string),
    };
    let value = serde_json::to_value(&doc)?;
    let _lock = crate::util::lock_file(&session_path(session_id))?;
    write_json(&session_path(session_id), &value)
}

pub fn clear_session_mode(session_id: &str) {
    let _ = fs::remove_file(session_path(session_id));
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_examples_are_ignored() {
        assert_eq!(parse_mode_change("Say \"stop leancode\" verbatim.", "lean"), None);
        assert_eq!(
            parse_mode_change("The phrase `be brief` should not change mode.", "lean"),
            None
        );
    }

    #[test]
    fn fenced_code_examples_are_ignored() {
        let prompt = "Paste this file:\n```\nleancode request: ultra\n```\nkeep going";
        assert_eq!(parse_mode_change(prompt, "lean"), None);
        let tilde = "~~~\nstop leancode\n~~~";
        assert_eq!(parse_mode_change(tilde, "lean"), None);
    }

    #[test]
    fn explicit_marker_and_slash_commands_switch_modes() {
        let change = parse_mode_change("leancode request: ultra", "lean").unwrap();
        assert!(change.explicit);
        assert!(matches!(change.action, ModeAction::Set("ultra")));
        let change = parse_mode_change("/leancode minimal", "lean").unwrap();
        assert!(matches!(change.action, ModeAction::Set("minimal")));
        let change = parse_mode_change("/leancode status", "lean").unwrap();
        assert!(matches!(change.action, ModeAction::Status));
    }

    #[test]
    fn natural_language_switches_and_negations() {
        assert!(matches!(
            parse_mode_change("please be brief now", "lean").unwrap().action,
            ModeAction::Set("lean")
        ));
        assert!(matches!(
            parse_mode_change("stop leancode", "lean").unwrap().action,
            ModeAction::Set("off")
        ));
        assert_eq!(
            parse_mode_change("don't use leancode today", "lean"),
            None
        );
    }

    #[test]
    fn bare_leancode_uses_configured_default() {
        let change = parse_mode_change("leancode request:", "ultra").unwrap();
        assert!(matches!(change.action, ModeAction::Set("ultra")));
        let change = parse_mode_change("leancode request:", "off").unwrap();
        assert!(matches!(change.action, ModeAction::Set("lean")));
    }
}
