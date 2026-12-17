# Architecture

## Architecture summary

- Modules: 8 across 2 language group(s)
- Layer `integrations`: 1 module(s) [TypeScript]
- Layer `src`: 7 module(s) [Rust]
- Import edges: external=20, local=17, std=30, unresolved=4
- HTTP routes: 0 (0 verified, 0 inferred)
- Layers are derived from directory structure and imports; nothing is assumed that the code does not show.

> Status: `inferred` (medium) - id `architecture-summary`
> Sources: `integrations/opencode/plugin/index.ts`, `src/compress.rs`, `src/config.rs`, `src/hook.rs`, `src/main.rs`, `src/mode.rs`, `src/store.rs`, `src/util.rs`

```mermaid
flowchart LR
  integrations["integrations (3 files)"]
  src["src (7 files)"]
  tests["tests (1 files)"]
```
