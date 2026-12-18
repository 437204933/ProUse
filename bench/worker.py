"""Single-process adapter for an immutable strategy. No labels in the worker."""

import json
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path("skill/scripts").resolve()))
import group  # noqa: E402


current_reads = None
installed = False


def read_hook(event, args):
    if (
        current_reads is None
        or event != "open"
        or not isinstance(args[0], str)
        or args[2] & os.O_ACCMODE != os.O_RDONLY
        or args[2] & os.O_DIRECTORY
    ):
        return
    name = os.path.relpath(os.path.realpath(args[0]))
    if name.startswith("input/") or (
        name.startswith("preview/") and (name.endswith("/manifest.json") or "/blobs/" in name)
    ):
        current_reads.append(name)


def send(obj):
    print(json.dumps(obj, ensure_ascii=False, separators=(",", ":")), flush=True)


def run(job):
    stage = Path("input") / job["case"] / "stage.json"
    target = Path("preview") / job["slot"]
    asked = []
    pause = 0.0
    audit = []

    def answer(questions):
        nonlocal pause
        asked.extend(questions)
        a = time.perf_counter()
        send(dict(type="ask", questions=questions))
        response = json.loads(input())
        pause += (time.perf_counter() - a) * 1000
        return response

    global current_reads, installed
    if job.get("trace"):
        # The first audited job runs after the final timing run.
        if not installed:
            sys.addaudithook(read_hook)
            installed = True
        current_reads = audit
    before = time.perf_counter()
    try:
        result = group.run(stage, target, respond=answer)
        wall = (time.perf_counter() - before) * 1000
        assert result["published"]
        stages = result["stagesMs"]
        for k in ("assignment", "total"):
            stages[k] -= pause
        elapsed = wall - pause
        assert elapsed >= 0
        send(
            dict(
                type="published",
                questions=asked,
                wallMs=wall,
                elapsedMs=elapsed,
                waitMs=pause,
                phases=stages,
                stageReads=sum(p.startswith("input/") for p in audit),
                verificationReads=sum(p.startswith("preview/") for p in audit),
                rereads=len(audit) - len(set(audit)),
            )
        )
    except Exception as e:
        send(dict(type="error", questions=asked, error=f"{type(e).__name__} {e}", waitMs=pause))
    finally:
        current_reads = None


send({"type": "ready", "pid": os.getpid()})
for command in sys.stdin:
    run(json.loads(command))
