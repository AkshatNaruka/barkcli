#!/usr/bin/env bash
set -euo pipefail

# Enforce the 15 MiB CLI size budget from docs/superpowers/specs/2026-12-09-lightweight-release-profile-design.md.
# Also proves the release binary still exposes the MCP server.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

LIMIT_BYTES=$((15 * 1024 * 1024))

if [[ "$(uname -s)" != "Darwin" ]]; then
  # `packed` debuginfo is macOS/Windows-only; keep the same optimization and
  # external debug artifact policy with the platform default on Linux.
  export CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=off
fi

cargo build --release -p barkcli
BINARY="target/release/barkcli"
BYTES=$(stat -f%z "$BINARY" 2>/dev/null || stat -c%s "$BINARY")
GZIP_BYTES=$(gzip -9 -c "$BINARY" | wc -c | tr -d ' ')
MIB=$(python3 -c "print(f'{${BYTES}/1048576:.2f}')")

echo "size-gate: $BINARY = $BYTES bytes ($MIB MiB), gzip $GZIP_BYTES bytes"
if (( BYTES > LIMIT_BYTES )); then
  echo "size-gate: FAIL — $BYTES > $LIMIT_BYTES bytes (15 MiB)" >&2
  exit 1
fi

python3 "$SCRIPT_DIR/mcp_smoke.py" "$BINARY" "$REPO_ROOT"
echo "size-gate: PASS"
