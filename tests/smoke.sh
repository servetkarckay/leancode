#!/usr/bin/env bash
# Smoke tests for LeanCode using an isolated state directory.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${LEANCODE_BIN:-$REPO/target/release/leancode}"
[ -x "$BIN" ] || { echo "binary not built: $BIN" >&2; exit 1; }
command -v python3 >/dev/null || { echo "python3 is required for smoke tests" >&2; exit 1; }
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
export LEANCODE_HOME="$TMP/home"
WORK="$TMP/repo"
mkdir -p "$WORK"

fail() { echo "FAIL: $*" >&2; exit 1; }

# 1. Init and configuration round-trip.
"$BIN" init >/dev/null
[ -f "$LEANCODE_HOME/config.json" ] || fail "config not created"
[ "$("$BIN" config get default_mode)" = "lean" ] || fail "default mode not lean"
"$BIN" config set default_mode ultra >/dev/null
[ "$("$BIN" config get default_mode)" = "ultra" ] || fail "config set failed"
"$BIN" config unset default_mode >/dev/null
[ "$("$BIN" config get default_mode)" = "lean" ] || fail "config unset failed"
"$BIN" config set compress.min_chars 500 >/dev/null
[ "$("$BIN" config get compress.min_chars)" = "500" ] || fail "nested config failed"
"$BIN" config unset compress.min_chars >/dev/null
"$BIN" config get unknown.key >/dev/null 2>&1 && fail "unknown config key accepted" || true

# 2. CLI mode commands.
"$BIN" mode set ultra --session ses_cli --cwd "$WORK" >/dev/null
"$BIN" mode status --session ses_cli --json | grep -q '"mode": "ultra"' || fail "mode status failed"
"$BIN" mode set off --session ses_cli >/dev/null
"$BIN" mode status --session ses_cli --json | grep -q '"mode": "off"' || fail "mode off failed"

# 3. Content detection and exact retrieval for every supported type.
python3 - "$TMP" <<'PY'
import json, sys
from pathlib import Path
tmp = Path(sys.argv[1]); fx = tmp / "fixtures"; fx.mkdir()
(fx / "json.txt").write_text(json.dumps({"items":[{"id":i,"name":f"item-{i}","desc":"x"*50} for i in range(200)],"meta":{"ok":True}}, indent=2))
lines=[]
for i in range(400):
    lines.append(f"2026-01-01T12:00:{i%60:02d}.000Z INFO request id={i} path=/api/v1/items/status ok")
    if i in (50,200,350):
        lines.append(f"2026-01-01T12:00:{i%60:02d}.000Z ERROR database query failed: connection timeout id={i}")
(fx / "log.txt").write_text("\n".join(lines)+"\n")
t=''.join(f"\x1b[32mprogress {i}%\x1b[0m\r" for i in range(300))+'\n'
t+='\x1b[31mERROR: build failed\x1b[0m\n'+'x'*2000+'\n'
(fx / "terminal.txt").write_text(t)
d=['diff --git a/app.py b/app.py','index 111..222 100644','--- a/app.py','+++ b/app.py','@@ -1,80 +1,80 @@']
for i in range(70): d.append(f' context line {i} ' + 'a'*30)
d += ['-old line','+new line',' context end']
(fx / "diff.txt").write_text("\n".join(d)+'\n')
tr=[]
for i in range(150): tr.append(f'tests/test_{i}.py::test_case_{i} PASSED')
tr += ['FAILED tests/test_9.py::test_case_9 - AssertionError: assert 1 == 2','============ 149 passed, 1 failed in 1.23s ============']
(fx / "test-report.txt").write_text("\n".join(tr)+'\n')
code=['def foo(x):','    return x + 1','']
for i in range(400):
    code += [f'def func_{i}(value):', f'    result = value * {i}', '    return result', '']
(fx / "code.txt").write_text("\n".join(code))
sr=[f'src/module_{i%20}.rs:{i}: let found = compute({i});' for i in range(250)]
(fx / "search.txt").write_text("\n".join(sr)+'\n')
tb=['| id | name | value |','| --- | --- | --- |']+[f'| {i} | row-{i} | {i*3} |' for i in range(150)]
(fx / "table.txt").write_text("\n".join(tb)+'\n')
tx=['Paragraph line with some words about the project and its behavior.']*50+['Unique detail line '+str(i) for i in range(200)]
(fx / "text.txt").write_text("\n".join(tx)+'\n')
PY

for kind in json log terminal diff test-report code search table text; do
  src="$TMP/fixtures/$kind.txt"
  "$BIN" compress --file "$src" > "$TMP/out-$kind.txt"
  grep -q "\[leancode: $kind/" "$TMP/out-$kind.txt" || fail "type $kind not detected/compressed"
  handle="$(grep -o 'lc1:[a-f0-9]\{64\}' "$TMP/out-$kind.txt" | tail -1)"
  [ -n "$handle" ] || fail "no handle for $kind"
  [ "$(wc -c < "$TMP/out-$kind.txt")" -lt "$(wc -c < "$src")" ] || fail "$kind output not smaller"
  "$BIN" retrieve "$handle" > "$TMP/ret-$kind.txt"
  cmp "$src" "$TMP/ret-$kind.txt" || fail "$kind retrieval not byte-exact"
done

# 4. Small inputs pass through unchanged; invalid handles fail.
printf 'tiny output\n' > "$TMP/small.txt"
"$BIN" compress --file "$TMP/small.txt" > "$TMP/small-out.txt"
cmp "$TMP/small.txt" "$TMP/small-out.txt" || fail "small input was modified"
"$BIN" retrieve 'lc1:0000000000000000' >/dev/null 2>&1 && fail "missing handle accepted" || true
"$BIN" retrieve 'bad-handle' >/dev/null 2>&1 && fail "invalid handle accepted" || true

# 5. Statistics.
"$BIN" stats --json > "$TMP/stats.json"
grep -q '"outputs_compressed": 9' "$TMP/stats.json" || fail "stats count wrong"
grep -q '"retrievals": 9' "$TMP/stats.json" || fail "retrieval count wrong"
grep -q '"json": 1' "$TMP/stats.json" || fail "type stats missing"

# 6. Hook protocol: modes, frontmatter command, natural language, compression, fail-open.
python3 - "$BIN" "$TMP/hookhome" <<'PY'
import json, os, subprocess, sys
binary, home = sys.argv[1], sys.argv[2]
env = dict(os.environ, LEANCODE_HOME=home)
def hook(payload, env_override=None):
    e = dict(env)
    if env_override: e.update(env_override)
    r = subprocess.run([binary, "hook"], input=json.dumps(payload), text=True,
                       capture_output=True, env=e)
    if r.returncode != 0:
        raise SystemExit(f"hook exit {r.returncode}: {r.stderr}")
    return json.loads(r.stdout.strip() or "{}")
base = {"session_id": "ses_smoke", "cwd": "/tmp/repo"}
out = hook({**base, "hook_event_name": "SessionStart"})
ctx = out.get("hookSpecificOutput", {}).get("additionalContext", "")
assert "LeanCode mode: lean" in ctx, out
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "fix the failing test"})
assert "LeanCode mode: lean" in out["hookSpecificOutput"]["additionalContext"]
assert "prompt" not in out
# Natural deactivation.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "stop leancode and fix it"})
assert "additionalContext" not in out.get("hookSpecificOutput", {}), out
assert hook({**base, "hook_event_name": "Context"}) == {}
# Quoted example does not trigger.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": 'The docs say "stop leancode" as an example'})
assert "additionalContext" not in out.get("hookSpecificOutput", {}), out
# Natural activation.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "turn on leancode please"})
assert "LeanCode mode: lean" in out["hookSpecificOutput"]["additionalContext"]
# Explicit /leancode ultra via expanded command.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "LeanCode request: ultra"})
assert "now ultra" in out.get("prompt", ""), out
assert "LeanCode mode: ultra" in out["hookSpecificOutput"]["additionalContext"]
# Status reports current mode without changing it.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "LeanCode request: status"})
assert "LeanCode mode: ultra" in out.get("prompt", ""), out
# Minimal mode via explicit command and natural language.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "LeanCode request: minimal"})
assert "now minimal" in out.get("prompt", ""), out
assert "LeanCode mode: minimal" in out["hookSpecificOutput"]["additionalContext"], out
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "yagni please"})
assert "LeanCode mode: minimal" in out["hookSpecificOutput"]["additionalContext"], out
# Default mode config accepts minimal.
subprocess.run([binary, "config", "set", "default_mode", "minimal"], env=env, capture_output=True, text=True)
r = subprocess.run([binary, "config", "get", "default_mode"], env=env, capture_output=True, text=True)
assert r.stdout.strip() == "minimal", r.stdout
subprocess.run([binary, "config", "unset", "default_mode"], env=env, capture_output=True, text=True)
# Return to ultra so the following assertions see the mode they expect.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "LeanCode request: ultra"})
assert "now ultra" in out.get("prompt", ""), out
# Natural prompt while ultra keeps context.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "continue"})
assert "LeanCode mode: ultra" in out["hookSpecificOutput"]["additionalContext"]
# Raw slash command path.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "/leancode off"})
assert "is off" in out.get("prompt", ""), out
assert "additionalContext" not in out.get("hookSpecificOutput", {})
# Unknown argument.
out = hook({**base, "hook_event_name": "UserPromptSubmit", "prompt": "LeanCode request: weird"})
assert "not recognized" in out.get("prompt", ""), out
# Compression hook stores and returns handle; exact bytes recoverable.
big = "\n".join(f"2026-01-01T00:00:{i%60:02d} INFO line {i} " + "z"*40 for i in range(300))
out = hook({**base, "hook_event_name": "PostToolUse", "tool_name": "bash",
            "tool_response": {"content": big, "isError": False}})
assert "updatedToolOutput" in out, out
handle = out["compression"]["handle"]
assert handle.startswith("lc1:")
r = subprocess.run([binary, "retrieve", handle], capture_output=True, env=env)
assert r.stdout.decode() == big
# SessionEnd resets mode state to default for a new session.
assert hook({**base, "hook_event_name": "SessionEnd"}) == {}
out = hook({**base, "hook_event_name": "Context"})
assert "LeanCode mode: lean" in out["hookSpecificOutput"]["additionalContext"], out
# Malformed and disabled inputs fail open.
for raw in ["not json", "{}", '{"hook_event_name":"UserPromptSubmit"}']:
    r = subprocess.run([binary, "hook"], input=raw, text=True, capture_output=True, env=env)
    assert r.returncode == 0 and r.stdout.strip() == "{}", (raw, r.stdout, r.stderr)
r = subprocess.run([binary, "hook"], input=json.dumps({"hook_event_name":"SessionStart","session_id":"x"}),
                   text=True, capture_output=True, env={**env, "LEANCODE_DISABLE": "1"})
assert r.returncode == 0 and r.stdout.strip() == "{}", r.stdout
PY

# 7. Status, doctor and English-only output sanity.
"$BIN" status --json > "$TMP/status.json"
grep -q '"default_mode": "lean"' "$TMP/status.json" || fail "status missing default mode"
grep -q '"token_basis"' "$TMP/status.json" || fail "status missing token basis"
"$BIN" doctor --json > "$TMP/doctor.json"
grep -q '"state_directory"' "$TMP/doctor.json" || fail "doctor output invalid"
grep -q '"state_writable": true' "$TMP/doctor.json" || fail "doctor state check failed"
for f in "$TMP/status.json" "$TMP/stats.json" "$TMP/doctor.json"; do
  if LC_ALL=C grep -nP '[^\x00-\x7F]' "$f"; then
    fail "non-ASCII CLI output in $f"
  fi
done

# 8. Source integration files exist.
[ -f "$REPO/integrations/opencode/plugin/index.ts" ] || fail "plugin source missing"
[ -f "$REPO/integrations/opencode/commands/leancode.md" ] || fail "command source missing"
[ -f "$REPO/integrations/opencode/skills/leancode/SKILL.md" ] || fail "skill source missing"

echo "smoke tests passed"
