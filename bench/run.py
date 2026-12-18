"""Paired, counterbalanced evaluation. Worker receives only inputs and any requested decision."""

import argparse
import base64
import gzip
import hashlib
import json
import math
import os
import platform
import random
import selectors
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from score import case_score, summarize

ROOT = Path(__file__).resolve().parents[1]
CORPUS = ROOT / "bench/corpus"
CURRENT = ROOT / "skills/prouse"
REPEATS = 10
BATCHES = 2
TIMEOUT = 30


def frozen_skill(trial):
    """Use the original folder when replaying an immutable pre-ProUse trial."""
    strategy = trial / "strategy"
    current = strategy / CURRENT.name
    for candidate in (current, strategy / "review-reader"):
        if candidate.is_dir():
            return candidate
    raise FileNotFoundError(f"No archived strategy under {strategy}")


def canonical(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def save(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")


def fingerprint(folder):
    files = {}
    for p in sorted(folder.rglob("*")):
        if p.is_symlink():
            raise ValueError("unexpected link in skill")
        if p.is_file():
            if p.suffix == ".pyc" or "__pycache__" in p.parts:
                raise ValueError("strategy must be a clean source directory")
            files[str(p.relative_to(folder))] = hashlib.sha256(p.read_bytes()).hexdigest()
    return hashlib.sha256(canonical(files)).hexdigest()


def cohort(split, label):
    expected = json.loads((CORPUS / "freeze.json").read_bytes())[split][label]
    raw = gzip.decompress((CORPUS / (split + "-" + label + ".json.gz")).read_bytes())
    assert hashlib.sha256(raw).hexdigest() == expected
    values = json.loads(raw)
    if split == "dev" and label == "truth":
        # Before freezing V0, add a separate, auditable annotation for a previously
        # unlabeled unchanged line. No input, membership or holdout edits.
        extra = json.loads((CORPUS / "dev-anchor-addendum.json").read_bytes())
        for row in extra:
            target = values[row["case"]]["choices"][row["option"]][row["intentIndex"]]
            assert row["file"] in target["files"] and row["file"] not in target["locations"]
            target["locations"][row["file"]] = row["anchor"]
    return values


def stats(data):
    if not data:
        return dict(n=0)
    data = sorted(data)
    result = dict(n=len(data), median=statistics.median(data), min=data[0], max=data[-1])
    if len(data) >= 20:
        result["p95"] = data[math.ceil(len(data) * 0.95) - 1]
    return result


def paired(arms, cases):
    """Elapsed-time ratios for the very same case, batch and repetition."""
    result = {}
    for left, right in ("AB", "BA"):
        pairs = {}
        for row in arms[left] + arms[right]:
            if row["type"] == "published":
                pairs.setdefault((row["case"], row["batch"], row["rep"]), {})[row["arm"]] = row["elapsedMs"]
        values = {}
        for (name, _, _), times in pairs.items():
            if len(times) == 2:
                values.setdefault(name, []).append(times[left] / times[right])
        per_case = {k: stats(values[k]) for k in sorted(values)}
        medians = [r["median"] for r in per_case.values()]
        result[left] = dict(
            ratioToOther=stats(medians),
            pairs=sum(len(l) for l in values.values()),
            caseRatios=per_case,
            sizeMedians={
                label: stats(
                    [per_case[k]["median"] for k in per_case if lo <= len(cases[k]["stage"]["files"]) <= hi]
                )
                for label, lo, hi in (
                    ("1-3", 1, 3),
                    ("4-10", 4, 10),
                    ("11-50", 11, 50),
                    ("51+", 51, float("inf")),
                )
            },
        )
    return result


def elapsed(rows, cases):
    ok = [r for r in rows if r["type"] == "published"]

    def report(predicate):
        return stats([r["elapsedMs"] for r in ok if predicate(r)])

    medians = {name: report(lambda r, case=name: r["case"] == case).get("median") for name in cases}
    return dict(
        geoMedianMs=math.exp(sum(math.log(v) for v in medians.values()) / len(cases))
        if all(medians.values())
        else None,
        largeMediansMs={k: v for k, v in medians.items() if len(cases[k]["stage"]["files"]) > 10},
        overall=report(lambda r: True),
        first=report(lambda r: r["rep"] == 0),
        warm=report(lambda r: r["rep"] > 0),
        sizeBins={
            label: report(lambda r, lo=lo, hi=hi: lo <= len(cases[r["case"]]["stage"]["files"]) <= hi)
            for label, lo, hi in (
                ("1-3", 1, 3),
                ("4-10", 4, 10),
                ("11-50", 11, 50),
                ("51+", 51, float("inf")),
            )
        },
        batches=[report(lambda r, i=i: r["batch"] == i) for i in range(BATCHES)],
        phases={
            k: stats([r["phases"][k] for r in ok])
            for k in ("context", "assignment", "guidance", "packageCheck", "total")
        },
        beforePackaging=stats(
            [sum(r["phases"][k] for k in ("context", "assignment", "guidance")) for r in ok]
        ),
        assignmentGuidance=stats([r["phases"]["assignment"] + r["phases"]["guidance"] for r in ok]),
        simulatedWait=stats([r["waitMs"] for r in ok if r["questions"]]),
        failures=len(rows) - len(ok),
        timeouts=sum(r["type"] == "timeout" for r in rows),
        byCase={
            case: report(lambda r, case=case: r["case"] == case) for case in sorted({r["case"] for r in rows})
        },
    )


def stage(cases, at):
    start = time.perf_counter()
    for name, value in cases.items():
        base = at / name
        base.mkdir(parents=True)
        (base / "stage.json").write_bytes(canonical(value["stage"]))
        for path, data in value["content"].items():
            p = base / path
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(base64.b64decode(data))
    return (time.perf_counter() - start) * 1000


class Process:
    def __init__(self, stack, folder, interpreter=sys.executable):
        self.folder = folder
        before = time.perf_counter()
        self.p = stack.enter_context(
            subprocess.Popen(
                [str(interpreter), "-B", "-s", "worker.py"],
                cwd=folder,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                env=dict(
                    PATH=os.environ["PATH"],
                    LC_ALL="en_US.UTF-8",
                    PYTHONHASHSEED="0",
                    PYTHONDONTWRITEBYTECODE="1",
                ),
                text=True,
            )
        )
        stack.callback(self.close)
        self.sel = stack.enter_context(selectors.DefaultSelector())
        self.sel.register(self.p.stdout, selectors.EVENT_READ)
        msg = self.get(TIMEOUT)
        if msg["type"] != "ready":
            raise RuntimeError("strategy failed to start")
        self.startup = (time.perf_counter() - before) * 1000

    def close(self):
        self.p.stdin.close()
        try:
            self.p.wait(4)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait()

    def get(self, timeout):
        if timeout <= 0 or not self.sel.select(timeout):
            self.p.kill()
            raise TimeoutError()
        line = self.p.stdout.readline()
        if not line:
            raise RuntimeError("worker ended during evaluation")
        return json.loads(line)

    def post(self, value):
        self.p.stdin.write(json.dumps(value, ensure_ascii=False) + "\n")
        self.p.stdin.flush()

    def execute(self, name, slot, answers, trace=False):
        start = time.monotonic()
        self.post(dict(case=name, slot=slot, trace=trace))
        try:
            event = self.get(TIMEOUT)
            if event["type"] == "ask":
                self.post(answers.get(name))
                event = self.get(TIMEOUT - (time.monotonic() - start))
            return event
        except TimeoutError:
            return dict(type="timeout", error="time budget exceeded", questions=[])


def pair(out, strategies, split, baseline_python=None):
    # Preserve the venv's executable name. Resolving its symlink escapes the environment.
    baseline = sys.executable
    if baseline_python is not None:
        exe = shutil.which(os.fspath(baseline_python))
        if not exe:
            raise SystemExit("Baseline Python executable not found")
        baseline = os.path.abspath(exe)
    interpreters = {"A": baseline, "B": sys.executable}
    baseline_version = subprocess.check_output(
        [baseline, "-I", "-B", "-c", "import platform; print(platform.python_version())"],
        text=True, timeout=TIMEOUT,
    ).strip()
    ids = {arm: fingerprint(src) for arm, src in strategies.items()}
    out.mkdir(parents=True, exist_ok=False)
    frozen = out / "strategy" / CURRENT.name
    shutil.copytree(strategies["B"], frozen)
    assert fingerprint(frozen) == ids["B"]
    sets = json.loads((CORPUS / "freeze.json").read_text())[split]
    start = time.perf_counter()
    cases = cohort(split, "inputs")
    decisions = cohort(split, "responses")
    meta = dict(
        split=split,
        separateBaselinePython=baseline != sys.executable,
        baselinePythonVersion=baseline_version,
        hashes=ids,
        seeds=sets,
        protocol="v4",
        devAnchorAddendum=hashlib.sha256((CORPUS / "dev-anchor-addendum.json").read_bytes()).hexdigest()
        if split == "dev"
        else None,
        repetitions=REPEATS,
        batches=BATCHES,
        host=platform.platform(),
        python=platform.python_version(),
        agent="Codex",
        model="local lexical and call-evidence classifier",
        inference="fixed full input; no generative inference",
        maxContext="all staged bytes; 32 files per batch",
        processes="single active job, one warm interpreter per arm per batch",
        cache="no result cache; filesystem retained",
        modelCalls=0,
        tokens=0,
        retries=0,
        timeoutSeconds=TIMEOUT,
        inputDecodeMs=(time.perf_counter() - start) * 1000,
        stagingMs=[],
        startupMs=[],
        externalFetchMs=0,
        userWaitMs=0,
        uiMs=0,
        excludes="host interpretation, retrieval, waiting, UI, scoring, review and grading",
        commands=sys.argv[1:],
        harness={
            f.name: hashlib.sha256(f.read_bytes()).hexdigest()
            for f in (ROOT / "bench").glob("*.py")
            if f.name in ("run.py", "worker.py", "score.py", "fixtures.py")
        },
    )
    save(out / "conditions.json", meta)
    observations = {k: [] for k in ids}
    representative = {k: {} for k in ids}
    traces = {k: {} for k in ids}
    inconsistent = []
    with (
        tempfile.TemporaryDirectory(prefix="reader-bench-") as tmp,
        (out / "runs.jsonl").open("x") as journal,
    ):
        root = Path(tmp)
        locations = []
        for arm, src in strategies.items():
            folder = root / arm
            folder.mkdir()
            shutil.copytree(src, folder / "skill")
            shutil.copy2(ROOT / "bench/worker.py", folder / "worker.py")
            meta["stagingMs"].append(stage(cases, folder / "input"))
        for batch in range(BATCHES):
            with ExitStack() as stack:
                active = {
                    arm: Process(stack, root / arm, interpreters[arm])
                    for arm in (["A", "B"] if batch == 0 else ["B", "A"])
                }
                meta["startupMs"].append({k: p.startup for k, p in active.items()})
                for rep in range(REPEATS):
                    order = list(cases)
                    random.Random(141 + rep + batch * REPEATS).shuffle(order)
                    for idx, name in enumerate(order):
                        slot = f"b{batch}-r{rep}-{name}"
                        numeric = sorted(cases).index(name)
                        for pos, arm in enumerate(("AB", "BA")[(numeric + rep + batch) % 2]):
                            worker = active[arm]
                            observed = worker.execute(name, slot, decisions)
                            subset = dict(
                                case=name, batch=batch, rep=rep, order=idx, position=pos, arm=arm, **observed
                            )
                            if observed["type"] == "published":
                                location = root / arm / "preview" / slot
                                manifest = json.loads((location / "manifest.json").read_bytes())
                                subset["hash"] = hashlib.sha256(canonical(manifest)).hexdigest()
                                sample = dict(manifest=manifest, asked=observed["questions"])
                                if name not in representative[arm]:
                                    representative[arm][name] = sample
                                    locations.append(str(location))
                                elif representative[arm][name] != sample:
                                    inconsistent.append([arm, name, batch, rep])
                            observations[arm].append(subset)
                            journal.write(canonical(subset).decode() + "\n")
                            journal.flush()
                            if observed["type"] == "timeout":
                                active[arm] = Process(stack, worker.folder, interpreters[arm])
                if batch == BATCHES - 1:
                    for name in sorted(cases):
                        for arm in ids:
                            res = active[arm].execute(name, "trace-" + name, decisions, True)
                            traces[arm][name] = {
                                k: res.get(k) for k in ("type", "stageReads", "verificationReads", "rereads")
                            }
        check = subprocess.run(
            [ROOT / "target/release/examples/verify_packages", *locations],
            capture_output=True,
            text=True,
            timeout=90,
        )
        meta["rustImport"] = dict(code=check.returncode, status=check.stdout.strip(), checks=len(locations))
        if check.returncode:
            (out / "rust-error.txt").write_text(check.stderr)
        for arm in ids:
            assert fingerprint(root / arm / "skill") == ids[arm]
    # Gold labels are only decoded after both workers exit.
    truth = cohort(split, "truth")
    summary = {}
    for arm, rows in observations.items():
        scores = {}
        records = {}
        for name, case in cases.items():
            sample = representative[arm].get(name)
            if not sample:
                sample = dict(manifest=dict(files=[], snapshotId="", plan=dict(modules=[])), asked=[])
            scores[name], groups = case_score(case, truth[name], sample["manifest"], sample["asked"])
            records[name] = dict(groups=groups, questions=sample["asked"], score=scores[name])
        summary[arm] = dict(
            accuracy=summarize(scores),
            speed=elapsed(rows, cases),
            reads={
                k: sum(v[k] for v in traces[arm].values() if v[k] is not None)
                for k in ("stageReads", "verificationReads", "rereads")
            }
            | {"success": sum(v["type"] == "published" for v in traces[arm].values())},
        )
        save(out / ("cases-" + arm + ".json"), records)
        (out / ("outputs-" + arm + ".json.gz")).write_bytes(
            gzip.compress(canonical(representative[arm]), mtime=0)
        )
        print(
            arm,
            ids[arm][:12],
            len(rows),
            "F1",
            round(summary[arm]["accuracy"]["macro"]["f1"], 4),
            "median",
            round(summary[arm]["speed"]["overall"].get("median", 0), 4),
            "errors",
            summary[arm]["accuracy"]["errors"],
            "failed",
            summary[arm]["speed"]["failures"],
        )
    meta["inconsistent"] = inconsistent
    meta["validation"] = (
        "same manifest every repetition, independent Rust import for each unique representative, untimed read audit"
    )
    save(out / "paired.json", paired(observations, cases))
    save(out / "read-audit.json", traces)
    save(out / "conditions.json", meta)
    save(out / "summary.json", summary)
    assert ids == {arm: fingerprint(src) for arm, src in strategies.items()}
    if (
        inconsistent
        or check.returncode
        or any(s["speed"]["failures"] or s["accuracy"]["errors"] for s in summary.values())
    ):
        raise SystemExit(1)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("output", type=Path)
    cli.add_argument("--baseline", type=Path, default=CURRENT)
    cli.add_argument("--candidate", type=Path, default=CURRENT)
    cli.add_argument("--split", choices=("dev", "holdout"), default="dev")
    cli.add_argument(
        "--baseline-python",
        help="Python with the baseline's own source-matched syntax extension",
    )
    args = cli.parse_args()
    pair(args.output, {"A": args.baseline, "B": args.candidate}, args.split, args.baseline_python)
