"""Supplemental equivalence checks against the earlier two-pass topic reader. Only synthetic inputs."""

import argparse
import hashlib
import importlib
from itertools import product
import json
from pathlib import Path
import sys
from run import canonical, fingerprint


def implementation(folder):
    # Only use the pinned project strategies. Never import the code under review.
    sys.path.insert(0, str(folder / "scripts"))
    try:
        module = importlib.import_module("group")
        assert Path(module.__file__).resolve().is_relative_to(folder.resolve())
        assert Path(module.pack.__file__).resolve().is_relative_to(folder.resolve())
        return module
    finally:
        sys.path.pop(0)
        sys.modules.pop("pack", None)
        sys.modules.pop("group", None)


def generate():
    for extension, header, fmt, sep, word in product(
        ("md", "txt", "markdown", "rst", "tsv"),
        ("", "# Guide\n", "  # Guide\n", "## Title\n"),
        ("{}", "- {}", "`{}`", "  - `{}`", "## {}", "### {}", "*    {}", "    {}"),
        ("\n", "\r\n"),
        ("reopen", "打开", "faß", "_3x"),
    ):

        def lines(names):
            return header.replace("\n", sep) + sep.join(fmt.format(w) for w in names) + sep

        old = [word, "type", "Widget"]
        for op, left, right in [
            ("append", old, old + ["reprint"]),
            ("prepend", old, ["reprint"] + old),
            ("both", old, ["action", word, "type", "refresh", "Widget", "reprint"]),
            ("gap", old, [word, "", "type", "Widget", "reprint"]),
            ("change", old, [word, "type", "Screen", "reprint"]),
            ("case", old, old + ["reprint", "Widget".swapcase()]),
            ("duplicate", old, ["Widget"] + old + ["reprint"]),
            ("move", old, ["type", word, "Widget", "reprint"]),
            ("invalid", old, old + ["reprint()"]),
            ("mixed", old, old + ["- reprint"]),
            ("padding", old, old + ["reprint"]),
            ("no final lf", old, old + ["reprint"]),
        ]:
            a, b = lines(left), lines(right)
            if op == "padding":
                b = b.replace(sep, " \t" + sep, 1)
            if op == "no final lf":
                b = b.removesuffix(sep)
            yield extension, op, a, b
    for n in (1, 2, 199, 200, 1000, 5000):
        for heading in ("", "# Guide\n"):
            for prefix in ("", "- ", "## "):
                for variation in ("unaltered", "spaced", "leading", "blank", "changeTrailing", "duplicate"):
                    rows = [prefix + f"job{i}" for i in range(n)] + [
                        prefix + "type",
                        prefix + "Widget",
                        prefix + "reopen",
                    ]
                    new = [prefix + "reprint"] + rows + [prefix + "refresh"]
                    if variation == "spaced":
                        new[n] += "\t"
                    elif variation == "leading":
                        new[1] = "  " + new[1]
                    elif variation == "blank":
                        new[2:2] = [""]
                    elif variation == "changeTrailing":
                        new[n] += "\r"
                    elif variation == "duplicate":
                        new.append(prefix + "job0")
                    yield "md", variation, heading + "\n".join(rows), heading + "\n".join(new)


def run(reference, candidate, out):
    versions = list(map(fingerprint, (reference, candidate)))
    a, b = map(implementation, (reference, candidate))
    goals = [dict(id="a", terms=["reopen", "打开", "faß", "_3x"]), dict(id="b", terms=["reprint", "refresh"])]
    spec = a.vocabulary(goals)
    stats = dict(total=0, eligible=0, direct=0, normalized=0, rejected=0, bySuffix={})
    digest = hashlib.sha256()
    for ext, shape, old, new in generate():
        stats["total"] += 1
        stats["bySuffix"][ext] = stats["bySuffix"].get(ext, 0) + 1
        item = dict(key="d", oldPath="help." + ext, newPath="help." + ext)
        data = {("d", "before"): old.encode(), ("d", "after"): new.encode()}
        digest.update(canonical([ext, shape, old, new]))
        left, right = [lib.inspect(item, data) for lib in (a, b)]
        for k in ("signals", "changed", "defined", "used", "path_terms"):
            assert getattr(left, k) == getattr(right, k), (shape, k, stats["total"])
        assert bool(left.topics) == bool(right.topics), (shape, stats["total"])
        if left.topics:
            stats["eligible"] += 1
            for k in ("retained", "added"):
                assert getattr(left.topics, k) == getattr(right.topics, k), (shape, k, stats["total"])
            stats["direct" if right.topics.insertions is not None else "normalized"] += 1
        else:
            stats["rejected"] += 1
        assert a.assign({"d": left}, goals, {}, spec) == b.assign({"d": right}, goals, {}, spec)
        for terms in spec.values():
            assert a.locate(left, terms) == b.locate(right, terms), (shape, stats["total"])
    assert versions == list(map(fingerprint, (reference, candidate)))
    print(stats)
    with out.open("x") as target:
        json.dump(
            dict(versions=versions, summary=stats, inputHash=digest.hexdigest(), mismatches=0),
            target,
            indent=2,
        )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("reference", "candidate", "out"):
        p.add_argument(name, type=Path)
    args = p.parse_args()
    run(args.reference, args.candidate, args.out)
