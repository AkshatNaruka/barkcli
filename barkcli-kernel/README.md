# barkcli-kernel

The substrate barkcli's management layer and (upcoming) native runtime run on. It holds no domain
logic — no git, boards, models or providers. Its one rule: **the append-only event log is the only
state**; everything else is derived from it.

Design: [spec §3](../docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md#3-architecture) ·
evidence: [ledger §2–§3](../docs/research/2026-12-03-harness-evidence.md#2-kernel-rules-from-harness-source).
Status: M1 in progress (core landed; services in M1b).

## Modules

| Module | Responsibility |
|---|---|
| `event` | Versioned event model: `Event`, `NewEvent`, `CoreEvent` kinds, plugin namespace, end reasons, tool status |
| `log` | SQLite WAL event log: row per event, per-session seqs, writer lock, format generation, barrier, rebuild, crash recovery |
| `projection` | Read models updated inside the append transaction (`ToolCallsProjection`); rebuildable by replay |
| `recover` | Closers for anything a crash left open (tool calls → `interrupted`, step/turn ends) |
| `writer` | Single writer actor per database: group commit, publish after commit, per-caller error isolation |
| `bus` | Never-blocking fan-out with one bounded queue per subscriber; slow subscribers are evicted |
| `stream` | Per-session reader: catch up from the log, follow the bus, resume after eviction with no gaps/duplicates |
| `cancel` | Cancellation tree (root → session → turn → tool) with typed causes |

## Invariants

- Projections depend only on per-session event order, so `EventLog::rebuild` reproduces them exactly.
- Unknown non-ignorable event kinds are refused on read and on write; plugin kinds (`plugin:<name>/<event>`) are always ignorable.
- No per-token events; one durable `assistant/attempt` per model call.
- `tool/call` is durable before side effects; recovery marks orphaned calls `interrupted` and never re-runs them.
- Storage never repairs; the resuming owner appends closers (`EventLog::recover_session`).
- One writer per database file (exclusive lock on `<db>.writer.lock`); readers never take the lock.
- WAL with `synchronous=NORMAL`; call `barrier()` before gate/merge decisions.
- Bundled SQLite ≥ 3.54.0.

## Test

```bash
cargo test -p barkcli-kernel
```
Includes a replay-determinism property test, a `kill -9` crash-recovery test, writer concurrency tests and stream eviction tests.
