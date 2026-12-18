"""Read-only verification of a *new* draft and its release App copy. Prints counts only."""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills/prouse/scripts"))
import pack


def insist(ok):
    if not ok:
        raise ValueError("Import verification failed")


def defaults(plan):
    out = dict(parentRevision=None, openQuestions=[], sources=[], preferFlat=False) | plan
    out["sources"] = [dict(locator="") | item for item in out["sources"]]
    modules = []
    for m in out["modules"]:
        block = (
            dict(reason="", purpose="", scope="", pending=False, focus=[], sourceIds=[], sharedReasons={}) | m
        )
        block["focus"] = [dict(rationale="", symbol=None, side=None, line=None) | f for f in block["focus"]]
        modules.append(block)
    return out | dict(modules=modules)


def verify(package, store):
    original = pack.check(package)
    key = original["snapshotId"]
    copy = store / "Snapshots" / key
    saved = pack.check(copy)
    insist(original | {"plan": defaults(original["plan"])} == saved | {"plan": defaults(saved["plan"])})
    state = pack.local(copy, "session.json")
    session = json.loads(state if isinstance(state, bytes) else state.read_bytes())
    insist(session["snapshotId"] == key and session["mode"] == "draft")
    insist(session["readFileIds"] == [] and session["confirmed"] is None and session["candidate"] is None)
    insist(defaults(session["draft"]) == defaults(original["plan"]))
    return dict(
        files=len(saved["files"]), modules=len(saved["plan"]["modules"]), draft=True, confirmed=False, read=0
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 -I -B tools/verify_import.py PACKAGE")
    try:
        root = Path.home() / "Library/Application Support/ProUse"
        insist(not root.is_symlink() and not (root / "Snapshots").is_symlink())
        print(json.dumps(verify(Path(sys.argv[1]), root)))
    except Exception:
        raise SystemExit("No matching unedited release draft verified. No user data changed.") from None
