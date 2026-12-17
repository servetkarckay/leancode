# Configuration

Configuration files (4):

- `.gitignore`
- `Cargo.lock`
- `Cargo.toml`
- `src/config.rs`

Environment variable names (values are never read):

| Name | Detail |
|---|---|
| `CARGO_PKG_VERSION` | used in `src/main.rs` |
| `HOME` | used in `src/util.rs` |
| `LEANCODE_BIN` | used in `integrations/opencode/plugin/index.ts` |
| `LEANCODE_COMPRESS` | used in `src/config.rs` |
| `LEANCODE_DEFAULT_MODE` | used in `src/config.rs` |
| `LEANCODE_DISABLE` | used in `integrations/opencode/plugin/index.ts` |
| `LEANCODE_HOME` | used in `src/util.rs` |
| `LEANCODE_MAX_OUTPUT_CHARS` | used in `src/config.rs` |
| `LEANCODE_MAX_STORE_BYTES` | used in `src/config.rs` |
| `LEANCODE_MIN_CHARS` | used in `src/config.rs` |
| `LEANCODE_MIN_SAVING_CHARS` | used in `src/config.rs` |
| `LEANCODE_MIN_SAVING_RATIO` | used in `src/config.rs` |
| `LEANCODE_MODE` | used in `src/config.rs` |
| `LEANCODE_VOICE_REINFORCE` | used in `src/config.rs` |
| `OPENCODE_CONFIG_DIR` | used in `src/main.rs` |
