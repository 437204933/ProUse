#!/usr/bin/env python3
"""Instrument a private GPUI copy to capture this app's synthetic frames only.

Use 'cargo fetch --locked' first. No changes to installed dependencies, the
production graph or the user's screen. The QA binary is never bundled.
"""

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASE = ROOT / ".build/frame-test"
QA = BASE / "gpui"
MANIFEST = BASE / "Cargo.toml"
WINDOW_API = r"""
thread_local! {
    pub(crate) static REVIEW_QA_RECTS: std::cell::RefCell<std::collections::HashMap<ElementId,Bounds<Pixels>>> = Default::default();
    pub(crate) static REVIEW_QA_FRAME: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}
impl Window {
    /// Bounds of the last rendered element with this test id.
    pub fn qa_rect(&self, id:&ElementId)->Option<Bounds<Pixels>> {
        REVIEW_QA_RECTS.with(|r|r.borrow().get(id).copied())
    }
    /// Consume a single synthetic input in this window only.
    pub fn qa_input(&mut self, event: PlatformInput, cx: &mut App) {
        self.dispatch_event(event, cx);
    }
    /// Present this process's own scene to a local PNG.
    pub fn qa_frame(&self, file: std::path::PathBuf) {
        REVIEW_QA_FRAME.with(|f| *f.borrow_mut() = Some(file));
        self.present();
        assert!(REVIEW_QA_FRAME.with(|f| f.borrow().is_none()));
    }
}
"""
BLIT = """
                    if let Some(file)=crate::window::REVIEW_QA_FRAME.with(|f| f.borrow_mut().take()) {
                        let tex = drawable.texture();
                        let (w,h) = (tex.width(),tex.height());
                        let stride = (w*4 + 255) / 256 * 256;
                        let count = stride.checked_mul(h).unwrap();
                        let dest = self.device.new_buffer(count, metal::MTLResourceOptions::StorageModeShared);
                        let enc = command_buffer.new_blit_command_encoder();
                        enc.copy_from_texture_to_buffer(tex,0,0,
                            metal::MTLOrigin { x:0,y:0,z:0 },
                            metal::MTLSize { width:w,height:h,depth:1 },&dest,0,stride,count,metal::MTLBlitOption::empty());
                        enc.end_encoding();
                        command_buffer.commit();
                        command_buffer.wait_until_completed();
                        // SAFETY: dest is a shared CPU-accessible block of exactly count bytes.
                        // Blit has finished, and the buffer remains alive throughout the copy.
                        let bytes = unsafe {std::slice::from_raw_parts(dest.contents().cast::<u8>(), count as usize)};
                        let mut rgba = Vec::with_capacity((w*h*4) as usize);
                        for row in bytes.chunks_exact(stride as usize) {
                            for c in row[..(w*4) as usize].chunks_exact(4) {
                                rgba.extend_from_slice(&[c[2],c[1],c[0],c[3]]);
                            }
                        }
                        image::save_buffer(file, &rgba, w as u32, h as u32, image::ColorType::Rgba8).unwrap();
                        return;
                    }
"""


def update(file, data):
    if not file.is_file() or file.read_text() != data:
        file.write_text(data)


def main():
    for kind in ("edge", "flat", "scope", "scope-empty"):
        if not (ROOT / ".build/packages" / kind / "manifest.json").is_file():
            subprocess.run(
                [sys.executable, "-B", "tools/samples.py", ".build/packages/" + kind, "--kind", kind],
                cwd=ROOT,
                check=True,
            )
    # Private fixture. Never operate on a real workspace.
    import tempfile
    from samples import create_workspace, sample, pack

    project = Path(tempfile.mkdtemp(dir=BASE.parent, prefix="frame-project-")) / "market"
    create_workspace(project)
    spec, data = sample("workspace")
    deep = project / "web/apps/market/modules/search/components/controls/inputs/options/shared"
    deep.mkdir(parents=True)
    (deep / "deeply-nested-long-component.ts").write_text("export const description = 'ready';\n")
    (project / ".gitignore").write_text("archive/\n")
    (project / "archive").mkdir()
    (project / "archive/skip.ts").write_text("const workspaceOnly = false;\n")
    (project / ".env").write_text("workspaceOnly=ignored\n")
    BASE.mkdir(exist_ok=True, parents=True)
    # An unrelated web manifest must not mask the workspace draft picker.
    bare = project.parent / "unprepared"
    bare.mkdir()
    (bare / "manifest.json").write_text("{}")
    multi = project.parent / "multiple"
    multi.mkdir()
    pack.build(spec, data, multi / ".prouse" / "search")
    spec2, data2 = sample("scope")
    pack.build(spec2, data2, multi / ".prouse" / "filters")
    (multi / ".prouse" / "incomplete").mkdir()
    update(BASE / "fixture-path", str(project))
    # Ask Cargo which dependency it actually resolved, including alternate registries.
    host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
    metadata = subprocess.run(
        ["cargo", "metadata", "--offline", "--locked", "--format-version=1", "--filter-platform", host],
        capture_output=True, text=True, cwd=ROOT,
    )
    if metadata.returncode:
        raise SystemExit(metadata.stderr + "\nRun cargo fetch --locked before building the frame test.")
    (gpui,) = [x for x in json.loads(metadata.stdout)["packages"] if x["name"] == "gpui" and x["version"] == "0.2.2"]
    source = Path(gpui["manifest_path"]).parent
    if not QA.exists():
        shutil.copytree(source, QA)
    update(QA / "src/window.rs", (source / "src/window.rs").read_text() + WINDOW_API)
    path = Path("src/elements/div.rs")
    src = (source / path).read_text()
    needle = "let has_prepaint_listener = self.prepaint_listener.is_some();"
    assert src.count(needle) == 1
    update(
        QA / path,
        src.replace(
            needle,
            """
        if let Some(id) = &self.interactivity.element_id {
            crate::window::REVIEW_QA_RECTS.with(|r| r.borrow_mut().insert(id.clone(),bounds));
        }
        """
            + needle,
        ),
    )
    path = Path("src/platform/mac/metal_renderer.rs")
    native = (source / path).read_text()
    assert native.count("command_buffer.add_completed_handler(&block);") == 1
    native = native.replace(
        "layer.set_device(&device);", "layer.set_device(&device);\n        layer.set_framebuffer_only(false);"
    )
    update(
        QA / path,
        native.replace(
            "command_buffer.add_completed_handler(&block);",
            "command_buffer.add_completed_handler(&block);\n" + BLIT,
        ),
    )
    for d in ("vendor", "src", "assets"):
        link = BASE / d
        if link.is_symlink() and link.resolve() != ROOT / d:
            link.unlink()
        if not link.exists():
            link.symlink_to(ROOT / d)
        if link.resolve() != ROOT / d:
            raise SystemExit(f"Unexpected directory in QA build: {link}")
    manifest = (ROOT / "Cargo.toml").read_text()
    if "[patch.crates-io]" in manifest:
        raise SystemExit("Resolve the GPUI source patch in Cargo.toml before instrumenting it.")
    update(MANIFEST, manifest + '\n[patch.crates-io]\ngpui = {path="gpui"}\n')
    # The local instrumentation changes only the GPUI source, never the resolved versions.
    lock, count = re.subn(
        r'(name = "gpui"\nversion = "0\.2\.2"\n)source = .*?\nchecksum = .*?\n',
        r'\1', (ROOT / "Cargo.lock").read_text(),
    )
    if count != 1:
        raise SystemExit("Expected exactly one locked GPUI 0.2.2 package.")
    update(BASE / "Cargo.lock", lock)
    target = BASE / "target"
    subprocess.run(
        [
            "cargo",
            "rustc",
            "--manifest-path",
            str(MANIFEST),
            "--target-dir",
            str(target),
            "--bin",
            "prouse",
            "-j",
            "8",
            "--offline",
            "--locked",
            "--features",
            "qa",
            "--",
            "--cfg",
            "reader_test_frames",
        ],
        cwd=ROOT,
        check=True,
    )
    binary = BASE / "capture"
    # Replacing the inode also replaces macOS's cached code signature.
    # In-place rewrites can leave taskgated rejecting a valid newer build.
    with tempfile.TemporaryDirectory(dir=BASE) as staging:
        staged = Path(staging) / binary.name
        shutil.copy2(target / "debug/prouse", staged)
        staged.replace(binary)
    if "--build" not in sys.argv:
        subprocess.run([str(binary), "--verify", "--frames"], cwd=ROOT, check=True, timeout=120)


if __name__ == "__main__":
    main()
