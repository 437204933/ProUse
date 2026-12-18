"""Synthetic, paired, unscored probes for document-index membership and implementation hints."""

import base64
from contextlib import ExitStack
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from run import frozen_skill, ROOT, Process, canonical, cohort, fingerprint, stage, stats
from score import expected_files


def scenarios():
    # Each shape has one intended policy. These diagnostics do not change any main corpus labels.
    designs = [
        ("txt", "", "{}", "{}", True),
        ("md", "# Actions\n", "## {}", "## {}", True),
        ("markdown", "", "- \x60{}\x60", "- \x60{}\x60", True),
        ("rst", "", "* {}", "* {}", True),
        ("txt", "", "{}", "{} with context", False),
        ("md", "# Actions\n", "## {}", "### {}", False),
        ("markdown", "", "- \x60{}\x60", "- {}", False),
        ("rst", "", "* {}", "  * {}", False),
    ]
    template = cohort("dev", "inputs")["D01"]["stage"]
    for number, (ext, heading, peer, added, expected) in enumerate(designs):
        for size in (1, 5000):
            key = f"index{number}-{ext}-{size}"
            spec = deepcopy(template)
            first = spec["context"]["goals"][0]
            first.update(
                id="a",
                title="重开",
                terms=["reopen"],
                when="点击重开",
                result="恢复关闭的记录",
                risk="失效记录不得重开",
                rule="先检查记录有效期",
            )
            second = dict(
                first,
                id="b",
                title="重印",
                terms=["reprint"],
                when="点击重印",
                result="重新打印记录",
                risk="错误纸张会裁切正文",
                rule="先校验纸张",
            )
            spec["context"].update(goals=[first, second], claims=[])
            spec["decision"] = {}
            old = (
                heading
                + "".join(peer.format(f"action{i}") + "\n" for i in range(size - 1))
                + peer.format("reopen")
                + "\n"
            )
            new = old + added.format("reprint") + "\n"
            document = "actions." + ext
            spec["files"] = [
                dict(key="left", newPath="alpha.ts", after="left"),
                dict(key="right", newPath="beta.ts", after="right"),
                dict(key="doc", oldPath=document, newPath=document, before="prev", after="now"),
            ]
            data = {"left": "reopen();\n", "right": "reprint();\n", "prev": old, "now": new}
            inputs = dict(
                stage=spec, content={k: base64.b64encode(v.encode()).decode() for k, v in data.items()}
            )
            yield key, inputs, dict(shared=expected, priorRow=old.count("\n"), currentRow=new.count("\n"))


def check(root, expected, targets, goals):
    doc = json.loads((root / "manifest.json").read_bytes())
    ids, blobs = expected
    assert set(ids) == {r["id"] for r in doc["files"]} and len(doc["files"]) == 3
    by_path = {f["newPath"]: f["id"] for f in doc["files"]}
    for r in doc["files"]:
        for k, h in zip(("beforeRef", "afterRef"), ids[r["id"]][1], strict=True):
            assert r[k] == h
            if h is not None:
                assert (root / "blobs" / h).read_bytes() == blobs[h]
    (index,) = [ref for path, ref in by_path.items() if path.startswith("actions.")]
    owners = []
    hints = []
    main = []
    reasons = []
    pending = []
    path = next(k for k, v in by_path.items() if v == index)
    assert len(doc["plan"]["modules"]) == 2
    for block, source, goal in zip(doc["plan"]["modules"], ("alpha.ts", "beta.ts"), goals, strict=True):
        assert block["id"] == goal["id"] and set(block["fileIds"]) - {index} == {by_path[source]}
        head = block["focus"][0]
        pending.append(block.get("pending", False))
        reason = block.get("sharedReasons", {}).get(index, "")
        if targets["shared"]:
            line = targets["priorRow" if block["id"] == "a" else "currentRow"]
            reasons.append(all(s in reason for s in (path, goal["title"], goal["risk"], f"新侧第 {line} 行")))
        else:
            reasons.append(not reason)
        main.append(
            head["fileId"] == by_path[source]
            and all(goal[k] in head["question"] for k in ["when", "result", "rule"])
        )
        if index in block["fileIds"]:
            owners.append(block["id"])
            (q,) = [item for item in block["focus"] if item["fileId"] == index]
            hints.append([q["side"], q["line"]])
    wanted = ["a", "b"] if targets["shared"] else ["b"]
    expected_hints = [["after", targets["currentRow"]]]
    if targets["shared"]:
        expected_hints.insert(0, ["after", targets["priorRow"]])
    return dict(
        owners=owners,
        hints=hints,
        expectedOwners=wanted,
        expectedHints=expected_hints,
        mainQuestions=main,
        validReasons=reasons,
        pending=pending,
        matches=owners == wanted
        and hints == expected_hints
        and all(main)
        and all(reasons)
        and not any(pending),
        digest=hashlib.sha256(canonical(doc)).hexdigest(),
    )


def measure(trial, baseline, generate=scenarios, verify=check, report="index-stress.json"):
    strategies = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    versions = {k: fingerprint(p) for k, p in strategies.items()}
    assert versions == json.loads((trial / "conditions.json").read_bytes())["hashes"]
    cases, expected, targets = {}, {}, {}
    for key, inputs, answer in generate():
        cases[key] = inputs
        expected[key] = expected_files(inputs)
        targets[key] = answer
    names = sorted(cases)
    times = {k: {name: [] for name in names} for k in "AB"}
    checks = {arm: {} for arm in "AB"}
    stages = {k: {name: [] for name in names} for k in "AB"}
    startup = []
    with tempfile.TemporaryDirectory(prefix="reader-index-") as tmp:
        root = Path(tmp)
        for arm, folder in strategies.items():
            shutil.copytree(folder, root / arm / "skill")
            shutil.copy2(ROOT / "bench/worker.py", root / arm / "worker.py")
            stage(cases, root / arm / "input")
        outputs = []
        todo = []
        for batch in range(2):
            with ExitStack() as stack:
                workers = {k: Process(stack, root / k) for k in ("AB", "BA")[batch]}
                startup.append({k: p.startup for k, p in workers.items()})
                for rep in range(10):
                    order = names if (batch + rep) % 2 == 0 else list(reversed(names))
                    for name in order:
                        slot = f"{batch}-{rep}-{name}"
                        for arm in ("AB", "BA")[(names.index(name) + rep + batch) % 2]:
                            row = workers[arm].execute(name, slot, {})
                            assert row["type"] == "published" and not row["questions"]
                            times[arm][name].append(row["elapsedMs"])
                            stages[arm][name].append(row["phases"])
                            todo.append((arm, name, root / arm / "preview" / slot))
        for arm, name, at in todo:
            result = verify(at, expected[name], targets[name], cases[name]["stage"]["context"]["goals"])
            assert checks[arm].setdefault(name, result) == result
            outputs.append(str(at))
        for i in range(0, len(outputs), 48):
            subprocess.run(
                [ROOT / "target/release/examples/verify_packages", *outputs[i : i + 48]],
                timeout=90,
                capture_output=True,
                check=True,
            )
        assert all(fingerprint(root / k / "skill") == versions[k] for k in strategies)
    arms = {}
    for arm, other in ("AB", "BA"):
        results = {}
        for name, rows in times[arm].items():
            assert len(rows) == 20
            ratios = [x / y for x, y in zip(rows, times[other][name], strict=True)]
            results[name] = dict(
                check=checks[arm][name],
                raw=rows,
                ms=stats(rows),
                first=[rows[0], rows[10]],
                next=stats(rows[1:10] + rows[11:]),
                paired=stats(ratios),
                stageSamples=stages[arm][name],
                stagesMs={
                    phase: stats([s[phase] for s in stages[arm][name]]) for phase in stages[arm][name][0]
                },
            )
        arms[arm] = results
        print(arm, "match", sum(r["matches"] for r in checks[arm].values()), "of", len(cases))
    out = dict(
        versions=versions,
        arms=arms,
        inputHash=hashlib.sha256(canonical(cases)).hexdigest(),
        rustChecks=len(outputs),
        startupMs=startup,
    )
    with (trial / report).open("x") as f:
        json.dump(out, f, indent=2)
    print(len(outputs), "imports")


if __name__ == "__main__":
    measure(*map(Path, sys.argv[1:]))
