"""Bundle a built local binary. Writes only to project build output."""

import hashlib
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
probe = "--probe" in sys.argv
debug = "--debug" in sys.argv or probe
name = "ProUse Probe" if probe else "ProUse"
executable = "prouse-probe" if probe else "prouse"
base = root / (".build" if debug else "dist")
base.mkdir(exist_ok=True)
target = base / f"{name}.app"
cargo_target = root / os.environ.get("CARGO_TARGET_DIR", "target")
binary = cargo_target / ("debug" if debug else "release") / ("examples/single" if probe else executable)
bundle_id = "local.prouse.probe" if probe else ("local.prouse.app.dev" if debug else "local.prouse.app")
icon = root / "assets" / "ProUse.icns"
if not probe:
    for asset in (icon, root / "assets/ProUse.png"):
        if not asset.is_file() or not asset.stat().st_size:
            raise SystemExit(f"Missing {asset.name}. Run swift tools/icon.swift first.")
if target.is_symlink():
    raise SystemExit(f"Refusing to replace a symlink at {target}")
# Select the intended target explicitly, even if the previous command built QA.
build = ["cargo", "build", "--locked", "--offline"]
env = os.environ.copy()
if not debug:
    env["MACOSX_DEPLOYMENT_TARGET"] = "13.0"
    build.append("--release")
build.extend(["--example", "single"] if probe else ["--bin", executable])
subprocess.run(build, cwd=root, check=True, env=env)
notices = root / "licenses/ThirdPartyNotices.txt"
if not debug or not notices.is_file():
    subprocess.run([sys.executable, "-B", "tools/notices.py"], cwd=root, check=True, env=env)
if not binary.is_file():
    raise SystemExit(f"Missing executable {binary}")
if not debug:
    commands = subprocess.check_output(["otool", "-l", str(binary)], text=True)
    minimum = [line.split()[1] for line in commands.splitlines() if line.strip().startswith("minos ")]
    if not minimum or any(version.split(".")[:2] != ["13", "0"] for version in minimum):
        raise SystemExit(f"Expected a macOS 13.0 deployment target, found {minimum!r}")
with tempfile.TemporaryDirectory(prefix="bundle-", dir=base) as tmp:
    staged = Path(tmp) / target.name
    files = staged / "Contents"
    resources = files / "Resources"
    resources.mkdir(parents=True)
    (files / "MacOS").mkdir()
    shutil.copy2(binary, files / "MacOS" / executable)
    info = dict(
        CFBundleExecutable=executable,
        CFBundleIdentifier=bundle_id,
        CFBundleDisplayName=name,
        CFBundleName=name,
        CFBundlePackageType="APPL",
        CFBundleVersion="3",
        CFBundleShortVersionString="0.3.0",
        CFBundleInfoDictionaryVersion="6.0",
        LSMinimumSystemVersion="13.0",
        NSHighResolutionCapable=True,
        NSPrincipalClass="NSApplication",
        NSHumanReadableCopyright="ProUse · Includes RSCode by Artur Rok. See Resources for notices.",
    )
    if not probe:
        # Only the deterministic, built-in example is included. Never copy a user package.
        fixture = root / "examples/packages/demo"
        demo = resources / "Example"
        (demo / "blobs").mkdir(parents=True)
        manifest = (fixture / "manifest.json").read_bytes()
        if (
            hashlib.sha256(manifest).hexdigest()
            != "1a7fcb86f6b68cd79933901ef92cee446c154ecee9ccf7c67393c5a252051bfb"
        ):
            raise ValueError("Unrecognized fixture, rebuild the original synthetic demo")
        payload = json.loads(manifest)
        if payload["snapshotId"] != "s-6e567f1bc066c1760a4add5438e764b9aaa8712e29e94269f91c213ea70f9b3c":
            raise ValueError("Built-in example fingerprint changed")
        (demo / "manifest.json").write_bytes(manifest)
        for entry in payload["files"]:
            for field in ("beforeRef", "afterRef"):
                ref = entry[field]
                if ref:
                    if len(ref) != 64 or not all(c in "0123456789abcdef" for c in ref):
                        raise ValueError("Invalid example blob")
                    data = (fixture / "blobs" / ref).read_bytes()
                    if hashlib.sha256(data).hexdigest() != ref:
                        raise ValueError("Corrupt fixture")
                    (demo / "blobs" / ref).write_bytes(data)
        info.update(
            CFBundleDocumentTypes=[
                dict(
                    CFBundleTypeName="ProUse Manifest",
                    CFBundleTypeRole="Viewer",
                    LSHandlerRank="Alternate",
                    LSItemContentTypes=["public.json"],
                )
            ]
        )
    if icon.is_file():
        info["CFBundleIconFile"] = icon.name
        shutil.copy2(icon, resources / icon.name)
    for notice in ("LICENSE.txt", "NOTICE.txt", "README.md"):
        shutil.copy2(root / "vendor" / "rscode-diff" / notice, resources / ("RSCode-" + notice))
    shutil.copy2(notices, resources / notices.name)
    (files / "Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(staged)], check=True)
    subprocess.run(["codesign", "--verify", "--strict", str(staged)], check=True)
    if target.exists():
        old = target / "Contents" / "Info.plist"
        if (
            target.is_symlink()
            or not old.is_file()
            or plistlib.loads(old.read_bytes()).get("CFBundleIdentifier") != bundle_id
        ):
            raise SystemExit(f"Refusing to replace unrelated output {target}")
        os.rename(target, Path(tmp) / "previous.app")
    try:
        os.rename(staged, target)
    except Exception:
        if (Path(tmp) / "previous.app").exists():
            os.rename(Path(tmp) / "previous.app", target)
        raise
print(target)
