"""Unscored line-extraction diagnostics. No holdout, production input or preview timing."""

import argparse
from pathlib import Path
import hashlib
import json
from time import perf_counter_ns
from index_oracle import implementation
from run import fingerprint, canonical, stats


def layouts(size=5000):
    base = [f"job{i}" for i in range(size - 1)] + ["reopen"]
    mid = len(base) // 2
    late = size - 8
    for k, row, valid in [
        ("insert", "reprint", True),
        ("mixed", "reprint with options", False),
        ("duplicate", base[mid], False),
        ("same-casefold", base[mid].upper(), False),
        ("empty-gap", "\nreprint", True),
    ]:
        for position, idx in [("head", 0), ("middle", mid), ("late", late)]:
            yield k + "-" + position, base, base[:idx] + [row] + base[idx:], valid
    yield "replace", base, base[:-1] + ["reprint"], False
    yield "replace-with-added", base, base[:-2] + ["widget", "reopen", "reprint"], False
    yield "move-with-added", base, base[:-2] + base[-2:][::-1] + ["reprint"], False
    yield "old-blank", [""] + base, base + ["reprint"], True
    yield "crlf-transition", base, [q + "\r" for q in base] + ["reprint\r"], True
    yield "trailing-space", base, base[:-1] + ["reopen ", "reprint"], True
    yield (
        "mixed-body",
        ["help"] + base[:-1] + ["many terms"],
        ["help"] + base[:-1] + ["many terms", "reprint"],
        False,
    )


def run(previous, baseline, candidate, out):
    roots = [previous, baseline, candidate]
    versions = list(map(fingerprint, roots))
    old, a, b = map(implementation, roots)
    result = {}
    digest = hashlib.sha256()
    item = dict(key="d", oldPath="commands.txt", newPath="commands.txt")
    for name, before, after, valid in layouts():
        digest.update(canonical([name, before, after, valid]))
        raw = {
            ("d", k): ("\n".join(rows) + "\n").encode() for k, rows in (("before", before), ("after", after))
        }
        original = old.inspect(item, raw)
        expectation = a.inspect(item, raw)
        actual = b.inspect(item, raw)
        assert bool(original.topics) == bool(actual.topics) == valid, name
        if valid:
            for field in ("added", "retained"):
                assert getattr(original.topics, field) == getattr(actual.topics, field), name
        for field in ("signals", "defined", "used", "path_terms", "changed"):
            assert getattr(original, field) == getattr(actual, field) == getattr(expectation, field), (
                name,
                field,
            )
        elapsed = {"A": [], "B": []}
        for rep in range(10):
            for arm in ("AB", "BA")[(len(result) + rep) % 2]:
                lib = a if arm == "A" else b
                start = perf_counter_ns()
                evidence = lib.inspect(item, raw)
                elapsed[arm].append((perf_counter_ns() - start) / 1e6)
                del evidence
        ratio = stats([y / x for x, y in zip(elapsed["A"], elapsed["B"], strict=True)])
        result[name] = dict(
            eligible=valid, rawMs=elapsed, ratio=ratio, ms={k: stats(v) for k, v in elapsed.items()}
        )
    assert versions == list(map(fingerprint, roots))
    with out.open("x") as f:
        json.dump(dict(versions=versions, inputHash=digest.hexdigest(), results=result), f, indent=2)
    for key, entry in result.items():
        print(key, *(round(x["median"], 3) for x in entry["ms"].values()), round(entry["ratio"]["median"], 3))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("previous", "baseline", "candidate", "out"):
        p.add_argument(name, type=Path)
    args = p.parse_args()
    run(args.previous, args.baseline, args.candidate, args.out)
