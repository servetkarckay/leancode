#!/usr/bin/env bash
# Build LeanCode and install the Rust binary, OpenCode plugin, command and
# skill into the global OpenCode configuration. No Node.js required.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OPENCODE_CONFIG="${OPENCODE_CONFIG_DIR:-$HOME/.config/opencode}"
STATE_HOME="${LEANCODE_HOME:-$HOME/.leancode}"
CARGO_FLAGS=(--release --manifest-path "$REPO/Cargo.toml")
if [ "${LEANCODE_ONLINE:-0}" != "1" ]; then
  CARGO_FLAGS+=(--offline)
fi

export PATH="$HOME/.cargo/bin:$PATH"

echo "[1/4] Building leancode (release)..."
cargo build "${CARGO_FLAGS[@]}"

echo "[2/4] Installing binary atomically to $OPENCODE_CONFIG/bin"
mkdir -p "$OPENCODE_CONFIG/bin"
install -m 755 "$REPO/target/release/leancode" "$OPENCODE_CONFIG/bin/leancode.new"
mv -f "$OPENCODE_CONFIG/bin/leancode.new" "$OPENCODE_CONFIG/bin/leancode"

echo "[3/4] Installing plugin/command/skill and registering plugin (Rust)"
"$OPENCODE_CONFIG/bin/leancode" install-plugin --config-dir "$OPENCODE_CONFIG"

echo "[4/4] Initializing state directory at $STATE_HOME"
mkdir -p "$STATE_HOME"
LEANCODE_HOME="$STATE_HOME" "$OPENCODE_CONFIG/bin/leancode" init

echo "Done. Try: leancode status  or  /leancode"
