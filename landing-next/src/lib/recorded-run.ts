/**
 * A real `barkcli run`, recorded 2026-12-03 on macOS in a throwaway Python
 * repo. The coding agent was a script (BARKCLI_AGENT_CMD) instead of a paid
 * model, so the run is free and reproducible — everything else (intake,
 * plan, isolated worktree, pytest gate, guard, merge, receipt) is barkcli.
 *
 * Reproduce: `bash landing-next/scripts/record-demo.sh` (prints the same
 * transcript; run ids and hashes differ per run).
 *
 * `text` is copied verbatim from the transcript. `kind` is our label for the
 * step the line belongs to; nothing is invented or reordered.
 */
export type RunLineKind = "intake" | "plan" | "backend" | "task" | "run" | "agent" | "gate" | "guard" | "merge" | "receipt";

export interface RunLine {
  kind: RunLineKind;
  text: string;
}

export const RECORDED_RUN = {
  command: 'barkcli run "Add a token-bucket rate limiter to the API client" --offline --yes',
  recordedAt: "2026-12-03",
  agent: "scripted agent (BARKCLI_AGENT_CMD)",
  lines: [
    { kind: "intake", text: "OK Intake: card add-a-token-bucket-rate-limiter-to-the-api-client created" },
    { kind: "plan", text: "OK Plan: 4 tasks decomposed" },
    { kind: "backend", text: "OK Backend: agent-cmd" },
    { kind: "task", text: "▶ Add a token-bucket rate limiter to the API client - Design (attempt 1/3)" },
    { kind: "run", text: "  · checkpoint pinned bark/try/task-6b7c0ac2-309f-4e4c-835a-d36e35898e4f/1" },
    { kind: "run", text: "  · context 3.1 KB · ~0.8k tokens (ctx-583ae58ef2bde52e)" },
    { kind: "agent", text: "… agent finished (exit Some(0), verdict: none)" },
    { kind: "gate", text: "Gate: gate `python3 -m pytest -q …`" },
    { kind: "gate", text: "✔ gate passed" },
    { kind: "guard", text: "✔ guard: 0 finding(s) (0 error(s), 0 warning(s))" },
    { kind: "merge", text: "✔ merged bark/task-6b7c0ac2-309f-4e4c-835a-d36e35898e4f" },
    { kind: "receipt", text: "✔ receipt rcpt_3e5d8ddf6161 → .board/receipts/rcpt_3e5d8ddf6161.json" },
  ] satisfies RunLine[],
  /** From the run's report and receipt (rcpt_3e5d8ddf6161). */
  summary: {
    tasks: 4,
    completed: 4,
    failed: 0,
    seconds: 3,
    gate: "python3 -m pytest -q",
    testsPassed: 2,
    diff: { files: 2, additions: 25, paths: ["ratelimit/bucket.py", "tests/test_bucket.py"] },
  },
} as const;
