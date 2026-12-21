"""Wrap the bundled release app in a drag-to-install disk image. Writes only to dist.

Finder lays out the window, so the first run asks to let the terminal control Finder.
"""

import os
import plistlib
import shutil
import subprocess
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
dist = root / "dist"
app = dist / "ProUse.app"
backdrop = root / "assets" / "dmg-background.png"
if app.is_symlink() or not app.is_dir():
    raise SystemExit(f"Missing {app}. Run python3 -B tools/bundle.py first.")
if not backdrop.is_file() or not backdrop.stat().st_size:
    raise SystemExit(f"Missing {backdrop.name}. Run swift tools/dmg_background.swift first.")
subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
binary = app / "Contents/MacOS" / info["CFBundleExecutable"]
arch = "-".join(subprocess.check_output(["lipo", "-archs", str(binary)], text=True).split())
target = dist / f"ProUse-{info['CFBundleShortVersionString']}-macOS-{arch}.dmg"
if target.is_symlink():
    raise SystemExit(f"Refusing to replace a symlink at {target}")
# Icon centers match tools/dmg_background.swift. The bounds include the title
# bar, so the window shows a little less than the 660 x 400 backdrop and never
# exposes a blank strip below it.
layout = """
on run {mount}
    set root to POSIX file mount as alias
    tell application "Finder"
        tell folder root
            open
            tell container window
                set current view to icon view
                set toolbar visible to false
                set statusbar visible to false
                set bounds to {200, 120, 860, 520}
            end tell
            tell icon view options of container window
                set arrangement to not arranged
                set icon size to 128
                set text size to 13
            end tell
            set background picture of icon view options of container window to file ".background:%s"
            set position of item "%s" to {180, 148}
            set position of item "Applications" to {480, 148}
            update without registering applications
            close
        end tell
    end tell
end run
""" % (backdrop.name, app.name)
with tempfile.TemporaryDirectory(prefix="dmg-", dir=dist) as tmp:
    staged = Path(tmp) / "ProUse"
    shutil.copytree(app, staged / app.name, symlinks=True)
    # The only link in the image: the drop target that makes dragging an install.
    os.symlink("/Applications", staged / "Applications")
    (staged / ".background").mkdir()
    shutil.copy2(backdrop, staged / ".background" / backdrop.name)
    draft = Path(tmp) / "draft.dmg"
    subprocess.run(
        ["hdiutil", "create", "-quiet", "-volname", "ProUse", "-srcfolder", str(staged), "-fs", "HFS+", "-format", "UDRW", str(draft)],
        check=True,
    )
    if os.environ.get("PROUSE_DMG_HEADLESS") != "1":
        attached = subprocess.check_output(["hdiutil", "attach", "-readwrite", "-noverify", "-noautoopen", "-plist", str(draft)])
        mount = next(e["mount-point"] for e in plistlib.loads(attached)["system-entities"] if "mount-point" in e)
        try:
            subprocess.run(["osascript", "-e", layout, mount], check=True)
            if not (Path(mount) / ".DS_Store").is_file():
                raise SystemExit("Finder did not save the window layout")
            subprocess.run(["codesign", "--verify", "--deep", "--strict", str(Path(mount) / app.name)], check=True)
        finally:
            subprocess.run(["hdiutil", "detach", "-quiet", mount], check=True)
    image = Path(tmp) / target.name
    subprocess.run(["hdiutil", "convert", "-quiet", str(draft), "-format", "UDZO", "-o", str(image)], check=True)
    subprocess.run(["hdiutil", "verify", "-quiet", str(image)], check=True)
    os.replace(image, target)
print(target)
