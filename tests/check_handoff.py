import json, tempfile, subprocess, sys
from pathlib import Path
from copy import deepcopy

demo = Path("examples/packages/demo")
with tempfile.TemporaryDirectory() as temp:
    base = Path(temp)
    doc = json.loads((demo / "manifest.json").read_bytes())
    stage = {k: doc[k] for k in ("title", "sourceLabel", "beforeLabel", "afterLabel", "plan")}
    stage["files"] = []
    filenames = []
    for n, row in enumerate(doc["files"]):
        entry = {"oldPath": row["oldPath"], "newPath": row["newPath"], "key": row["id"]}
        for side in ("before", "after"):
            if ref := row[side + "Ref"]:
                entry[side] = str(n) + side
                (base / entry[side]).write_bytes((demo / "blobs" / ref).read_bytes())
                filenames.append(base / entry[side])
        stage["files"].append(entry)

    def run(kind, expected):
        (base / "stage.json").write_text(json.dumps(stage))
        cp = subprocess.run(
            [sys.executable, "-I", "-B", "tools/verify_handoff.py", str(base / "stage.json"), str(demo)],
            capture_output=True,
        )
        assert cp.returncode == expected, (kind, cp.stderr[:150])
        if expected == 0:
            print(kind, cp.stdout.decode().strip())
        else:
            assert not cp.stdout and b"private-canary" not in cp.stderr
            print(kind, "rejected without revealing source data")

    run("unchanged", 0)
    initial = deepcopy(stage)
    stage["plan"]["modules"][0]["title"] = "private-canary"
    run("plan", 1)
    stage = deepcopy(initial)
    stage["files"].pop()
    run("missing", 1)
    stage = deepcopy(initial)
    stage["files"][0]["oldPath"] = "private-canary"
    run("path", 1)
    stage = deepcopy(initial)
    for n, p in enumerate(filenames):
        original = p.read_bytes()
        p.write_bytes(b"private-canary")
        run("side-" + str(n), 1)
        p.write_bytes(original)
    run("restored", 0)

    # Published file IDs differ from the stage's keys, including secondary
    # references. A missing secondary or a changed feature must fail comparison.
    sys.path.insert(0, str(Path("tools").resolve()))
    from samples import create_workspace, sample

    project = base / "market"
    create_workspace(project)
    demo = project / ".prouse/search"
    stage, data = sample("workspace")
    for item in stage["files"]:
        for side in ("before", "after"):
            item[side] = f"{item['key']}-{side}"
            (base / item[side]).write_bytes(data[item["key"], side])
    run("workspace", 0)
    original = deepcopy(stage)
    stage["plan"]["modules"][0]["focus"][0].pop("relatedFileIds")
    run("missing-related", 1)
    stage = deepcopy(original)
    stage["plan"]["modules"][0]["feature"]["summary"] = "private-canary"
    run("changed-outcome", 1)
