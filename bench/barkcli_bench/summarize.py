"""Summarize Harbor trial results. Errors and timeouts score 0 (Terminal-Bench rule)."""
from __future__ import annotations

import json
import random
import sys
from collections import defaultdict


def _score(trial: dict) -> float:
    if trial.get("status") != "ok" or trial.get("reward") is None:
        return 0.0
    return float(trial["reward"])


def summarize(trials: list[dict], resamples: int = 10_000, seed: int = 0) -> dict:
    by_task: dict[str, list[float]] = defaultdict(list)
    for trial in trials:
        by_task[trial["task"]].append(_score(trial))
    tasks = sorted(by_task)
    if not tasks:
        return {"tasks": 0, "trials": 0, "pass_at_1": 0.0, "pass_at_k": 0.0,
                "pass_hat_k": 0.0, "ci95": [0.0, 0.0], "per_task": {}}
    per_task = {task: sum(by_task[task]) / len(by_task[task]) for task in tasks}
    means = [per_task[t] for t in tasks]
    pass_at_1 = sum(means) / len(means)
    pass_at_k = sum(1 for t in tasks if max(by_task[t]) >= 1.0) / len(tasks)
    pass_hat_k = sum(1 for t in tasks if min(by_task[t]) >= 1.0) / len(tasks)
    rng = random.Random(seed)
    boots = sorted(
        sum(rng.choice(means) for _ in means) / len(means) for _ in range(resamples)
    )
    lo = boots[int(0.025 * resamples)]
    hi = boots[min(int(0.975 * resamples), resamples - 1)]
    return {"tasks": len(tasks), "trials": len(trials), "pass_at_1": pass_at_1,
            "pass_at_k": pass_at_k, "pass_hat_k": pass_hat_k, "ci95": [lo, hi],
            "per_task": per_task}


def main(path: str) -> None:
    with open(path, encoding="utf-8") as fh:
        trials = [json.loads(line) for line in fh if line.strip()]
    print(json.dumps(summarize(trials), indent=2, sort_keys=True))


if __name__ == "__main__":
    main(sys.argv[1])
