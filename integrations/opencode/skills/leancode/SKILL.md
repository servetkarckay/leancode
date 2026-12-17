---
name: LeanCode
description: Use LeanCode's terse response mode and recoverable tool-output compression when working in an OpenCode repository where the plugin is installed.
---

# LeanCode

## Voice mode

LeanCode learns a per-session response mode. Active modes add a short ruleset to the session context:

- `lean` - answer first, no filler, short sentences, every technical fact kept.
- `minimal` - smallest change that fully solves the task; no speculative generality; one-read replies ("yagni", "smallest change", "ponytail").
- `ultra` - fragments, one word when one word is enough, each fact once.
- `off` - normal response style.

The user switches modes with `/leancode`, `/leancode minimal`, `/leancode ultra`, `/leancode off`, or `/leancode status`. Natural language also works: "turn on leancode", "be brief", "less tokens", "stop leancode", "normal mode". Quoted examples and fenced code blocks are ignored by mode detection.

Never claim token savings unless the current session supplied measured usage. LeanCode's local figures are estimates based on a 4-chars-per-token approximation, not provider billing.

## Recoverable tool-output compression

Large tool outputs may be replaced with a smaller form plus a note:

```text
[leancode: log/important-lines trimmed 29729 -> 818 chars (...). Exact original stored as lc1:<sha256>. Recover with: leancode retrieve lc1:<sha256>]
```

The exact original bytes are stored under `~/.leancode/blobs` by default. To read the full output, either:

- call the `leancode_retrieve` tool with the handle, or
- run `leancode retrieve <handle>` in a shell.

Use the recovered original when the compressed form lacks a detail needed for the task. Do not guess missing lines.

## CLI

```bash
leancode status
leancode mode
leancode mode status --session <id>
leancode compress --file large.log
leancode retrieve lc1:<hex>
leancode stats
leancode gc --dry-run
leancode config show
leancode doctor
```

State lives under `~/.leancode` by default. Override it with `LEANCODE_HOME`.
