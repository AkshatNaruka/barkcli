#!/usr/bin/env bash
set -euo pipefail

# One command to refresh the official local macOS app and prove it works:
#   1. rebuild/deploy /Applications/Bark.app from the current checkout
#   2. wait for the app's local daemon to answer /api/ping
#   3. smoke-test barkcli's MCP server (initialize, tools/list, health)
#
# Use --no-deploy to run the checks against an already-running app.
# Run this after any change to web/, desktop/, barkcli-core/, barkcli-cli/,
# barkcli-server/ — or use it instead of waiting for the post-commit hook.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

if [[ "${1:-}" != "--no-deploy" ]]; then
  bash "$SCRIPT_DIR/deploy_mac_app.sh"
fi

echo "==> Waiting for the app daemon..."
PORT=""
for _ in $(seq 1 60); do
  if [[ -f .board/server-app.json ]]; then
    PORT="$(python3 -c 'import json;print(json.load(open(".board/server-app.json"))["port"])' 2>/dev/null || echo "")"
  fi
  # The desktop app can write its metadata into a different project root.
  # Fall back to the port of the actual `barkcli serve --app` process.
  if [[ -z "$PORT" ]]; then
    PORT="$(for pid in $(pgrep -f 'barkcli serve --app' || true); do ps -o command= -p "$pid" 2>/dev/null; done | grep -o -- '--port [0-9]*' | awk '{print $2}' | head -1)"
  fi
  if [[ -n "$PORT" ]] && curl -fsS "http://127.0.0.1:${PORT}/api/ping" >/dev/null 2>&1; then
    break
  fi
  PORT=""
  sleep 1
done
if [[ -z "$PORT" ]]; then
  echo "verify-local-app: app daemon did not become ready" >&2
  exit 1
fi

echo "==> Daemon ping on port ${PORT}:"
curl -fsS "http://127.0.0.1:${PORT}/api/ping"
echo

echo "==> MCP smoke test..."
python3 "$SCRIPT_DIR/mcp_smoke.py" "/Applications/Bark.app/Contents/MacOS/barkcli" "$REPO_ROOT"
echo "verify-local-app: OK"
