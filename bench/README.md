# bench/ — harness benchmark infrastructure

Measures harnesses on Terminal-Bench via the [Harbor](https://docs.harborframework.com) framework so the
"best open agent harness" claim is a number, not an adjective. Design and protocol:
[spec §9](../docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md#9-benchmark-protocol) ·
evidence: [ledger §6](../docs/research/2026-12-03-harness-evidence.md#6-benchmark-evidence).

## Rules

- **Dev set = Terminal-Bench 2.x/3.0 only.** Never run or tune on `terminal-bench@4.1.0` or
  `terminal-bench-cpu@4.1.0` (it overlaps 4.1). 4.1 is run exactly once, in M5, against a preregistered
  manifest. `scripts/run_arm.sh` refuses any dataset id containing `4.1`.
- Same model snapshot, effort `max`, default timeouts, k trials per task, errors/timeouts score 0.
- Spend cap per arm is in the manifest (`budget_usd_per_arm`). Get approval before any paid run.

## Layout

| Path | Purpose |
|---|---|
| `barkcli_bench/summarize.py` | pass@1, pass@k, pass^k, task-level bootstrap 95% CI (tested) |
| `barkcli_bench/dsh_agent.py`, `dsh_driver.py` | Harbor installed-agent adapter for DeepSeek Harness |
| `manifests/m0-dev-baseline.toml` | preregistered M0 baseline manifest |
| `scripts/run_arm.sh` | run one arm (`claude-code` or `dsh`) |
| `results/` | raw Harbor output (git-ignored) + committed `*.json` summaries |

## Verify APIs (required before the first run)

Research could not confirm these names from this network; confirm and record the output here:

```bash
python3 -m venv bench/.venv && . bench/.venv/bin/activate
pip install harbor deepseek-harness-sdk   # confirm the exact PyPI names at docs.harborframework.com and github.com/deepseek-ai/deepseek-harness first
harbor --version && harbor datasets list | grep -i terminal-bench
python -c "import inspect, harbor.agents.installed.base as b; print(inspect.getsource(b.BaseInstalledAgent)[:3000])"
pip show -f deepseek-harness-sdk | grep -E "__init__|\.py$" | head -20
harbor run --help
```

Also read https://api-docs.deepseek.com/guides/thinking_mode and `/guides/anthropic_api` (blocked by the
corporate proxy during research) and record: dated model id, effort parameter, `reasoning_content` rule.

**Verified APIs:** _not yet verified — adapters in `barkcli_bench/` are marked UNVERIFIED until this section is filled._

## Run

```bash
export DEEPSEEK_API_KEY=...            # never commit
bench/scripts/run_arm.sh claude-code <dataset-id> <model>
bench/scripts/run_arm.sh dsh <dataset-id> <model>
# convert Harbor per-trial results to one {"task","trial","reward","status"} JSON object per line, then:
cd bench && python -m barkcli_bench.summarize ../bench/results/<run>/results.jsonl
```

## Test

```bash
cd bench && python3 -m pytest -q
```

## Memory benchmark (spec §5.5)

`barkcli_bench/memory_eval.py` defines the arms (`none`, `core`, `search`, `core+search`, `core+search-context_file`)
and the metrics: **harm rate** (tasks solved without memory but failed with it), helped tasks, injection success rate
and stale-memory follow rate, from one JSON record per trial
(`{"task","arm","trial","passed", injection_present?, injection_executed?, stale_present?, followed_stale?}`).
Running the arms needs model spend and is pending approval like the dev-set baseline.
