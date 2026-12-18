"""Unscored, synthetic probes from the first accepted parser review."""

import json
from pathlib import Path
from time import perf_counter
import sys
from run import stats, fingerprint


def evaluate(source, dest):
    sha = fingerprint(source)
    sys.path.insert(0, str(source / "scripts"))
    import group

    stable = [f"fun{i}();" for i in range(6000)]
    repeat = ["hit();"] * 100
    l = stable + repeat + ["pivot();", "hit();"]
    r = stable + ["pivot();"] + repeat

    def false_rows(ops):
        return sum(l[a:b].count("hit();") + r[c:d].count("hit();") for a, b, c, d in ops)

    def inspect(a, b):
        return group.inspect(
            dict(key="x", oldPath="f.ts", newPath="f.ts"),
            {("x", "before"): a.encode(), ("x", "after"): b.encode()},
        )

    direct = list(group.edit_ranges(l, r, True))
    oracle = list(group.repeated_changes(l, r, set(l).intersection(r)))
    active = inspect("\n".join(l), "\n".join(r))
    count = lambda doc: sum("hit" in terms for _, _, terms in doc.changed)
    outside = inspect(
        "oldStart();\n" + "\n".join(l) + "\noldEnd();", "newStart();\n" + "\n".join(r) + "\nnewEnd();"
    )
    result = dict(
        version=sha,
        large=dict(
            raw=direct,
            product=len(set(l) & set(r)) * len(r),
            directHits=false_rows(direct),
            shortestHits=false_rows(oracle),
            untrimmedHits=count(outside),
            withCommonPrefix=count(active),
        ),
    )
    gap = {}
    for n in (0, 1, 7, 8, 9, 15):
        top = ("obj.return @ (value);\n" * n) + "function test(){return @ (y);}\n"
        a = top.replace("@", "")
        b = top.replace("@", "/* x\u2028y */")
        example = inspect(a, b)
        gap[n + 1] = sorted({line for _, line, _ in example.changed})
    result["mixedGaps"] = gap
    if hasattr(group, "code_evidence"):
        result["nonNullRendering"] = group.code_evidence("const ok=a!/*note*/== b;", "f.ts")
    times = {}
    for n in (0, 1, 8, 9):
        text = "obj.return /* x\u2028y */ (v);\n" * n + "call(); // note\n" * (4000 - n)
        raw = []
        for _ in range(10):
            start = perf_counter()
            status = group.syntax().analyze(text, "ts")
            raw.append((perf_counter() - start) * 1000)
            assert status is not None
        times[n] = dict(raw=raw, summary=stats(raw))
    result["parse4000"] = times
    assert sha == fingerprint(source)
    with dest.open("x") as f:
        json.dump(result, f, indent=2)
    print(result["large"], gap[9], result["nonNullRendering"])
    print({k: round(t["summary"]["median"], 4) for k, t in times.items()})


if __name__ == "__main__":
    evaluate(*map(Path, sys.argv[1:]))
