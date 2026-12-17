# Changelog

All notable changes to this project are documented here.

## 0.3.0

### Added

- Configurable meaningful-shrink gate: `compress.min_saving_chars` and
  `compress.min_saving_ratio` (plus `LEANCODE_MIN_SAVING_CHARS` /
  `LEANCODE_MIN_SAVING_RATIO`).
- New environment overrides `LEANCODE_MAX_STORE_BYTES` and
  `LEANCODE_VOICE_REINFORCE`; precedence documented in one place.
- Blob-store LRU eviction with `blobs_evicted` accounting and a `leancode gc`
  command (quota enforcement, usage report).
- Expanded `doctor`: binary executability, registered plugin path, state
  permissions, blob usage, active disabling settings.
- `install-plugin` subcommand; `install.sh` no longer needs Node.js.
- File locking and atomic writes for session state and configuration.

### Fixed

- Mode keywords inside quoted examples and fenced code blocks no longer
  switch the session mode.
- `minimal` mode is consistently part of the documented mode set.

## 0.1.0

- Initial release: per-session voice modes (`off`, `lean`, `minimal`,
  `ultra`), deterministic tool-output trimming with recoverable blob storage,
  OpenCode plugin, and the `mode`, `compress`, `retrieve`, `stats`, `config`,
  `status` and `doctor` CLI commands.
