# LeanCode

Terse agent voice and recoverable tool-output trimming for OpenCode, in two
mechanisms:

1. **Terse voice modes** - `lean`, `minimal` and `ultra` response styles,
   tracked per session and reinforced through the system context. Modes
   switch by slash command or natural language and persist for the session.
2. **Recoverable tool-output trimming** - large logs, JSON, diffs, test
   reports, terminal output, code listings, search results, tables and prose
   are replaced with a smaller deterministic form. The exact original bytes
   are stored locally and can be retrieved by handle.

An independent Rust implementation of the ideas in
[JuliusBrussee/caveman](https://github.com/JuliusBrussee/caveman); no source
code was copied (see `NOTICE`).

## Features

- Native Rust binary (`leancode`) with no runtime dependencies.
- OpenCode 2.x plugin that forwards hook events and fails open on every error.
- Per-session modes: `off`, `lean`, `minimal`, `ultra`.
- `/leancode`, `/leancode minimal`, `/leancode ultra`, `/leancode off`,
  `/leancode status`.
- Natural-language switches such as "turn on leancode", "be brief", "less
  tokens", "stop leancode", "normal mode", "yagni", "ponytail". Quoted
  examples and fenced code blocks are ignored.
- Deterministic content detection and trimming for JSON, logs, diffs,
  terminal output, test reports, code, search results, tables and text.
- Content-addressed local blob store with exact-byte retrieval, LRU eviction
  under a configurable quota and a `gc` command.
- Durable state: temp-write + fsync + rename and file locking for session
  state and configuration.
- Local estimated token accounting (4 chars/token). These are estimates, not
  provider usage or billing.
- CLI for modes, compression, retrieval, statistics, configuration and health
  checks.
- English-only interface and documentation.

## Install

Requirements: Rust toolchain (`cargo`). No Node.js required: the installer
and plugin registration are pure Rust (`leancode install-plugin`).

```bash
cd /root/leancode
./install.sh
```

The installer:

1. Builds `target/release/leancode` (offline by default; set
   `LEANCODE_ONLINE=1` to allow Cargo network access).
2. Atomically installs the binary to `~/.config/opencode/bin/leancode`.
3. Writes the embedded OpenCode plugin/command/skill and registers the plugin
   in `opencode.json` (all existing plugins, MCP servers and other keys are
   preserved).
4. Symlinks `/usr/local/bin/leancode` when writable, otherwise prints a clear
   fallback command with the binary path.

## Quick start

```bash
leancode mode                     # current mode
leancode mode set ultra --session <id>
leancode compress --file large.log # trim + store the original
leancode retrieve lc1:<sha256>     # exact original back
leancode stats                    # local estimates
leancode gc --dry-run             # blob quota report
leancode doctor
```

Inside OpenCode: `/leancode`, `/leancode minimal`, `/leancode ultra`,
`/leancode off`, `/leancode status`.

## Modes

| Mode | Behavior |
|---|---|
| `off` | Normal response style. No context injection. |
| `lean` | Answer first. No filler, hedging or recaps. Short sentences. Every technical fact kept. |
| `minimal` | Smallest change that fully solves the task. No speculative generality, no dependency additions without a reason. One-read replies. |
| `ultra` | Fragments. One word when one word is enough. Each fact once. Payload only. |

All active modes keep code, commands, paths, API names, error strings,
numbers, units and negations verbatim. Security warnings, irreversible
actions, confusing questions, commits and files persisted outside chat
switch to normal English. Modes persist until the user says "stop leancode"
or "normal mode".

## Tool-output compression

OpenCode's `tool.hook("execute.after")` sends each completed tool result to
`leancode hook`. If the output is large enough, LeanCode:

1. Detects the content type deterministically.
2. Applies a type-specific trim.
3. Stores the exact original bytes under `~/.leancode/blobs/<sha256>`.
4. Replaces the tool result with the trimmed form plus a recovery note.

Compression only replaces output when the result is meaningfully smaller:
it must save at least `compress.min_saving_ratio` percent of the original
length and at least `compress.min_saving_chars` characters.

The blob store is capped by `compress.max_store_bytes`; when the quota is
exceeded the least recently used blobs are evicted first (the blob just
stored is always kept; `stats.json` tracks `blobs_evicted`). `leancode gc`
enforces the quota on demand.

## Configuration

Global configuration lives at `~/.leancode/config.json` (override with
`LEANCODE_HOME`). A repository's state directory can contain its own
`config.json` that overrides global settings for that repository.

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Master switch. |
| `default_mode` | `"lean"` | `off`, `lean`, `minimal` or `ultra` at session start. |
| `voice_reinforce` | `true` | Inject the active mode rules into the system context. |
| `compress.enabled` | `true` | Master switch for tool-output trimming. |
| `compress.tool_output` | `true` | Trim tool outputs (not just CLI compression). |
| `compress.min_chars` | `1500` | Minimum input size before trimming. |
| `compress.max_output_chars` | `12000` | Cap for the trimmed output. |
| `compress.max_store_bytes` | `268435456` | Blob-store quota (256 MiB). |
| `compress.min_saving_chars` | `0` | Minimum absolute saving to replace output. |
| `compress.min_saving_ratio` | `5` | Minimum saving as a percent of the original. |

Environment overrides: `LEANCODE_HOME`, `LEANCODE_DISABLE`,
`LEANCODE_DEFAULT_MODE`, `LEANCODE_MODE`, `LEANCODE_COMPRESS`,
`LEANCODE_MIN_CHARS`, `LEANCODE_MAX_OUTPUT_CHARS`,
`LEANCODE_MAX_STORE_BYTES`, `LEANCODE_VOICE_REINFORCE`,
`LEANCODE_MIN_SAVING_CHARS`, `LEANCODE_MIN_SAVING_RATIO`.

Precedence, in one place: environment (`LEANCODE_*`) > `config.json` >
built-in defaults.

## Architecture

- `src/mode.rs` - mode parsing, session state, context rules.
- `src/compress.rs` - content detection and deterministic trimming.
- `src/store.rs` - content-addressed blob store, statistics, LRU eviction.
- `src/config.rs` - layered configuration.
- `src/hook.rs` - OpenCode hook dispatcher (fails open).
- `src/util.rs` - state directory, atomic writes, locking.
- `src/main.rs` - CLI.

## Development

```bash
cargo test --offline
cargo build --release --offline
./tests/smoke.sh
```

Unit tests cover mode parsing (quoted and fenced examples ignored),
compression strategies, UTF-8-safe multi-byte handling, the meaningful-shrink
gate, blob-store handle validation with LRU eviction, and configuration
precedence.

## License

MIT. See `LICENSE` and `NOTICE`.
