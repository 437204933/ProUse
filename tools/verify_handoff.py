#!/usr/bin/env python3
"""Compare a private local stage with a freshly published preview. Only print counts.

Use a closed, trusted workspace outside the source project. Supply the stage.json
file first and a new package directory second. Path drafts recheck referenced local files.
"""

import argparse
from collections import Counter
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills/prouse/scripts"))
import pack  # noqa: E402


def insist(condition):
    if not condition:
        raise ValueError("Inconsistent local handoff")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def identifier(fields):
    return digest(json.dumps(fields, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))


def verify(stage, package):
    src, files = pack.read_stage(stage)
    result, stored_blobs = pack.unpack(package)
    for k in ("title", "sourceLabel", "beforeLabel", "afterLabel"):
        insist(result[k] == src[k])
    by_path = {(item.get("oldPath"), item.get("newPath")): item for item in src["files"]}
    insist(len(by_path) == len(src["files"]) == len(result["files"]))
    sides = Counter()
    kinds = Counter()
    ids = {}
    blobs = set()
    for actual in result["files"]:
        old, new = actual["oldPath"], actual["newPath"]
        initial = by_path.pop((old, new))
        kind = (
            "added" if old is None else "deleted" if new is None else "modified" if old == new else "renamed"
        )
        insist(actual["kind"] == kind)
        kinds[kind] += 1
        for side in ("before", "after"):
            ref = actual[side + "Ref"]
            raw = files.get((initial["key"], side))
            insist((raw is None) == (ref is None))
            if raw is not None:
                insist(digest(raw) == ref)
                stored = stored_blobs[ref]
                data = stored if isinstance(stored, bytes) else stored.read_bytes()
                insist(raw == data)
                sides[side] += 1
                blobs.add(ref)
        fid = actual["id"]
        insist(fid == "f-" + identifier([old, new, kind, actual["beforeRef"], actual["afterRef"]]))
        insist(fid not in ids)
        ids[fid] = initial["key"]
    insist(not by_path and len(ids) == len(src["files"]))
    insist(result["snapshotId"] == "s-" + identifier([src["beforeLabel"], src["afterLabel"], sorted(ids)]))
    plan = deepcopy(result["plan"])
    occurrences = Counter()
    locations = 0
    focus = 0
    for module in plan["modules"]:
        occurrences.update(module["fileIds"])
        module["fileIds"] = [ids[key] for key in module["fileIds"]]
        module["sharedReasons"] = {ids[k]: v for k, v in module["sharedReasons"].items()}
        for item in module.get("focus", []):
            focus += 1
            item["fileId"] = ids[item["fileId"]]
            if "relatedFileIds" in item:
                item["relatedFileIds"] = [ids[key] for key in item["relatedFileIds"]]
            if item.get("line") is not None:
                data = files[(item["fileId"], item["side"])]
                chunks = data.decode("utf-8").split("\n")
                insist(0 < item["line"] <= len(chunks) - int(not chunks[-1]))
                locations += 1
    if not plan.get("preferFlat"):
        insist(set(occurrences) == set(ids))
    if "plan" in src:
        for m in src["plan"]["modules"]:
            m.setdefault("sharedReasons", {})
        insist(plan == src["plan"])
    return dict(
        files=len(ids),
        sides=dict(sides),
        uniqueBlobs=len(blobs),
        kinds=dict(kinds),
        modules=len(plan["modules"]),
        references=sum(occurrences.values()),
        shared=sum(v > 1 for v in occurrences.values()),
        focus=focus,
        located=locations,
        exactPlan="plan" in src,
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("stage", type=Path)
    p.add_argument("package", type=Path)
    args = p.parse_args()
    try:
        print(json.dumps(verify(args.stage, args.package), sort_keys=True))
    except Exception:
        raise SystemExit("The local handoff did not match. Check inputs privately before opening.") from None
