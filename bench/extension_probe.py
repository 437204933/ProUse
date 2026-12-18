"""Measure a first and second publication in the same interpreter, plus real independent CLIs."""

import base64
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from cold import sample
from run import frozen_skill, ROOT, Process, canonical, cohort, fingerprint, stage, stats
from score import expected_files

# Separate audit jobs, never added to the elapsed-time observations.
AUDIT = """
import sys, os, json
sys.path.insert(0,"skill/scripts")
import group
reads=[]
def observe(event, args):
    if event!="open" or not isinstance(args[0],str) or args[2]&os.O_ACCMODE != os.O_RDONLY or args[2]&os.O_DIRECTORY:
        return
    name=os.path.relpath(os.path.realpath(args[0]))
    if name.startswith("skill/scripts/syntax/"):
        reads.append(name)
sys.addaudithook(observe)
from pathlib import Path
for n in range(2):
    reads.clear()
    report=group.run(Path("input")/sys.argv[1]/"stage.json",Path("preview")/("trace"+str(n)))
    assert report["published"]
    print(json.dumps(reads))
"""
SOURCES = sorted("skill/scripts/syntax/" + f for f in ("Cargo.toml", "Cargo.lock", "build.rs", "src/lib.rs"))


def make_case(lines):
    spec = cohort("dev", "inputs")["D01"]["stage"]
    spec["context"]["goals"][0]["terms"] = ["updatedCall"]
    spec["files"] = [
        dict(key="probe", oldPath="probe.ts", newPath="probe.ts", before="old.ts", after="new.ts")
    ]
    rows = ["import { photo } from './photo';", "export const flag = /[/*]/;"]
    for i in range(lines - 3):
        rows.append(
            "const t"
            + str(i)
            + " = "
            + chr(96)
            + "name $"
            + "{photo("
            + str(i)
            + ") / 2}"
            + chr(96)
            + "; // falseGoal()"
        )
    rows.append("realCall(); /* note */ // falseGoal()")
    original = "\n".join(rows) + "\n"
    versions = [original, original.replace("realCall();", "updatedCall();")]
    return dict(
        stage=spec,
        content={
            path: base64.b64encode(s.encode()).decode()
            for path, s in zip(("old.ts", "new.ts"), versions, strict=True)
        },
    )


def verify(location, case, line):
    files, blobs = expected_files(case)
    doc = json.loads((location / "manifest.json").read_bytes())
    (row,) = doc["files"]
    (fid,) = files
    assert row["id"] == fid
    for kind, ref in zip(("beforeRef", "afterRef"), files[fid][1], strict=True):
        assert row[kind] == ref and (location / "blobs" / ref).read_bytes() == blobs[ref]
    (q,) = doc["plan"]["modules"][0]["focus"]
    assert (q["fileId"], q["line"], q["side"]) == (fid, line, "after")
    return doc


def study(folders, name, size):
    case = make_case(size)
    data = {k: dict(startup=[], first=[], second=[], cli=[]) for k in folders}
    expected = None
    with tempfile.TemporaryDirectory(prefix="load-parser-") as tmp:
        root = Path(tmp)
        for arm, folder in folders.items():
            at = root / arm
            shutil.copytree(folder, at / "skill")
            shutil.copy2(ROOT / "bench/worker.py", at / "worker.py")
            stage({name: case}, at / "input")
        for rep in range(10):
            for arm in ("AB", "BA")[rep % 2]:
                at = root / arm
                with ExitStack() as stack:
                    worker = Process(stack, at)
                    data[arm]["startup"].append(worker.startup)
                    for key in ("first", "second"):
                        slot = f"{rep}-{key}"
                        msg = worker.execute(name, slot, {})
                        assert msg["type"] == "published" and not msg["questions"], msg
                        data[arm][key].append(msg["elapsedMs"])
                        doc = verify(at / "preview" / slot, case, size)
                        if expected is None:
                            expected = dict(manifest=doc, asked=[])
                        assert doc == expected["manifest"]
                cli = sample(at, name, rep, None, expected)
                assert cli["type"] == "published" and cli["processCodes"] == [0]
                data[arm]["cli"].append(cli["elapsedMs"])
        for arm, folder in folders.items():
            at = root / arm
            trace = subprocess.run(
                [sys.executable, "-I", "-B", "-c", AUDIT, name],
                cwd=at,
                capture_output=True,
                text=True,
                check=True,
                timeout=30,
            )
            first, second = map(json.loads, trace.stdout.splitlines())
            cli = sample(at, name, "audit", None, expected, trace=True)
            assert cli["type"] == "published" and cli["stageReads"] == 3 and cli["verificationReads"] == 3
            required = SOURCES if (folder / "scripts/syntax").is_dir() else []
            assert sorted(first) == sorted(cli["syntaxSources"]) == required and not second
            for moment in ("first", "second", "startup", "cli"):
                values = data[arm][moment]
                data[arm][moment] = dict(ms=stats(values), raw=values)
            data[arm]["opens"] = dict(first=first, second=second, cli=cli["syntaxSources"])
            assert fingerprint(at / "skill") == fingerprint(folder)
    print(
        name,
        {
            k: [round(d[x]["ms"]["median"], 3) for x in ("startup", "first", "second", "cli")]
            for k, d in data.items()
        },
    )
    return dict(
        arms=data,
        linesPerSide=size,
        manifestHash=hashlib.sha256(canonical(expected["manifest"])).hexdigest(),
        inputHash=hashlib.sha256(canonical(case)).hexdigest(),
    )


def run(trial, baseline):
    folders = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    versions = {k: fingerprint(p) for k, p in folders.items()}
    assert versions == json.loads((trial / "conditions.json").read_bytes())["hashes"]
    results = {label: study(folders, label, n) for label, n in [("short", 10), ("long", 4000)]}
    with (trial / "syntax-load.json").open("x") as out:
        json.dump(dict(versions=versions, results=results), out, indent=2)


if __name__ == "__main__":
    run(*map(Path, sys.argv[1:]))
