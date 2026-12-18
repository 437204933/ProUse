"""Exercise the two local open paths outside the paired clock. No repository files needed."""

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import random
import sys
from tempfile import TemporaryDirectory
from unittest.mock import patch
from run import frozen_skill, fingerprint


def module(folder):
    spec = importlib.util.spec_from_file_location("pack", folder / "scripts/pack.py")
    obj = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(obj)
    return obj


def cases(parent):
    rng = random.Random(38919)
    sizes = [0, 1, 2, 16, 4095, 4096, 4097, 65535, 65536, 65537]
    data = {}
    for i in range(150):
        depth = i % 8
        name = "/".join(
            ["t-" + str(j) for j in range(depth)]
            + [("echo", "a b", "-tag", "你好", "á", "🔎")[i % 6] + str(i)]
        )
        dest = parent / name
        dest.parent.mkdir(exist_ok=True, parents=True)
        raw = rng.randbytes(sizes[(i + i // 10) % len(sizes)])
        dest.write_bytes(raw)
        data[name] = raw
    return data


def verify(pack, parent, fixtures):
    has_batch = hasattr(pack, "PrivateDirectory")
    batch = pack.PrivateDirectory(parent) if has_batch else None

    def read(name):
        if batch:
            return batch.read(name)
        pack.boundary(parent)
        return pack.local(parent, name).read_bytes()

    # Capture actual file opens on both the absolute and dir_fd routes.
    # Only this short-lived probe process installs the hook, never the Skill.
    measuring = False
    opens = []

    def observe(event, args):
        if not measuring or event != "open" or not isinstance(args[0], str):
            return
        flags = args[2]
        if (flags & os.O_ACCMODE) == os.O_RDONLY and not flags & os.O_DIRECTORY:
            opens.append((Path(args[0]).name, flags))

    sys.addaudithook(observe)
    checks = 0
    total = 0
    digest = hashlib.sha256()
    for group in [list(fixtures.items()), reversed(list(fixtures.items()))]:
        for name, expected in group:
            measuring = True
            try:
                payload = read(name)
            finally:
                measuring = False
            assert payload == expected
            assert len(opens) == checks + 1 and opens[-1][0] == Path(name).name
            if has_batch:
                required = os.O_NONBLOCK | (getattr(os, "O_NOFOLLOW_ANY", 0) or os.O_NOFOLLOW)
                assert opens[-1][1] & required == required
            total += len(payload)
            digest.update(payload)
            checks += 1
    invalid = [
        "",
        "..",
        "/.hidden",
        "a//b",
        ".." + "/file",
        "a/./b",
        "a/../b",
        "~path",
        "p\x00q",
        "a\\b",
        "b:c",
        "denied\nname",
        "t-0",
        "missing",
        "circular",
        "pipe",
        "dangling",
        "parent/child",
        "symbolic",
    ]
    for name in invalid:
        measuring = True
        try:
            read(name)
        except (OSError, ValueError):
            continue
        finally:
            measuring = False
        raise AssertionError("invalid input accepted")
    assert len(opens) == checks
    return dict(
        reads=checks, fileOpens=len(opens), bytes=total, rejected=len(invalid), digest=digest.hexdigest()
    )


def main(trial, baseline):
    folders = {k: frozen_skill(base) for k, base in (("A", baseline), ("B", trial))}
    versions = {k: fingerprint(v) for k, v in folders.items()}
    assert versions == json.loads((trial / "conditions.json").read_bytes())["hashes"]
    packs = {k: module(p) for k, p in folders.items()}
    assert hasattr(packs["B"], "PrivateDirectory")
    capability = getattr(os, "O_NOFOLLOW_ANY", 0)
    results = {}
    with TemporaryDirectory(prefix="reader-path-") as folder:
        tmp = Path(folder)
        root = tmp / "stage"
        root.mkdir(mode=0o700)
        fixtures = cases(root)
        (tmp / "child").write_text("not part of the stage")
        (root / "parent").symlink_to(tmp, target_is_directory=True)
        (root / "symbolic").symlink_to(tmp / "child")
        (root / "dangling").symlink_to(tmp / "nothing")
        (root / "circular").symlink_to(root / "circular")
        os.mkfifo(root / "pipe")
        for arm in ("A", "B"):
            results[arm] = verify(packs[arm], root, fixtures)
        with patch.object(os, "O_NOFOLLOW_ANY", 0, create=True):
            results["fallback"] = verify(packs["B"], root, fixtures)
    assert results["A"] == results["B"] == results["fallback"]
    assert {k: fingerprint(v) for k, v in folders.items()} == versions
    report = dict(versions=versions, noFollowAny=bool(capability), results=results)
    with (trial / "path-probe.json").open("x") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    print("All three equal", results["B"])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("trial", type=Path)
    p.add_argument("baseline", type=Path)
    args = p.parse_args()
    main(args.trial, args.baseline)
