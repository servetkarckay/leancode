use crate::compress::compress_output;
use crate::config::load_config;
use crate::mode::{
    canonical_mode, clear_session_mode, context_for, get_or_init_session, get_session_mode,
    parse_mode_change, save_session_mode, ModeAction,
};
use crate::util::{env_truthy, log_error};
use serde_json::{json, Value};
use std::io::{self, Read, Write};

fn str_field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = value.get(*key).and_then(Value::as_str) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn event_name(input: &Value) -> Option<String> {
    str_field(
        input,
        &["hook_event_name", "hookEventName", "event_name", "event"],
    )
    .map(str::to_string)
}

fn session_id(input: &Value) -> Option<String> {
    str_field(input, &["session_id", "sessionId", "sessionID", "session"])
        .map(str::to_string)
}

fn cwd_of(input: &Value) -> Option<&str> {
    str_field(input, &["cwd", "directory", "workspace"])
}

fn prompt_text(input: &Value) -> String {
    if let Some(s) = input.get("prompt").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(s) = input.get("prompt").and_then(|p| p.get("text")).and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(s) = input.get("text").and_then(Value::as_str) {
        return s.to_string();
    }
    String::new()
}

fn tool_output_text(input: &Value) -> String {
    let response = input.get("tool_response").or_else(|| input.get("toolResponse"));
    if let Some(resp) = response {
        if let Some(s) = resp.as_str() {
            return s.to_string();
        }
        for key in ["content", "output", "text", "error"] {
            if let Some(s) = resp.get(key).and_then(Value::as_str) {
                if !s.is_empty() {
                    return s.to_string();
                }
            }
            if let Some(parts) = resp.get(key).and_then(Value::as_array) {
                let joined = parts
                    .iter()
                    .filter_map(|p| {
                        p.as_str()
                            .or_else(|| p.get("text").and_then(Value::as_str))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !joined.is_empty() {
                    return joined;
                }
            }
        }
    }
    for key in ["tool_output", "content", "output"] {
        if let Some(s) = input.get(key).and_then(Value::as_str) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn with_context(mut output: Value, config_enabled: bool, reinforce: bool, mode: &str) -> Value {
    if !config_enabled || !reinforce {
        return output;
    }
    let context = context_for(mode);
    if context.is_empty() {
        return output;
    }
    let obj = output.as_object_mut().expect("object");
    let hook = obj
        .entry("hookSpecificOutput")
        .or_insert_with(|| json!({}));
    if let Some(hook_obj) = hook.as_object_mut() {
        hook_obj.insert("additionalContext".to_string(), Value::String(context));
    }
    output
}

fn respond_session_start(input: &Value) -> Value {
    let config = load_config();
    if !config.enabled {
        return json!({});
    }
    let Some(session) = session_id(input) else {
        return json!({});
    };
    let mode = get_or_init_session(&session, cwd_of(input), &config.default_mode);
    let mut out = json!({
        "hookSpecificOutput": { "hookEventName": "SessionStart" }
    });
    out = with_context(out, true, config.voice_reinforce, &mode);
    if out["hookSpecificOutput"].as_object().map(|o| o.len() == 1).unwrap_or(false) {
        return json!({});
    }
    out
}

fn respond_context(input: &Value) -> Value {
    let config = load_config();
    if !config.enabled || !config.voice_reinforce {
        return json!({});
    }
    let Some(session) = session_id(input) else {
        return json!({});
    };
    let mode = get_or_init_session(&session, cwd_of(input), &config.default_mode);
    let context = context_for(&mode);
    if context.is_empty() {
        return json!({});
    }
    json!({
        "hookSpecificOutput": {
            "hookEventName": "Context",
            "additionalContext": context
        }
    })
}

fn respond_prompt(input: &Value) -> Value {
    let config = load_config();
    if !config.enabled {
        return json!({});
    }
    let Some(session) = session_id(input) else {
        return json!({});
    };
    let prompt = prompt_text(input);
    let mode_before = get_or_init_session(&session, cwd_of(input), &config.default_mode);
    let mut mode = mode_before.clone();
    let mut out = json!({});
    let mut prompt_rewrite: Option<String> = None;

    if let Some(change) = parse_mode_change(&prompt, &config.default_mode) {
        match change.action {
            ModeAction::Set(new_mode) => {
                if canonical_mode(new_mode).is_some() {
                    let _ = save_session_mode(&session, cwd_of(input), new_mode);
                    mode = new_mode.to_string();
                    if change.explicit {
                        prompt_rewrite = if new_mode == "off" {
                            Some("LeanCode mode is off. Reply in one short line confirming that normal response style is restored. Do not add filler.".to_string())
                        } else {
                            Some(format!(
                                "LeanCode mode is now {}. Reply in one short line confirming the mode change. Do not add filler.",
                                new_mode
                            ))
                        };
                    }
                }
            }
            ModeAction::Status => {
                prompt_rewrite = Some(format!(
                    "Report this status verbatim without changing mode: LeanCode mode: {}",
                    mode
                ));
            }
            ModeAction::Unresolved(arg) => {
                prompt_rewrite = Some(format!(
                    "LeanCode mode not recognized: {}. Reply in one line: Unknown LeanCode mode. Use /leancode lean|minimal|ultra|off|status. Do not change the current mode ({}).",
                    arg, mode
                ));
            }
        }
    }

    if let Some(text) = prompt_rewrite {
        out["prompt"] = Value::String(text);
    }
    out = with_context(out, true, config.voice_reinforce, &mode);
    if out.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return json!({});
    }
    out
}

fn respond_post_tool(input: &Value) -> Value {
    let config = load_config();
    if !config.enabled || !config.compress.enabled || !config.compress.tool_output {
        return json!({});
    }
    let content = tool_output_text(input);
    if content.is_empty() {
        return json!({});
    }
    let Some(outcome) = compress_output(&content, None, &config.compress) else {
        return json!({});
    };
    json!({
        "updatedToolOutput": outcome.output,
        "compression": {
            "kind": outcome.kind,
            "method": outcome.method,
            "lossless": outcome.lossless,
            "handle": outcome.handle,
            "before_chars": outcome.before_chars,
            "after_chars": outcome.after_chars,
            "tokens_before": outcome.tokens_before,
            "tokens_after": outcome.tokens_after
        }
    })
}

fn respond_end(input: &Value) -> Value {
    if let Some(session) = session_id(input) {
        clear_session_mode(&session);
    }
    json!({})
}

pub fn dispatch(input: &Value) -> Value {
    let Some(name) = event_name(input) else {
        return json!({});
    };
    match name.as_str() {
        "SessionStart" | "session_start" | "session.created" => respond_session_start(input),
        "UserPromptSubmit" | "user_prompt_submit" | "prompt" => respond_prompt(input),
        "Context" | "context" => respond_context(input),
        "PostToolUse" | "post_tool_use" | "post-tool-use" => respond_post_tool(input),
        "SessionEnd" | "session_end" | "session.deleted" => respond_end(input),
        "Stop" | "stop" => json!({}),
        _ => json!({}),
    }
}

pub fn run_hook(_host: &str) -> i32 {
    if env_truthy("LEANCODE_DISABLE") {
        crate::outln!("{{}}");
        return 0;
    }
    let mut raw = String::new();
    if io::stdin().read_to_string(&mut raw).is_err() {
        crate::outln!("{{}}");
        return 0;
    }
    let input: Value = match serde_json::from_str::<Value>(&raw) {
        Ok(v) if v.is_object() => v,
        _ => {
            crate::outln!("{{}}");
            return 0;
        }
    };
    let output = match std::panic::catch_unwind(|| dispatch(&input)) {
        Ok(v) => v,
        Err(_) => {
            log_error("hook panicked; failing open");
            json!({})
        }
    };
    let text = serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string());
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    let _ = writeln!(lock, "{}", text);
    0
}

pub fn mode_show_json(session: Option<&str>, cwd: Option<&str>) -> Value {
    let config = load_config();
    let session_mode = session.map(|id| {
        get_session_mode(id)
            .map(Value::String)
            .unwrap_or(Value::Null)
    });
    let effective_mode = session
        .and_then(|id| get_session_mode(id))
        .unwrap_or_else(|| config.default_mode.clone());
    json!({
        "mode": effective_mode,
        "default_mode": config.default_mode,
        "session_mode": session_mode,
        "modes": ["off", "lean", "minimal", "ultra"],
        "cwd": cwd,
    })
}

pub fn set_mode_for_session(session: &str, cwd: Option<&str>, mode: &str) -> Value {
    let canonical = canonical_mode(mode).unwrap_or("lean");
    let _ = save_session_mode(session, cwd, canonical);
    json!({
        "session_id": session,
        "mode": canonical,
        "prompt_context": context_for(canonical),
    })
}
