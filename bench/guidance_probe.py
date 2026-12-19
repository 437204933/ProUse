"""Supplemental focus diagnostics and per-process read traces. No changes to scoring."""
import gzip
import json
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from cold import sample
from extension_probe import AUDIT, make_case
from run import cohort, frozen_skill, stage


def inspect(trial, baseline):
    cases = cohort("dev", "inputs")
    replies = cohort("dev", "responses")
    arms = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    report = {}
    for arm, skill in arms.items():
        published = json.loads(gzip.decompress((trial / f"outputs-{arm}.json.gz").read_bytes()))
        with TemporaryDirectory(prefix="prouse-trace-") as folder:
            root = Path(folder)
            shutil.copytree(skill, root / "skill")
            stage(cases, root / "input")
            traces = {}
            for name in cases:
                row = sample(root, name, "trace", replies.get(name), published[name], trace=True)
                assert row["type"] == "published"
                traces[name] = {k: row[k] for k in ("calls", "withinProcess", "acrossProcesses")}
            plain = make_case(4)
            plain["stage"]["files"][0].update(oldPath="notes.txt", newPath="notes.txt")
            stage({"plain": plain}, root / "plain")
            (root / "plain/plain").rename(root / "input/plain")
            lines = subprocess.check_output(
                [sys.executable, "-I", "-B", "-c", AUDIT, "plain"], cwd=root, text=True, timeout=30
            )
            assert list(map(json.loads, lines.splitlines())) == [[], []]
            focus = subprocess.check_output(
                [sys.executable, "-B", "-s", __file__, "worker", str(root)], text=True, timeout=60
            )
            report[arm] = dict(files=json.loads(focus), reads=traces, textOnly=[[], []])
            for name, actual in report[arm]["files"].items():
                m = published[name]["manifest"]
                paths = {f["id"]: f.get("newPath") or f["oldPath"] for f in m["files"]}
                expected = [paths[p["fileId"]] for g in m["plan"]["modules"] for p in g["focus"]]
                assert expected == [item[0] for item in actual]
    with (trial / "focus-probe.json").open("x") as stream:
        json.dump(report, stream, indent=2, ensure_ascii=False)


def worker(root):
    sys.path.insert(0, str(root / "skill/scripts"))
    import group
    original = group.guide
    scores = {}
    replies = cohort("dev", "responses")

    def guide(context, goals, owners, lexicon, docs):
        plan = original(context, goals, owners, lexicon, docs)
        scores[case] = [
            [docs[p["fileId"]].path, group.score(docs[p["fileId"]], lexicon[g["id"]])]
            for g in plan["modules"] for p in g["focus"]
        ]
        return plan

    group.guide = guide
    for case in cohort("dev", "inputs"):
        result = group.run(root / "input" / case / "stage.json", root / case, lambda _: replies[case])
        assert result["published"]
    print(json.dumps(scores))


if __name__ == "__main__":
    if sys.argv[1] == "worker":
        worker(Path(sys.argv[2]))
    else:
        inspect(*map(Path, sys.argv[1:]))
