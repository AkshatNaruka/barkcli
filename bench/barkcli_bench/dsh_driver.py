"""Drive DeepSeek Harness on one task instruction. Runs inside the Harbor container.

UNVERIFIED API: module/class/argument names come from research notes
(docs/research/2026-12-03-harness-evidence.md §6). Confirm against the installed
`deepseek-harness-sdk` before the first run (bench/README.md "Verify APIs").
"""
import os
import sys
import uuid

from deepseek_harness import DeepSeekHarness  # confirm module/class name


def main() -> int:
    instruction = sys.stdin.read()
    harness = DeepSeekHarness(
        provider="deepseek-official",
        model=os.environ["DSH_MODEL"],
        profile="sdk-minimal",
        cwd=os.environ.get("TASK_CWD", "/app"),
        dsh_home=f"/tmp/dsh-home-{uuid.uuid4().hex}",
        session_id=uuid.uuid4().hex,
        config={"reasoningEffort": "max", "dsh_session_log": {"enabled": False}},
    )
    harness.run(instruction)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
