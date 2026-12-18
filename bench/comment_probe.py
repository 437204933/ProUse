"""Unscored extraction and validated preview costs for synthetic TypeScript inputs."""

import argparse
import hashlib
from importlib import import_module
import json
from pathlib import Path
from statistics import median
import sys
import tempfile
from time import perf_counter
from unittest.mock import patch

from run import cohort, fingerprint


def load(source):
    # Each module retains its own reference to the corresponding pack module.
    sys.path.insert(0, str((source / "scripts").resolve()))
    try:
        return import_module("group")
    finally:
        del sys.path[0]
        for name in ("pack", "group"):
            del sys.modules[name]


def preview_cost(strategy, item, original, expected):
    stage = cohort("dev", "inputs")["D01"]["stage"]
    stage["files"] = [dict(item, before="before.ts", after="after.ts")]
    stage["context"]["goals"][0]["terms"] = ["updatedCall"]
    results = {}
    clean = {
        k: v.replace(b" // falseGoal()", b"").replace(b" /* wrongCall() */", b"") for k, v in original.items()
    }
    plain = {
        k: v.replace(b"//assets/view", b"assets/view").replace(b"/[/*]/", b"/[abc]/")
        for k, v in clean.items()
    }
    assert all(b"/*" not in v and b"//" not in v for v in plain.values())
    early = {
        k: v.replace(b'const url0 = "//assets/view";', b"const url0 = view() / 2;", 1)
        for k, v in original.items()
    }
    late = {
        k: v.replace(b"const node499 = core499(1);", b"const node499 = core499(1) / 2;")
        for k, v in original.items()
    }
    early_regex = {
        k: v.replace(b'const url0 = "//assets/view";', b'if (ok) /[//]/.test("0");', 1)
        for k, v in original.items()
    }
    late_regex = {
        k: v.replace(b"const node499 = core499(1);", b'if (ok) /[/*]/.test("499");')
        for k, v in original.items()
    }
    mixed = {
        k: v.replace(b'"sample"', b"`preview ${value / 2}`").replace(b"return x + ", b"return x / ")
        for k, v in original.items()
    }
    divide_comment = {
        k: v.replace(b"return x + ", b"return x / ").replace(b"; } // falseGoal()", b" / 2; } // falseGoal()")
        for k, v in original.items()
    }
    assert all(v.count(b"/ 2; } // falseGoal()") == 500 for v in divide_comment.values())

    def module(files):
        return {
            k: v.replace(b"const url0 =", b"import { photo } from './photo'; export const url0 =", 1).replace(
                b"const title", b"export const title"
            )
            for k, v in files.items()
        }

    exports = {k: v.replace(b"const url", b"export const url") for k, v in clean.items()}
    for label, blobs in [
        ("dense", original),
        ("literalsOnly", clean),
        ("noMarkers", plain),
        ("earlyDivision", early),
        ("lateDivision", late),
        ("mixedTemplates", mixed),
        ("earlyRegex", early_regex),
        ("lateRegex", late_regex),
        ("inlineDivision", divide_comment),
        ("esmTS", module(mixed)),
        ("esmCTS", module(mixed)),
        ("exportLiterals", exports),
    ]:
        filename = "mod.cts" if label == "esmCTS" else "mod.ts"
        item = dict(item, oldPath=filename, newPath=filename)
        stage["files"][0].update(oldPath=filename, newPath=filename)
        durations = {k: [] for k in "AB"}
        snapshots = set()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            input_file = root / "stage.json"
            input_file.write_text(json.dumps(stage))
            for (_, side), data in blobs.items():
                (root / (side + ".ts")).write_bytes(data)
            for i in range(10):
                for k in "AB" if i % 2 == 0 else "BA":
                    output = root / (k + str(i))
                    start = perf_counter()
                    answer = strategy[k].run(input_file, output)
                    durations[k].append((perf_counter() - start) * 1000)
                    assert answer["published"] and not answer["questions"]
                    # The timed run includes validation before publication.
                    # Independently reopen every package after stopping the timer.
                    doc = strategy[k].pack.check(output)
                    assert doc == answer["manifest"]
                    snapshots.add(doc["snapshotId"])
                    check = doc["plan"]["modules"][0]["focus"][0]
                    assert (check["fileId"], check["side"], check["line"]) == (
                        doc["files"][0]["id"],
                        "after",
                        expected,
                    )
                    for (_, side), data in blobs.items():
                        ref = doc["files"][0][side + "Ref"]
                        assert (output / "blobs" / ref).read_bytes() == data
                    assert b"updatedCall(" in blobs[("k", "after")].splitlines()[expected - 1]
        assert len(snapshots) == 1
        # A separate untimed trace verifies which path the candidate actually used.
        native = strategy["B"].syntax()
        observed = []
        original_analyze = native.analyze

        def analyze(text, lang):
            view = original_analyze(text, lang)
            assert view is not None
            observed.append((len(text), lang))
            return view

        with patch.object(native, "analyze", side_effect=analyze) as native_calls:
            doc = strategy["B"].inspect(item, blobs)
            assert native_calls.call_count == len(observed) == (0 if label == "noMarkers" else 2)
            assert all(suffix == filename.split(".")[1] for _, suffix in observed)
            assert not hasattr(native, "ascii_words")
            assert not doc.used & {"falseGoal", "wrongCall"}
            assert "updatedCall" in doc.used and strategy["B"].locate(doc, {"updatedcall"}) == {
                "line": expected,
                "side": "after",
            }
        marker_time = []
        if label == "noMarkers":
            originals = [v.decode() for v in blobs.values()]
            for _ in range(30):
                start = perf_counter()
                present = any(strategy["B"].marked(src, filename) for src in originals)
                marker_time.append((perf_counter() - start) * 1000)
                assert not present
        results[label] = dict(
            markerDetectionMs=marker_time,
            statefulSides=0,
            parserSides=native_calls.call_count,
            tokenSides=len(observed),
            asciiWordCalls=0,
            extension=filename.split(".")[1],
            inputsBytes=sum(map(len, blobs.values())),
            hashes={side: hashlib.sha256(v).hexdigest() for (_, side), v in blobs.items()},
            snapshot=snapshots.pop(),
            line=expected,
            pairs=10,
            timingsMs=durations,
            medianMs={k: median(v) for k, v in durations.items()},
        )
    return results


def main(source, comparison, output):
    strategy = {key: load(folder) for key, folder in zip("AB", (source, comparison))}
    # Changes one line, mixes 1000 real comments, quoted delimiters and 500 regexps.
    lines = []
    for i in range(500):
        lines.extend(
            [
                f'const url{i} = "//assets/view";',
                f"const re{i} = s => /[/*]/.test(s);",
                f"function swap{i}() {{ realCall({i}); }} // falseGoal()",
                f"const shared{i} = 4; /* wrongCall() */",
                f"const logic{i} = swap{i}();",
                f"function core{i}(x) {{ return x + {i}; }}",
                f'const title{i} = "sample";',
                f"const node{i} = core{i}(1);",
            ]
        )
    buf = ("\n".join(lines) + "\n").encode()
    data = {("k", "before"): buf, ("k", "after"): buf.replace(b"realCall(499)", b"updatedCall(499)")}
    item = dict(key="k", oldPath="mod.ts", newPath="mod.ts")
    expected = 8 * 499 + 3
    times = {k: [] for k in "AB"}
    checks = {}
    for i in range(10):
        for k in "AB" if i % 2 == 0 else "BA":
            start = perf_counter()
            probe = strategy[k].inspect(item, data)
            times[k].append((perf_counter() - start) * 1000)
            trace = dict(
                location=strategy[k].locate(probe, {"updatedcall"}),
                spuriousCalls=sorted(probe.used & {"falseGoal", "wrongCall"}),
                hasUpdatedCall="updatedCall" in probe.used,
            )
            assert checks.setdefault(k, trace) == trace
            assert trace["hasUpdatedCall"] and trace["location"] == {"side": "after", "line": expected}
    assert not checks["B"]["spuriousCalls"]
    record = dict(
        versions={"A": fingerprint(source), "B": fingerprint(comparison)},
        synthetic="4000 lines per side, 1000 comments, 500 quoted paths and 500 regexps per side. One changed line.",
        boundary="inspect only, one process alternating order. No disk, user waits, IPC or network. Unscored.",
        inputsBytes=sum(map(len, data.values())),
        previewBoundary="group.run including validation and publication. Preparation and post-check excluded. Single warm process after inspect, 10 alternating pairs per input. See separate instrumented fresh launches.",
        preview=preview_cost(strategy, item, data, expected),
        result=checks,
        timingsMs=times,
        medianMs={k: median(v) for k, v in times.items()},
    )
    with output.open("x") as f:
        json.dump(record, f, indent=2)
    print(record["medianMs"], checks)
    for label, summary in record["preview"].items():
        print(label, summary["medianMs"], summary["statefulSides"], summary["parserSides"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "comparison", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(args.source, args.comparison, args.output)
