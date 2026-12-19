"""Supplementary wall-clock test, launching the real CLI from scratch per request."""

import argparse
import gzip
import hashlib
import json
import os
import platform
import random
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from run import frozen_skill, TIMEOUT, canonical, cohort, fingerprint, paired, save, stage, stats


# Untimed extra pass only. Observe real open events from the CLI entry point
# across both processes, without changing stdout or supplying an early answer.
TRACE = """
import json, os, runpy, sys
reads = []
def observe(event,args):
    if event!="open" or not isinstance(args[0],str) or args[2]&os.O_ACCMODE != os.O_RDONLY or args[2]&os.O_DIRECTORY:
        return
    name=os.path.relpath(os.path.realpath(args[0]))
    if name.startswith(("input/","skill/scripts/syntax/")) or (name.startswith((".reader-", "preview-")) and (name.endswith("/manifest.json") or "/blobs/" in name)):
        reads.append(name)
sys.argv=sys.argv[1:]
sys.path.insert(0,os.path.dirname(sys.argv[0]))
sys.addaudithook(observe)
try:
    runpy.run_path(sys.argv[0],run_name="__main__")
finally:
    print("AUDIT="+json.dumps(reads),file=sys.stderr)
"""


def sample(root, name, rep, answer, expected, *, trace=False):
    where = root / "input" / name
    dest = root / f"preview-{rep}-{name}"
    args = [
        sys.executable,
        "-B",
        "-s",
        str(root / "skill/scripts/group.py"),
        str(where / "stage.json"),
        str(dest),
    ]
    env = dict(PATH=os.environ["PATH"], LC_ALL="en_US.UTF-8", PYTHONHASHSEED="0", PYTHONDONTWRITEBYTECODE="1")
    opened = []
    reads_per_process = []
    within_process = 0
    syntax = []
    if trace:
        args[3:3] = ["-c", TRACE]
    elapsed = []
    status = []
    asked = []
    for count in (0, 1):
        start = time.perf_counter()
        try:
            result = subprocess.run(args, capture_output=True, cwd=root, timeout=TIMEOUT, env=env)
        except subprocess.TimeoutExpired:
            return dict(type="timeout", processCodes=status)
        elapsed.append((time.perf_counter() - start) * 1000)
        status.append(result.returncode)
        if trace:
            rows = [line[6:] for line in result.stderr.splitlines() if line.startswith(b"AUDIT=")]
            assert len(rows) == 1, "missing cold audit event"
            called = json.loads(rows[0])
            syntax.extend(n for n in called if n.startswith("skill/scripts/syntax/"))
            called = [n for n in called if not n.startswith("skill/scripts/syntax/")]
            within_process += len(called) - len(set(called))
            reads_per_process.append(len(called))
            opened.extend(called)
        if result.returncode == 0:
            m = json.loads((dest / "manifest.json").read_bytes())
            if expected != {"manifest": m, "asked": asked}:
                return dict(type="output mismatch", processCodes=status)
            return dict(
                type="published",
                **(
                    dict(
                        stageReads=sum(
                            p.startswith("input/") and not p.endswith("/answer.json") for p in opened
                        ),
                        answerReads=sum(
                            p.startswith("input/") and p.endswith("/answer.json") for p in opened
                        ),
                        verificationReads=sum(p.startswith((".reader-", "preview-")) for p in opened),
                        rereads=len(opened) - len(set(opened)),
                        withinProcess=within_process,
                        acrossProcesses=len(opened) - len(set(opened)) - within_process,
                        calls=reads_per_process,
                        syntaxReads=len(syntax),
                        syntaxRereads=len(syntax) - len(set(syntax)),
                        syntaxSources=syntax,
                    )
                    if trace
                    else {}
                ),
                elapsedMs=sum(elapsed),
                processMs=elapsed,
                processCodes=status,
                manifest=hashlib.sha256(canonical(m)).hexdigest(),
            )
        if result.returncode != 2 or count > 0 or answer is None or dest.exists():
            return dict(type="error", processCodes=status)
        asked = json.loads(result.stdout)["questions"]
        if not asked:
            return dict(type="no question", processCodes=status)
        # Exclude the external responder's time. Only add the answer after a real question.
        (where / "answer.json").write_bytes(canonical(answer))
        args.extend(["--answer", "answer.json"])
    return dict(type="incomplete", processCodes=status)


def study(trial, baseline):
    root = trial / "cli"
    root.mkdir(exist_ok=False)
    meta = json.loads((trial / "conditions.json").read_bytes())
    split = meta["split"]
    sources = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    assert meta["hashes"] == {k: fingerprint(p) for k, p in sources.items()}
    records = {k: [] for k in sources}
    cases = cohort(split, "inputs")
    responses = cohort(split, "responses")
    expected = {
        k: json.loads(gzip.decompress((trial / ("outputs-" + k + ".json.gz")).read_bytes())) for k in sources
    }
    with tempfile.TemporaryDirectory(prefix="reader-cli-") as tmp, (root / "runs.jsonl").open("x") as log:
        at = Path(tmp)
        for k, source in sources.items():
            shutil.copytree(source, at / k / "skill")
            stage(cases, at / k / "input")
        for rep in range(4):
            names = sorted(cases)
            random.Random(532 + rep).shuffle(names)
            for name in names:
                for i, k in enumerate(("AB", "BA")[(rep + sorted(cases).index(name)) % 2]):
                    item = sample(at / k, name, rep, responses.get(name), expected[k][name])
                    item.update(case=name, position=i, rep=rep, batch=0, arm=k)
                    records[k].append(item)
                    log.write(canonical(item).decode() + "\n")
                    log.flush()
                    (at / k / "input" / name / "answer.json").unlink(missing_ok=True)
        extra = {}
        for k in sources:
            extra[k] = {}
            for name in sorted(cases):
                item = sample(at / k, name, "trace", responses.get(name), expected[k][name], trace=True)
                assert (
                    item["type"] == "published" and item["stageReads"] > 0 and item["verificationReads"] > 0
                )
                extra[k][name] = {
                    p: item[p]
                    for p in (
                        "calls",
                        "withinProcess",
                        "acrossProcesses",
                        "stageReads",
                        "answerReads",
                        "verificationReads",
                        "rereads",
                        "processCodes",
                        "syntaxReads",
                        "syntaxRereads",
                        "syntaxSources",
                    )
                }
                (at / k / "input" / name / "answer.json").unlink(missing_ok=True)
        save(root / "read-audit.json", extra)
    save(root / "paired.json", paired(records, cases))
    results = {}
    for k, runs in records.items():
        good = [r for r in runs if r["type"] == "published"]
        results[k] = dict(
            readAudit={
                m: sum(r[m] for r in extra[k].values())
                for m in (
                    "stageReads",
                    "answerReads",
                    "verificationReads",
                    "rereads",
                    "syntaxReads",
                    "syntaxRereads",
                )
            },
            overall=stats([r["elapsedMs"] for r in good]),
            first=stats([r["elapsedMs"] for r in good if r["rep"] == 0]),
            oneProcess=stats([r["elapsedMs"] for r in good if len(r["processCodes"]) == 1]),
            twoProcesses=stats([r["elapsedMs"] for r in good if len(r["processCodes"]) == 2]),
            failures=len(runs) - len(good),
            timeouts=sum(r["type"] == "timeout" for r in runs),
        )
        print(k, len(runs), results[k]["overall"], results[k]["failures"])
    save(
        root / "summary.json",
        dict(
            hashes=meta["hashes"],
            split=split,
            python=platform.python_version(),
            strategy="fresh interpreter per attempt; counterbalanced order; four repetitions per input; OS caches retained",
            timing="CLI launch through exit, includes any second CLI process after feedback, excludes user wait, host inference, UI and output comparison",
            validation="Compared every manifest and questions to the corresponding in-process benchmark output",
            results=results,
        ),
    )
    if any(r["failures"] for r in results.values()):
        raise SystemExit(1)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("trial", type=Path)
    cli.add_argument("baseline", type=Path)
    a = cli.parse_args()
    study(a.trial, a.baseline)
