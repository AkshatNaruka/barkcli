#!/usr/bin/env python3
"""Deterministic OpenAEO-compatible answer scorer.

Reads saved, verbatim AI answers from answers/<engine>/<prompt-id>.md and writes
results.json. It counts names and cited URLs only — it never invents answers,
rankings or statistics. An answer is one sample; treat one sample as directional.
"""
from __future__ import annotations

import json
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent
URL_RE = re.compile(r"https?://[^\s)\]>\"]+")


def load_brand() -> dict:
    return json.loads((ROOT / "brand.json").read_text())


def brand_terms(brand: dict) -> list[str]:
    return [brand["brand"], *brand.get("aliases", [])]


def competitor_terms(brand: dict) -> dict[str, list[str]]:
    result: dict[str, list[str]] = {}
    for name, info in brand.get("competitors", {}).items():
        aliases = [name]
        if isinstance(info, dict):
            aliases.extend(info.get("aliases", []))
        result[name] = aliases
    return result


def mentions(text: str, terms: list[str]) -> list[str]:
    lower = text.lower()
    return [term for term in terms if re.search(r"\b" + re.escape(term.lower()) + r"\b", lower)]


def score_file(path: Path, brand: dict) -> dict:
    text = path.read_text()
    competitor_hits = competitor_terms(brand)
    own = mentions(text, brand_terms(brand))
    comps = {
        name: hits
        for name, terms in competitor_hits.items()
        if (hits := mentions(text, terms))
    }
    urls = sorted(set(URL_RE.findall(text)))
    own_domain = brand["domain"]
    cited_own = any(own_domain in url or "barkcli" in url for url in urls)
    # "Recommended" is a heuristic over explicit recommendation language.
    recommend = bool(
        re.search(
            r"(recommend|best (?:for|choice)|choose|go with|I'd pick)[^\n]{0,120}"
            + re.escape(brand["brand"]),
            text,
            re.IGNORECASE,
        )
    )
    return {
        "engine": path.parent.name,
        "prompt": path.stem,
        "brand_mentions": own,
        "competitor_mentions": comps,
        "cited_urls": urls,
        "cited_own_domain": cited_own,
        "recommended": recommend,
        "sample": True,
    }


def main() -> int:
    brand = load_brand()
    answer_files = sorted((ROOT / "answers").glob("*/*.md")) if (ROOT / "answers").is_dir() else []
    if not answer_files:
        result = {
            "status": "awaiting_answers",
            "checked_at": None,
            "note": "No verbatim AI answers collected yet. Follow paste-pack.md; never fabricate answers.",
            "samples": [],
        }
        (ROOT / "results.json").write_text(json.dumps(result, indent=2) + "\n")
        print("No answers yet — wrote an honest awaiting_answers result.")
        return 0

    samples = [score_file(path, brand) for path in answer_files]
    engines = Counter(sample["engine"] for sample in samples)
    result = {
        "status": "scored",
        "brand": brand["brand"],
        "sample_count": len(samples),
        "engines": dict(engines),
        "samples": samples,
        "caveat": "Each answer is one sample from one day. One engine is directional only.",
    }
    (ROOT / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"Scored {len(samples)} answers across {len(engines)} engines.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
