"""Post-review checks of complete opened paths, package permissions and draft revision."""

import argparse
from collections import Counter
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
from stat import S_IMODE, S_ISDIR
import subprocess
import sys
from tempfile import TemporaryDirectory
from unittest.mock import patch

from path_probe import module
from run import frozen_skill, ROOT, fingerprint, canonical

sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "tools"))
from samples import sample


def stage(root):
    spec, raw = sample("demo")
    expected = []
    for i, f in enumerate(spec["files"]):
        for side in ("before", "after"):
            name = f"part {i}/{side}/data"
            file = root / name
            file.parent.mkdir(parents=True)
            file.write_bytes(raw[f["key"], side])
            expected.append(file)
            f[side] = name
    manifest = root / "stage.json"
    manifest.write_bytes(canonical(spec))
    return manifest, [manifest, *expected]


def run(pack, root, fallback):
    root.mkdir(mode=0o700)
    source, inputs = stage(root / "staging")
    paths = {}
    opened = []
    raw_open = os.open

    def observe(name, flags, *rest, dir_fd=None, **kw):
        fd = raw_open(name, flags, *rest, dir_fd=dir_fd, **kw)
        try:
            local = Path(name)
            if dir_fd is not None and not local.is_absolute():
                parent = paths[dir_fd]
                assert os.path.samestat(os.fstat(dir_fd), parent.lstat()) and parent.is_dir()
                local = parent / local
            if S_ISDIR(os.fstat(fd).st_mode):
                paths[fd] = local
            elif flags & os.O_ACCMODE == os.O_RDONLY:
                assert local.is_absolute()
                assert os.path.samestat(os.fstat(fd), local.lstat()) and local.is_file()
                assert (dir_fd is not None) == fallback
                opened.append(local)
        except BaseException:
            os.close(fd)
            raise
        return fd

    output = root / "original"
    candidate = root / "revised"
    revision = root / "plan.json"
    draft = output / "draft.json"
    bit = 0 if fallback else getattr(os, "O_NOFOLLOW_ANY", 0)
    assert bit or fallback
    with patch.object(os, "O_NOFOLLOW_ANY", bit, create=True), patch.object(os, "open", side_effect=observe):
        published = pack.build(*pack.read_stage(source), output)
        blobs = [f.name for f in (output / "blobs").iterdir()]

        def package_reads(folder):
            return [folder / "manifest.json", *[folder / "blobs" / h for h in blobs]]

        assert Counter(inputs) == Counter(p for p in opened if p.is_relative_to(source.parent))
        assert Counter([p.name for p in opened]) == Counter([p.name for p in inputs + package_reads(output)])
        assert len(set(p.parent.parent for p in opened if p.name == "data")) == 3
        opened.clear()
        assert pack.check(output) == published
        assert Counter(opened) == Counter(package_reads(output))
        edited = deepcopy(published)
        edited["plan"]["modules"][0].update(pending=True, reason="")
        draft.write_bytes(canonical(edited))
        plan = deepcopy(published["plan"])
        plan.update(parentRevision=plan["revision"], revision=plan["revision"] + 1)
        revision.write_bytes(canonical(plan))
        opened.clear()
        new = pack.revise(draft, revision, candidate)
        assert Counter(p for p in opened if p.is_relative_to(output) or p == revision) == Counter(
            [draft, revision, *[output / "blobs" / h for h in blobs]]
        )
        assert len(opened) == len(blobs) * 2 + 3
        opened.clear()
        assert pack.check(candidate) == new and new["plan"] == plan
        assert Counter(opened) == Counter(package_reads(candidate))
        assert published == pack.check(output)
        assert draft.read_bytes() == canonical(edited)
        for folder in (output, candidate):
            for item in (folder, folder / "blobs"):
                assert S_IMODE(item.stat().st_mode) == 0o700
        for name in ("plan:v2.json", "~draft.json"):
            bad = root / name
            bad.write_bytes(revision.read_bytes())
            try:
                pack.revise(draft, bad, root / "invalid")
            except ValueError:
                assert not (root / "invalid").exists()
            else:
                raise AssertionError("unexpected filename accepted")
        assert not list(root.glob(".reader-*"))
    subprocess.run(
        [ROOT / "target/release/examples/verify_packages", output, candidate],
        check=True,
        timeout=30,
        capture_output=True,
    )
    return dict(
        repeatedBasenameFiles=len(inputs) - 1,
        stageEntries=len(inputs),
        blobs=len(blobs),
        revisedReads=len(blobs) + 2,
        readbackPerPackage=1 + len(blobs),
        directoryModes=["0700"] * 4,
        deniedFilenames=2,
        originalDraftUnchanged=True,
        revision=new["plan"]["revision"],
        manifestHashes=[
            hashlib.sha256((f / "manifest.json").read_bytes()).hexdigest() for f in (output, candidate)
        ],
    )


def main(trial):
    strategy = frozen_skill(trial)
    expected = json.loads((trial / "conditions.json").read_bytes())["hashes"]["B"]
    assert fingerprint(strategy) == expected
    pack = module(strategy)
    with TemporaryDirectory(prefix="reader-revision-") as scratch:
        root = Path(scratch).resolve()
        native = run(pack, root / "native", False)
        fallback = run(pack, root / "fallback", True)
    assert native == fallback and fingerprint(strategy) == expected
    with (trial / "path-revision.json").open("x") as file:
        json.dump(dict(strategy=expected, native=native, fallback=fallback, rustImports=4), file, indent=2)
    print("Full read paths, directory modes, pending repair, revision, original all verified", expected[:12])


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("trial", type=Path)
    main(cli.parse_args().trial)
