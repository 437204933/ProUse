"""Additional whole-preview checks for long irregular or ambiguous lists. Synthetic data only."""

import base64
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import sys

from index_stress import measure, scenarios
from run import canonical


def variants():
    for key, seed, truth in scenarios():
        if not truth["shared"] or not key.endswith("-5000"):
            continue
        _, suffix, _ = key.split("-")
        path = "actions." + suffix
        old = base64.b64decode(seed["content"]["prev"]).decode().splitlines()
        start = len(old) - 5000
        middle = start + 2500
        near = len(old) - 8
        example = old[middle]
        added = old[-1].replace("reopen", "reprint")
        tests = {
            "middle-invalid": (
                old[:middle] + [example.replace("action2500", "bad with context")] + old[middle:],
                ["reopen", "bad"],
                middle + 1,
            ),
            "middle-blank": (old[:middle] + [""] + old[middle:], ["reopen"], None),
            "middle-spaces": (
                old[:middle] + [example + " "] + old[middle + 1 :],
                ["reopen", "action2500"],
                middle + 1,
            ),
            "late-duplicate": (old[:near] + [example] + old[near:], ["reopen", "action2500"], near + 1),
        }
        if suffix == "txt":
            tests.update(
                {
                    "mixed-in-body": (
                        old[:near] + ["bad with context"] + old[near:],
                        ["reopen", "bad"],
                        near + 1,
                    ),
                    "late-case": (
                        old[:near] + [example.upper()] + old[near:],
                        ["reopen", "action2500"],
                        near + 1,
                    ),
                    "mixed-then-add": (old + [added], ["reopen"], len(old) + 1),
                    "blank-then-add": (
                        old[:middle] + [""] + old[middle:] + [added],
                        ["reopen"],
                        len(old) + 2,
                    ),
                    "space-then-add": (
                        old[:middle] + [example + " "] + old[middle + 1 :] + [added],
                        ["reopen"],
                        len(old) + 1,
                    ),
                    "crlf-then-add": ([row + "\r" for row in old + [added]], ["reopen"], len(old) + 1),
                    "reorder": (
                        old[:near] + [old[near + 1], old[near]] + old[near + 2 :],
                        ["reopen", old[near + 1], old[near]],
                        near + 1,
                    ),
                    "replace": (old[:-1] + [added], ["reopen"], len(old)),
                }
            )
        for name, (new, terms, location) in tests.items():
            case = deepcopy(seed)
            case["stage"]["context"]["goals"][0]["terms"] = terms
            before = list(old)
            if name == "mixed-then-add":
                before[near] = new[near] = "other with context"
            for field, rows in [("prev", before), ("now", new)]:
                case["content"][field] = base64.b64encode(("\n".join(rows) + "\n").encode()).decode()
            expect = {"a": location}
            if name == "mixed-then-add":
                expect = {"b": location}
            if name in ("space-then-add", "blank-then-add", "crlf-then-add"):
                expect = {"a": len(old) + int(name == "blank-then-add"), "b": location}
            if name == "replace":
                expect = {"a": -len(old), "b": location}
            yield suffix + "-" + name, case, dict(path=path, where=expect)


def check(root, expected, targets, goals):
    doc = json.loads((root / "manifest.json").read_bytes())
    ids, blobs = expected
    assert set(ids) == {r["id"] for r in doc["files"]} and len(doc["files"]) == 3
    paths = {f["newPath"]: f["id"] for f in doc["files"]}
    for item in doc["files"]:
        for field, ref in zip(("beforeRef", "afterRef"), ids[item["id"]][1], strict=True):
            assert item[field] == ref
            if ref:
                assert (root / "blobs" / ref).read_bytes() == blobs[ref]
    at = paths[targets["path"]]
    places = {}
    main = []
    pending = []
    reasons = []
    for block, source, goal in zip(doc["plan"]["modules"], ("alpha.ts", "beta.ts"), goals, strict=True):
        assert block["id"] == goal["id"] and set(block["fileIds"]) - {at} == {paths[source]}
        pending.append(bool(block.get("pending")))
        main.append(any(q["fileId"] == paths[source] and q.get("line") == 1 for q in block["focus"]))
        if at in block["fileIds"]:
            points = [q for q in block["focus"] if q["fileId"] == at]
            assert len(points) <= 1
            places[block["id"]] = (
                ((1 if points[0]["side"] == "after" else -1) * points[0]["line"]) if points else None
            )
        why = block["sharedReasons"].get(at, "")
        reasons.append(
            all(x in why for x in (targets["path"], goal["title"], goal["risk"]))
            if len(targets["where"]) > 1
            else not why
        )
    return dict(
        owners=places,
        wanted=targets["where"],
        code=main,
        pending=pending,
        reasons=reasons,
        matches=places == targets["where"] and all(main) and not any(pending) and all(reasons),
        digest=hashlib.sha256(canonical(doc)).hexdigest(),
    )


if __name__ == "__main__":
    measure(*map(Path, sys.argv[1:]), generate=variants, verify=check, report="index-limits.json")
