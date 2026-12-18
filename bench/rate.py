"""Rate the exact snapshot after a human/host has verified the independent reply."""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import time
from pathlib import Path

from run import frozen_skill, CURRENT, ROOT, fingerprint, save


def read(path):
    return json.loads(path.read_bytes())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def approved_verdict(reply):
    """Check the independent final verdict before accepting the host's disposition."""
    lines = [line.strip() for line in reply.splitlines() if line.strip()]
    if not lines:
        return False
    last = lines[-1].replace("**", "").replace("`", "").lstrip("# \t")
    return bool(
        re.match(r"^(?:(?:最终|本轮|复核|审阅|评审)*结论\s*[：:]\s*)?通过(?:$|[\s。（(，,！!])", last)
    ) and not any(
        marker in last for marker in ("不通过", "未通过", "需修改", "证据不足", "再通过", "通过后再审")
    )


def main(trial, attempt):
    directory = trial / attempt
    audit = read(directory / "invocation.json")
    packet = read(directory / "packet.json")
    snapshot = frozen_skill(trial)
    hash_b = read(trial / "conditions.json")["hashes"]["B"]
    reply = directory / "agy-review.txt"
    disposition = directory / "disposition.md"
    if (
        audit.get("model") != "gemini-helium-xhigh"
        or audit["command"][1:3] != ["--model", audit["model"]]
        or audit["packet"] != packet
        or audit["exitCode"]
        or not audit["unchanged"]
        or audit["fileCount"] != 1
        or digest(directory / "review-input.md") != packet["inputSha"]
        or packet["material"] not in reply.read_text()
        or not approved_verdict(reply.read_text())
        or packet["material"] not in disposition.read_text()
        or "通过" not in disposition.read_text()
    ):
        raise ValueError("Verify independent evidence and write its disposition before rating.")
    if len({packet["fingerprint"], hash_b, fingerprint(CURRENT), fingerprint(snapshot)}) != 1:
        raise ValueError("The version under review changed.")
    cli = shutil.which("skillevaluator")
    skill = Path.home() / ".codex/skills/skillevaluator/SKILL.md"
    if not cli or not skill.is_file():
        raise ValueError("Missing local SkillEvaluator skill or CLI.")
    out = trial / "quality"
    out.mkdir(exist_ok=False)
    version = subprocess.run([cli, "--version"], cwd=ROOT, capture_output=True, text=True)
    cmd = [
        "skillevaluator",
        "quality-check",
        str(CURRENT.relative_to(ROOT)),
        "-r",
        "json,markdown",
        "-o",
        str(out.relative_to(ROOT)),
    ]
    info = dict(
        skill=str(skill),
        resolved=str(skill.resolve()),
        skillSha=digest(skill),
        executable=cli,
        version=(version.stdout + version.stderr).strip(),
        versionExit=version.returncode,
        command=cmd,
        reviewedHash=hash_b,
        material=packet["material"],
        review=attempt,
        reviewModel=audit["model"],
        reviewSha=digest(reply),
        utc=time.strftime("%FT%TZ", time.gmtime()),
    )
    save(out / "rating.json", info)
    print(info["resolved"], info["version"])
    version.check_returncode()
    start = time.monotonic()
    try:
        run = subprocess.run(cmd, cwd=ROOT, capture_output=True, timeout=240)
        stdout, stderr, code = run.stdout, run.stderr, run.returncode
    except subprocess.TimeoutExpired as e:
        stdout, stderr, code = e.stdout or b"", e.stderr or b"", 124
    (out / "rating.stdout").write_bytes(stdout)
    (out / "rating.stderr").write_bytes(stderr)
    info.update(
        seconds=time.monotonic() - start,
        exitCode=code,
        checkedHash=fingerprint(CURRENT),
        reports={
            f.name: digest(f)
            for f in sorted(out.glob("*"))
            if f.name != "rating.json" and f.suffix in (".md", ".json")
        },
    )
    save(out / "rating.json", info)
    print("exit", code, "time", round(info["seconds"], 3), "reports", list(info["reports"]))
    if hash_b != info["checkedHash"] or not info["reports"] or code:
        raise SystemExit(1)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("trial", type=Path)
    p.add_argument("attempt")
    args = p.parse_args()
    main(args.trial.resolve(), args.attempt)
