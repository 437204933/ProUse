#!/usr/bin/env python3
"""Run the synthetic native benchmark, plus two independent recovery processes."""

import argparse
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=Path, default=root / ".build/native")
parser.add_argument("--offline", action="store_true")
args = parser.parse_args()
out = args.output.resolve()
out.mkdir(parents=True, exist_ok=True)
os.chdir(root)
flags = ["--locked", "-j", "8"]
if args.offline:
    flags.append("--offline")
for name in ("edge", "large"):
    if not (root / ".build/packages" / name / "manifest.json").exists():
        subprocess.run(
            ["python3", "-B", "tools/samples.py", ".build/packages/" + name, "--kind", name], check=True
        )
subprocess.run(["cargo", "build", "--release", "--features", "qa", *flags], check=True)
with tempfile.TemporaryDirectory(prefix="reader-verification-") as t:
    binary = Path(t) / "verify"
    target = root / os.environ.get("CARGO_TARGET_DIR", "target")
    shutil.copy2(target / "release/prouse", binary)

    def run(option="", env=None):
        result = subprocess.run(
            [str(binary), "--verify"] + ([option] if option else []), capture_output=True, env=env, timeout=90
        )
        name = option.lstrip("-") or "native"
        (out / (name + ".txt")).write_bytes(result.stdout + result.stderr)
        result.check_returncode()
        if b"complete" not in result.stdout:
            raise SystemExit("Incomplete native test")

    try:
        run()
        run("--bench")
        independent = dict(os.environ, READER_QA_STORE=str(Path(t) / "state"))
        run("--seed", independent)
        run("--resume", independent)
    finally:
        subprocess.run(["cargo", "build", "--release", *flags], check=True)
print("Native logs", out)
