from barkcli_bench.summarize import summarize


def t(task, trial, reward, status="ok"):
    return {"task": task, "trial": trial, "reward": reward, "status": status}


def test_errors_and_timeouts_count_as_zero():
    trials = [t("a", 0, 1.0), t("a", 1, None, "error"), t("b", 0, 1.0), t("b", 1, 1.0, "timeout")]
    s = summarize(trials)
    assert s["trials"] == 4
    assert s["per_task"] == {"a": 0.5, "b": 0.5}
    assert s["pass_at_1"] == 0.5


def test_pass_at_k_and_pass_hat_k():
    trials = [t("a", 0, 1.0), t("a", 1, 0.0), t("b", 0, 0.0), t("b", 1, 0.0), t("c", 0, 1.0), t("c", 1, 1.0)]
    s = summarize(trials)
    assert abs(s["pass_at_k"] - 2 / 3) < 1e-9   # a and c solved at least once
    assert abs(s["pass_hat_k"] - 1 / 3) < 1e-9  # only c solved every time


def test_ci_brackets_point_estimate_and_is_deterministic():
    trials = [t(f"task{i}", j, float((i + j) % 2)) for i in range(20) for j in range(3)]
    s1, s2 = summarize(trials), summarize(trials)
    lo, hi = s1["ci95"]
    assert lo <= s1["pass_at_1"] <= hi
    assert s1["ci95"] == s2["ci95"]
