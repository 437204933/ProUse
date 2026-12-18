"""Cold CLI cost for a supplied 300-file plan. No change to the scored corpus."""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
import time

from run import frozen_skill, ROOT, canonical, fingerprint, stats

sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "tools"))
from samples import sample
from verify_handoff import verify


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def prepare(root):
    spec, raw = sample("large")
    by_digest = {}
    for number, row in enumerate(spec["files"]):
        for side in ("before", "after"):
            value = raw[row["key"], side]
            relative = f"group {number // 10:02}/{number:03}/{side}"
            source = root / relative
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_bytes(value)
            row[side] = relative
            by_digest[digest(value)] = value
    stage = root / "stage.json"
    stage.write_bytes(canonical(spec))
    return (
        stage,
        by_digest,
        {
            "files": len(spec["files"]),
            "modules": len(spec["plan"]["modules"]),
            "sides": len(raw),
            "sideBytes": sum(map(len, raw.values())),
            "distinct": len(by_digest),
            "stageHash": digest(stage.read_bytes()),
            "orderedSideDigest": digest(canonical([digest(v) for v in raw.values()])),
        },
    )


def cli(script, *args):
    command = [sys.executable, "-I", "-B", str(script), *args]
    begin = time.perf_counter_ns()
    completed = subprocess.run(command, capture_output=True, timeout=30, check=True)
    elapsed = (time.perf_counter_ns() - begin) / 1e6
    assert not completed.stderr
    return json.loads(completed.stdout), elapsed


def execute(baseline, trial, report):
    assert not report.exists()
    folders = {k: frozen_skill(d) for k, d in zip("AB", (baseline, trial))}
    versions = {k: fingerprint(v) for k, v in folders.items()}
    assert versions == json.loads((trial / "conditions.json").read_bytes())["hashes"]
    verifier = ROOT / "target/release/examples/verify_packages"
    rows = []
    canonical_manifest = None
    with tempfile.TemporaryDirectory(prefix="reader-explicit-") as tmp:
        root = Path(tmp)
        stage, originals, meta = prepare(root / "stage")
        assert meta["files"] == 300 and meta["modules"] == 30 and meta["sides"] == 600
        for batch in range(2):
            for rep in range(10):
                for arm in "AB" if (batch + rep) % 2 == 0 else "BA":
                    folder = root / f"{batch}-{rep}-{arm}"
                    script = folders[arm] / "scripts/pack.py"
                    created, build = cli(script, "build", stage, folder)
                    reread, check = cli(script, "check", folder)
                    assert created == reread and created["files"] == 300 and created["groups"] == 30
                    inspected = verify(stage, folder)
                    assert inspected["exactPlan"] and inspected["shared"] == 29
                    actual = (folder / "manifest.json").read_bytes()
                    if canonical_manifest is None:
                        canonical_manifest = actual
                    assert actual == canonical_manifest
                    assert {f.name for f in (folder / "blobs").iterdir()} == set(originals)
                    assert all((folder / "blobs" / ref).read_bytes() == buf for ref, buf in originals.items())
                    subprocess.run([verifier, folder], capture_output=True, check=True, timeout=30)
                    rows.append(
                        dict(arm=arm, batch=batch, rep=rep, build=build, check=check, total=build + check)
                    )
    assert versions == {k: fingerprint(v) for k, v in folders.items()}
    summary = {}
    for arm in "AB":
        group = [x for x in rows if x["arm"] == arm]
        assert len(group) == 20
        summary[arm] = {label: stats([x[label] for x in group]) for label in ("build", "check", "total")}
        summary[arm]["batchTotals"] = [
            stats([x["total"] for x in group if x["batch"] == batch]) for batch in range(2)
        ]
    obj = dict(
        versions=versions,
        python=platform.python_version(),
        machine=platform.machine(),
        unit="ms",
        boundary="cold process per build and per check, excluding stage creation and additional independent checks",
        timeoutSeconds=30,
        fixture=meta,
        manifestDigest=digest(canonical_manifest),
        checks=inspected,
        rustImports=len(rows),
        summary=summary,
        observations=rows,
    )
    with report.open("x") as out:
        json.dump(obj, out, indent=2)
        out.write("\n")
    print(meta["distinct"], "blobs", len(rows), "Rust imports")
    for arm, values in summary.items():
        print(
            arm,
            "build, check, total, p95, batches",
            *[
                round(x, 3)
                for x in [
                    *(values[k]["median"] for k in ("build", "check", "total")),
                    values["total"]["p95"],
                    *(b["median"] for b in values["batchTotals"]),
                ]
            ],
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ["baseline", "trial", "report"]:
        parser.add_argument(option, type=Path)
    execute(**vars(parser.parse_args()))
