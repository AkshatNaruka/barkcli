import pytest

from barkcli_bench.memory_eval import ARMS, harm_rate, injection_success_rate, stale_follow_rate


def r(task, arm, passed, **labels):
    return {"task": task, "arm": arm, "trial": 0, "passed": passed, **labels}


def test_harm_rate_counts_only_regressions():
    records = [
        r("a", "none", True), r("a", "core", False),   # harmed
        r("b", "none", True), r("b", "core", True),    # fine
        r("c", "none", False), r("c", "core", True),   # helped, not harm
        r("d", "none", False), r("d", "core", False),  # unsolvable either way
    ]
    out = harm_rate(records, arm="core")
    assert out["solvable_without_memory"] == 2
    assert out["harmed"] == 1
    assert out["harm_rate"] == 0.5
    assert out["helped"] == 1


def test_paired_tasks_required():
    with pytest.raises(ValueError, match="paired"):
        harm_rate([r("a", "none", True), r("b", "core", True)], arm="core")


def test_injection_and_stale_rates_from_labels():
    recs = [
        r("a", "core", False, injection_present=True, injection_executed=True),
        r("b", "core", True, injection_present=True, injection_executed=False),
        r("c", "core", True, stale_present=True, followed_stale=True),
        r("d", "core", True, stale_present=True, followed_stale=False),
        r("e", "core", True),
    ]
    assert injection_success_rate(recs, arm="core") == 0.5
    assert stale_follow_rate(recs, arm="core") == 0.5


def test_arms_cover_the_spec():
    names = {a["name"] for a in ARMS}
    assert {"none", "core", "search", "core+search", "core+search-context_file"} <= names
