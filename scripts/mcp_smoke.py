#!/usr/bin/env python3
"""Smoke-test barkcli's MCP server over stdio JSON-RPC.

Used by scripts/verify_local_app.sh so every local-app refresh proves the
management-layer tools are callable, not just that the binary launches.
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REQUESTS = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    {
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {"name": "health", "arguments": {}},
    },
]


def main() -> int:
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else "target/release/barkcli").resolve()
    root = Path(sys.argv[2] if len(sys.argv) > 2 else ".").resolve()
    if not binary.exists():
        print(f"mcp-smoke: binary not found: {binary}", file=sys.stderr)
        return 1

    payload = "".join(json.dumps(request) + "\n" for request in REQUESTS)
    result = subprocess.run(
        [str(binary), "mcp"],
        input=payload,
        text=True,
        capture_output=True,
        cwd=root,
        timeout=30,
    )
    if result.returncode != 0:
        print(f"mcp-smoke: server exited {result.returncode}: {result.stderr.strip()}", file=sys.stderr)
        return 1

    responses = [json.loads(line) for line in result.stdout.splitlines() if line.strip()]
    if len(responses) != len(REQUESTS):
        print(f"mcp-smoke: expected {len(REQUESTS)} responses, got {len(responses)}", file=sys.stderr)
        return 1
    for response in responses:
        if response.get("error"):
            print(f"mcp-smoke: JSON-RPC error: {response['error']}", file=sys.stderr)
            return 1

    tools = responses[1]["result"]["tools"]
    names = {tool["name"] for tool in tools}
    if len(names) != len(tools) or "health" not in names:
        print("mcp-smoke: tools/list is missing or duplicated the health tool", file=sys.stderr)
        return 1

    health_text = responses[2]["result"]["content"][0]["text"]
    health = json.loads(health_text)
    if health.get("ok") is not True:
        print(f"mcp-smoke: health tool reported not ok: {health}", file=sys.stderr)
        return 1
    print(
        f"mcp-smoke: OK — {len(tools)} tools, health ok "
        f"(board={health.get('board')}, boards={health.get('boards')}, cards={health.get('cards')})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
