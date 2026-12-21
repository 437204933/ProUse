"""Bundle a built local binary. Writes only to project build output."""

import hashlib
import os
import plistlib
import re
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
    cargo_text = (root / "Cargo.toml").read_text(encoding="utf-8")
    ver_match = re.search(r'^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"', cargo_text, re.M)
    if not ver_match:
        raise SystemExit("Cannot read package version from Cargo.toml.")
    app_version = ver_match.group(1)
    try:
        count = int(subprocess.check_output(["git", "rev-list", "--count", "HEAD"], cwd=root, text=True).strip())
        build_number = str(max(9, count))
    except Exception:
        build_number = "9"
    info = dict(
        CFBundleExecutable=executable,
        CFBundleIdentifier=bundle_id,
        CFBundleDisplayName=name,
        CFBundleName=name,
        CFBundlePackageType="APPL",
        CFBundleVersion=build_number,
        CFBundleShortVersionString=app_version,
        CFBundleInfoDictionaryVersion="6.0",
        LSMinimumSystemVersion="13.0",
        NSHighResolutionCapable=True,
        NSPrincipalClass="NSApplication",
        NSHumanReadableCopyright="ProUse · Includes RSCode by Artur Rok. See Resources for notices.",
    )
    if not probe:
        # Generate a synthetic sample from fixed in-repository strings only.
        # Pin both relative paths and content, including unchanged project files.
        sys.path.insert(0, str(root / "tools"))
        from samples import create_workspace

        demo = resources / "Example"
        create_workspace(demo)
        digest = hashlib.sha256()
        for entry in sorted(demo.rglob("*")):
            if entry.is_symlink():
                raise ValueError("Unexpected link in the built-in example")
            if entry.is_file():
                digest.update(entry.relative_to(demo).as_posix().encode() + b"\0")
                digest.update(hashlib.sha256(entry.read_bytes()).digest())
        if digest.hexdigest() != "a48cf2936adab1a307b2390cbf379c633edf1ebbae6f3fa9376b064139b3ea61":
            raise ValueError("Built-in workspace fingerprint changed")
        info.update(
            CFBundleDocumentTypes=[
                dict(
                    CFBundleTypeName="ProUse Manifest",
                    CFBundleTypeRole="Viewer",
                    LSHandlerRank="Alternate",
                    LSItemContentTypes=["public.json"],
                ),
                dict(
                    CFBundleTypeName="ProUse Workspace",
                    CFBundleTypeRole="Viewer",
                    LSHandlerRank="Alternate",
                    LSItemContentTypes=["public.folder"],
                ),
            ]
        )
    if icon.is_file():
        info["CFBundleIconFile"] = icon.name
        shutil.copy2(icon, resources / icon.name)
    for notice in ("LICENSE.txt", "NOTICE.txt", "README.md"):
        shutil.copy2(root / "vendor" / "rscode-diff" / notice, resources / ("RSCode-" + notice))
    shutil.copy2(notices, resources / notices.name)
    (files / "Info.plist").write_bytes(plistlib.dumps(info))
    # The bundle contains no user inputs. Keep a restrictive caller umask
    # from making its synthetic example unreadable after a shared install.
    staged.chmod(0o755)
    for entry in staged.rglob("*"):
        if entry.is_symlink():
            raise ValueError("Unexpected link in .app")
        is_program = entry == files / "MacOS" / executable
        entry.chmod(0o755 if entry.is_dir() or is_program else 0o644)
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
