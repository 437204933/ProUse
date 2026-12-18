"""Additional unscored dev-only measurement of reloading a large input after clarification."""

import argparse
import gzip
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from cold import sample
from run import frozen_skill, cohort, fingerprint, save, stage, stats
from score import directed_question


def main(trial, baseline, name="D09"):
    meta = json.loads((trial / "conditions.json").read_bytes())
    assert meta["split"] == "dev"
    folders = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    assert meta["hashes"] == {k: fingerprint(p) for k, p in folders.items()}
    case = cohort("dev", "inputs")[name]
    spec = case["stage"]
    assert (name != "D09" or len(spec["files"]) == 102) and not spec.get("decision")
    spec["context"]["claims"] = [
        dict(sourceId="memo", relation="separate"),
        dict(sourceId="code", relation="combine"),
    ]
    answer = dict(mode="separate")
    report = dict(
        conditions=name
        + " + two opposing claims; one separate reply. Four pairs, then audit. Excluded from scores and main timing.",
        results={},
    )
    expected = {}
    runs = {k: [] for k in folders}
    with tempfile.TemporaryDirectory(prefix="reader-pressure-") as temp:
        for k, folder in folders.items():
            root = Path(temp) / k
            shutil.copytree(folder, root / "skill")
            stage({name: case}, root / "input")
            probe = root / "must-not-exist"
            cmd = [
                sys.executable,
                "-B",
                "-s",
                str(root / "skill/scripts/group.py"),
                str(root / "input" / name / "stage.json"),
                str(probe),
            ]
            p = subprocess.run(cmd, cwd=root, capture_output=True, timeout=30)
            assert p.returncode == 2 and not probe.exists()
            questions = json.loads(p.stdout)["questions"]
            assert len(questions) == 1 and directed_question(spec, {"manual": {}}, questions[0])
            original = json.loads(gzip.decompress((trial / ("outputs-" + k + ".json.gz")).read_bytes()))[name]
            expected[k] = {"manifest": original["manifest"], "asked": questions}
        for index, rep in enumerate([0, 1, 2, 3, "audit"]):
            for k in ("AB", "BA")[index % 2]:
                root = Path(temp) / k
                row = sample(root, name, rep, answer, expected[k], trace=rep == "audit")
                assert row["type"] == "published" and row["processCodes"] == [2, 0], row
                (root / "input" / name / "answer.json").unlink()
                if rep == "audit":
                    report["results"][k] = dict(
                        elapsedMs=stats([r["elapsedMs"] for r in runs[k]]),
                        times=[r["processMs"] for r in runs[k]],
                        audit={
                            x: row[x]
                            for x in (
                                "stageReads",
                                "answerReads",
                                "verificationReads",
                                "rereads",
                                "calls",
                                "syntaxReads",
                                "syntaxRereads",
                                "syntaxSources",
                            )
                        },
                    )
                else:
                    runs[k].append(row)
    out = trial / ("cli/stress.json" if name == "D09" else "cli/stress-comments.json")
    assert not out.exists()
    save(out, report)
    print(
        "Large clarification verified",
        [(k, round(v["elapsedMs"]["median"], 2), v["audit"]) for k, v in report["results"].items()],
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("trial", type=Path)
    p.add_argument("baseline", type=Path)
    p.add_argument("--with-comments", action="store_true")
    args = p.parse_args()
    main(args.trial.resolve(), args.baseline.resolve(), "D10" if args.with_comments else "D09")
