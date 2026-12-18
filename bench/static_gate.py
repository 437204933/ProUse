"""Run the optional keyless Tier 1 gate only on an already reviewed and rated tree."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import time

from rate import digest, read
from run import frozen_skill, CURRENT, ROOT, fingerprint, save


def main(trial, name, archive=False):
    rated = trial / "quality"
    record = read(rated / "rating.json")
    independent = trial / record["review"]
    source = frozen_skill(trial) if archive else CURRENT
    h = fingerprint(source)
    assert (
        h == fingerprint(frozen_skill(trial)) == read(trial / "conditions.json")["hashes"]["B"]
    )
    assert h == record["checkedHash"] == record["reviewedHash"]
    assert not record["exitCode"] and record["reports"]
    assert all(digest(rated / path) == sha for path, sha in record["reports"].items())
    assert record["reviewSha"] == digest(independent / "agy-review.txt")
    assert record["executable"] == shutil.which("skillevaluator")
    if not name.startswith("tier1") or not name.replace("-", "").isalnum():
        raise ValueError("Choose a fresh tier1 output directory.")
    out = trial / name
    out.mkdir(exist_ok=False)
    cmd = [
        "skillevaluator",
        "tier1",
        str(source.relative_to(ROOT)),
        "--no-llm",
        "-r",
        "json,markdown",
        "-o",
        str(out.relative_to(ROOT)),
    ]
    meta = dict(
        command=cmd,
        version=record["version"],
        material=record["material"],
        reviewedHash=h,
        qualityRecordSha=digest(rated / "rating.json"),
        utc=time.strftime("%FT%TZ", time.gmtime()),
    )
    save(out / "invocation.json", meta)
    t = time.monotonic()
    env = dict(
        os.environ, PYTHONDONTWRITEBYTECODE="1", SEMGREP_SEND_METRICS="off", SEMGREP_ENABLE_VERSION_CHECK="0"
    )
    try:
        result = subprocess.run(cmd, cwd=ROOT, capture_output=True, timeout=600, env=env)
        stdout, stderr, code = result.stdout, result.stderr, result.returncode
    except subprocess.TimeoutExpired as e:
        stdout, stderr, code = e.stdout or b"", e.stderr or b"", 124
    (out / "scan.stdout").write_bytes(stdout)
    (out / "scan.stderr").write_bytes(stderr)
    meta.update(
        seconds=time.monotonic() - t,
        exitCode=code,
        checkedHash=fingerprint(source),
        reports={
            str(f.relative_to(out)): digest(f)
            for f in sorted(out.rglob("*"))
            if f.name != "invocation.json" and f.suffix in (".md", ".json")
        },
    )
    save(out / "invocation.json", meta)
    print("exit", code, "time", round(meta["seconds"], 3), "reports", list(meta["reports"]))
    if code or not meta["reports"] or meta["checkedHash"] != h:
        raise SystemExit(1)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("trial", type=Path)
    p.add_argument("--name", default="tier1")
    p.add_argument("--archive", action="store_true", help="Use the exact reviewed and rated snapshot")
    args = p.parse_args()
    main(args.trial.resolve(), args.name, args.archive)
