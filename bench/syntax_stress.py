"""Unscored 12-file paired preview. Same worker and clocks as the main experiment."""

import base64
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from run import frozen_skill, ROOT, Process, canonical, cohort, fingerprint, paired, stage, stats
from score import expected_files


def make_case(all_suffixes=True):
    spec = cohort("dev", "inputs")["D01"]["stage"]
    spec["files"] = []
    assert len(spec["context"]["goals"]) == 1 and not spec.get("decision")
    spec["context"]["goals"][0]["terms"] = ["updatedCall"]
    content = {}
    for i in range(12):
        key = f"c{i}"
        suffixes = ("ts", "mjs", "mts", "js", "cts", "cjs") if all_suffixes else ("ts", "mjs")
        path = f"preview/{i}." + suffixes[i % len(suffixes)]
        item = dict(key=key, oldPath=path, newPath=path)
        lines = []
        for j in range(46):
            tag = f"n{i}_{j}"
            lines.extend(
                [
                    f'const title{tag} = "缩略图 // {tag}";',
                    f"function run{tag}(x) {{return x / 2;}} // falseGoal()",
                    f"if (active) /[/*]/.test(title{tag});",
                    f"const value{tag} = run{tag}({j}) / 2; // falseGoal()",
                    "const view"
                    + tag
                    + " = "
                    + chr(96)
                    + "path $"
                    + "{value"
                    + tag
                    + " / 2} // keep"
                    + chr(96)
                    + ";",
                    f"const sub{tag} = /[//]/; /* wrongCall() */",
                    f"realCall(value{tag});",
                    "if (active) /[//]/.test(input);",
                ]
            )
        text = "\n".join(lines) + "\n"
        updated = text.replace(f"realCall(valuen{i}_45)", f"updatedCall(valuen{i}_45)")
        assert updated.count("updatedCall(") == 1 and "updatedCall(" in updated.splitlines()[366]
        for side, data in [("before", text), ("after", updated)]:
            item[side] = f"{side}/{key}.dat"
            content[item[side]] = base64.b64encode(data.encode()).decode()
        spec["files"].append(item)
    return dict(stage=spec, content=content)


def check(root, expect, blobs):
    doc = json.loads((root / "manifest.json").read_bytes())
    assert len(doc["files"]) == 12 and {f["id"] for f in doc["files"]} == set(expect)
    (module,) = doc["plan"]["modules"]
    assert len(module["fileIds"]) == 12 and set(module["fileIds"]) == set(expect)
    assert len(module["focus"]) == 3
    assert len({q["fileId"] for q in module["focus"]}) == 3
    for q in module["focus"]:
        assert q["fileId"] in expect and (q["side"], q["line"]) == ("after", 367)
    for f in doc["files"]:
        for kind, ref in zip(("beforeRef", "afterRef"), expect[f["id"]][1], strict=True):
            assert f[kind] == ref and (root / "blobs" / ref).read_bytes() == blobs[ref]
    return hashlib.sha256(canonical(doc)).hexdigest()


def run(trial, baseline):
    paths = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    versions = {arm: fingerprint(folder) for arm, folder in paths.items()}
    assert versions == json.loads((trial / "conditions.json").read_bytes())["hashes"]
    cases = {"mixed": make_case()}
    expect, blobs = expected_files(cases["mixed"])
    observations = {k: [] for k in paths}
    documents = set()
    startup = []
    with tempfile.TemporaryDirectory(prefix="preview-js-") as tmp:
        root = Path(tmp)
        for arm, folder in paths.items():
            shutil.copytree(folder, root / arm / "skill")
            shutil.copy2(ROOT / "bench/worker.py", root / arm / "worker.py")
            stage(cases, root / arm / "input")
        outputs = []
        for batch in range(2):
            with ExitStack() as stack:
                workers = {k: Process(stack, root / k) for k in ("AB", "BA")[batch]}
                startup.append({k: p.startup for k, p in workers.items()})
                for rep in range(10):
                    slot = f"{batch}-{rep}"
                    for pos, arm in enumerate(("AB", "BA")[(batch + rep) % 2]):
                        row = workers[arm].execute("mixed", slot, {})
                        assert row["type"] == "published" and not row["questions"], row
                        at = root / arm / "preview" / slot
                        documents.add(check(at, expect, blobs))
                        outputs.append(str(at))
                        observations[arm].append(
                            dict(case="mixed", batch=batch, rep=rep, arm=arm, position=pos, **row)
                        )
        assert len(documents) == 1 and len(outputs) == 40
        subprocess.run(
            [ROOT / "target/release/examples/verify_packages", *outputs],
            capture_output=True,
            timeout=90,
            check=True,
        )
        assert all(fingerprint(root / k / "skill") == versions[k] for k in paths)
    sides = {
        k: dict(
            startupMs=[m[k] for m in startup],
            ms=stats([x["elapsedMs"] for x in rows]),
            byBatch=[stats([x["elapsedMs"] for x in rows if x["batch"] == b]) for b in range(2)],
            timingsMs=[r["elapsedMs"] for r in rows],
            paired=stats(
                [
                    r["elapsedMs"] / s["elapsedMs"]
                    for r, s in zip(rows, observations["B" if k == "A" else "A"], strict=True)
                ]
            ),
        )
        for k, rows in observations.items()
    }
    out = dict(
        versions=versions,
        files=12,
        suffixes=sorted({item["newPath"].rsplit(".", 1)[1] for item in cases["mixed"]["stage"]["files"]}),
        linesPerSidePerFile=368,
        anchor=367,
        inputsBytes=sum(map(len, blobs.values())),
        rustChecks=len(outputs),
        packageHash=documents.pop(),
        inputHash=hashlib.sha256(canonical(cases)).hexdigest(),
        arms=sides,
        observations=observations,
        pairs=paired(observations, cases),
    )
    with (trial / "syntax-stress.json").open("x") as f:
        json.dump(out, f, indent=2)
    print({k: (s["ms"], s["paired"]["median"]) for k, s in sides.items()})


if __name__ == "__main__":
    run(*map(Path, sys.argv[1:]))
