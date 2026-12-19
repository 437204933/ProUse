#!/usr/bin/env python3
"""Reopen a local draft in a second isolated native process without confirming.

Usage: python3 -B tools/check_draft.py examples/packages/demo
Pass --build to compile the QA target once. The ordinary app has no QA switches.
This diagnostic consumes one user-selected local package only. Its output never
includes the title, versions, paths, content, identifiers, questions or reasons.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / ".build/draft-check"


def deny_network(source=None):
    # Opt-in macOS diagnostic only. The normal build never uses sandbox-exec.
    prefix = ["/usr/bin/sandbox-exec"]
    profile = "(version 1)(allow default)(deny network*)"
    if source is not None:
        prefix += ["-D", f"INPUT={source}"]
        profile += '(deny file-read* (subpath (param "INPUT")))'
    return prefix + ["-p", profile]


def check_denials(source):
    # In a separate child, show these flags actually prohibit both operations.
    program = """
import socket,sys
from pathlib import Path
try:
    (Path(sys.argv[1]) / "manifest.json").read_bytes()
except PermissionError:
    pass
else:
    raise SystemExit(2)
try:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
except PermissionError:
    pass
else:
    raise SystemExit(3)
"""
    result = subprocess.run(
        deny_network(source) + [sys.executable, "-B", "-c", program, str(source)],
        cwd=ROOT,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=30,
    )
    if result.returncode:
        raise SystemExit("The offline diagnostic could not enforce both restrictions.")
    print("Control process denied source manifest read and loopback bind.")


def process(option, env, prefix=()):
    result = subprocess.run(
        [*prefix, str(BINARY), "--verify", option],
        env=env,
        cwd=ROOT,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=600,
    )
    if result.returncode or b"complete\n" not in result.stdout:
        raise SystemExit(f"Native draft verification failed at {option} (exit {result.returncode})")
    if option == "--draft-copy":
        assert b"Private local draft import OK." in result.stdout
        print("First process opened the draft. No confirmation or changes to reading progress.")
    else:
        found = re.search(rb"Reopened from private copy alone\..*Simplified comparisons=(\d+)", result.stdout)
        if not found:
            raise SystemExit("Missing native verification")
        print("Fresh process read only the copy. Both sides, original lines, spans, and all targets checked.")
        print(
            "Simplified comparisons", int(found.group(1)), "No confirmation or changes to reading progress."
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--build", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument(
        "--isolate",
        action="store_true",
        help="Use sandbox-exec to deny networking and exclude the original directory on reopening (macOS only)",
    )
    args = parser.parse_args()
    if args.build:
        flags = ["--locked", "-j", "8"] + (["--offline"] if args.offline else [])
        BINARY.parent.mkdir(parents=True, exist_ok=True)
        try:
            subprocess.run(["cargo", "build", "--features", "qa", *flags], cwd=ROOT, check=True)
            target = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
            with tempfile.TemporaryDirectory(dir=BINARY.parent) as tmp:
                staged = Path(tmp) / "draft"
                shutil.copy2(target / "debug/prouse", staged)
                staged.replace(BINARY)
        finally:
            subprocess.run(["cargo", "build", *flags], cwd=ROOT, check=True)
    if not BINARY.is_file():
        raise SystemExit("Build the local QA executable with --build first.")
    with tempfile.TemporaryDirectory(prefix="reader-draft-test-") as tmp:
        env = dict(os.environ, READER_QA_STORE=str(Path(tmp) / "library"))
        env.pop("READER_QA_PACKAGE", None)
        source = args.package.resolve(strict=True)
        if args.isolate:
            check_denials(source)
        process(
            "--draft-copy", dict(env, READER_QA_PACKAGE=str(source)), deny_network() if args.isolate else ()
        )
        process("--draft-reopen", env, deny_network(source) if args.isolate else ())
        if args.isolate:
            print("Network denied for both native processes. Original directory denied on reopening.")


if __name__ == "__main__":
    main()
