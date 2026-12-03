#!/usr/bin/env bash
# Re-record the homepage run log (src/lib/recorded-run.ts) for free: a real
# `barkcli run` in a throwaway Python repo, with a scripted agent standing in
# for a paid model. Requires: a built barkcli (cargo build --bin barkcli),
# git, python3 with pytest.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BARK="${BARK:-$ROOT/target/debug/barkcli}"
WORK="$(mktemp -d /tmp/bark-demo-XXXX)"
AGENT="$WORK/.agent.sh"

cd "$WORK"
git init -q -b main
git config user.email demo@example.com
git config user.name demo
mkdir -p ratelimit tests
cat > ratelimit/__init__.py <<'PY'
"""Tiny HTTP client used by the demo."""

class Client:
    def __init__(self, transport):
        self.transport = transport

    def get(self, path):
        return self.transport(path)
PY
cat > tests/test_client.py <<'PY'
from ratelimit import Client

def test_get_passes_through():
    assert Client(lambda p: f"ok:{p}").get("/a") == "ok:/a"
PY
printf '[project]\nname = "ratelimit"\nversion = "0.1.0"\n\n[tool.pytest.ini_options]\npythonpath = ["."]\n' > pyproject.toml
printf '__pycache__/\n.pytest_cache/\n.agent.sh\n' > .gitignore
git add -A && git commit -qm "initial client"
BARK_NO_AUTO_UPDATE=1 "$BARK" init > /dev/null 2>&1
git add -A && git commit -qm "barkcli init"

# The scripted agent: barkcli passes the prompt file as $1 and runs this in
# the task's isolated worktree.
cat > "$AGENT" <<'SH'
#!/bin/sh
set -e
cat > ratelimit/bucket.py <<'PY'
import time

class TokenBucket:
    """Allow `rate` calls per second with bursts up to `capacity`."""

    def __init__(self, rate, capacity, clock=time.monotonic):
        self.rate, self.capacity, self.clock = rate, capacity, clock
        self.tokens, self.last = capacity, clock()

    def take(self):
        now = self.clock()
        self.tokens = min(self.capacity, self.tokens + (now - self.last) * self.rate)
        self.last = now
        if self.tokens >= 1:
            self.tokens -= 1
            return True
        return False
PY
cat > tests/test_bucket.py <<'PY'
from ratelimit.bucket import TokenBucket

def test_burst_then_refill():
    t = [0.0]
    b = TokenBucket(rate=2, capacity=2, clock=lambda: t[0])
    assert b.take() and b.take() and not b.take()
    t[0] = 0.5
    assert b.take()
PY
SH
chmod +x "$AGENT"

BARKCLI_AGENT_CMD="$AGENT" BARK_NO_AUTO_UPDATE=1 NO_COLOR=1 \
  "$BARK" run "Add a token-bucket rate limiter to the API client" --offline --yes
echo
echo "recorded in $WORK"
