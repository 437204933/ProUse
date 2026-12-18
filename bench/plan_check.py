"""Replay a supplied plan in both local packers. No grouping, timing or answers are involved."""

import argparse
from copy import deepcopy
import gzip
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from path_probe import module
from run import frozen_skill, canonical, cohort, fingerprint, ROOT, stage
from score import expected_files


def exercise(reference, trial, out):
    paths = {k: frozen_skill(d) for k, d in (("A", reference), ("B", trial))}
    versions = {k: fingerprint(v) for k, v in paths.items()}
    packs = {k: module(p) for k, p in paths.items()}
    fixtures = cohort("dev", "inputs")
    previews = json.loads(gzip.decompress((reference / "outputs-B.json.gz").read_bytes()))
    assert set(previews) == set(fixtures)
    payloads = {}
    nfiles = nblobs = locations = references = 0
    for name, case in fixtures.items():
        spec = case["stage"]
        pre = previews[name]["manifest"]
        plan = deepcopy(pre["plan"])
        ids, blobs = expected_files(case)
        for g in plan["modules"]:
            references += len(g["fileIds"])
            g["fileIds"] = [ids[i][0] for i in g["fileIds"]]
            g["sharedReasons"] = {ids[i][0]: reason for i, reason in g["sharedReasons"].items()}
            for q in g.get("focus", []):
                q["fileId"] = ids[q["fileId"]][0]
                locations += int("line" in q)
        case["stage"] = {k: spec[k] for k in ("title", "beforeLabel", "afterLabel", "files", "sourceLabel")}
        case["stage"]["plan"] = plan
        # Use nested temporary names unrelated to repository paths.
        copies = {}
        for i, row in enumerate(case["stage"]["files"]):
            for side in ("before", "after"):
                if side in row:
                    new = f"record {i % 7}/内容/{i}/{side}.bin"
                    copies[new] = case["content"][row[side]]
                    row[side] = new
        case["content"] = copies
        nfiles += len(ids)
        nblobs += len(blobs)
        payloads[name] = blobs
    count = 0
    digest = hashlib.sha256()
    with TemporaryDirectory(prefix="reader-plan-") as tmp:
        root = Path(tmp)
        stage(fixtures, root / "input")
        imported = []
        for name in sorted(fixtures):
            item = root / "input" / name / "stage.json"
            expected = previews[name]["manifest"]
            manifest = None
            for tag, lib in packs.items():
                dest = root / "preview" / tag / name
                checked = lib.build(*lib.read_stage(item), dest)
                assert lib.check(dest) == checked == expected
                actual = (dest / "manifest.json").read_bytes()
                if manifest is not None:
                    assert actual == manifest
                else:
                    manifest = actual
                    digest.update(canonical([name, expected]))
                assert set(f.name for f in (dest / "blobs").iterdir()) == set(payloads[name])
                assert all((dest / "blobs" / h).read_bytes() == v for h, v in payloads[name].items())
                imported.append(str(dest))
                count += 1
        subprocess.run(
            [ROOT / "target/release/examples/verify_packages", *imported],
            capture_output=True,
            check=True,
            timeout=90,
        )
    assert versions == {k: fingerprint(v) for k, v in paths.items()}
    totals = dict(
        inputs=len(fixtures),
        files=nfiles,
        perPackageBlobs=nblobs,
        references=references,
        locations=locations,
        rustImports=count,
    )
    report = dict(
        versions=versions,
        totals=totals,
        inputHash=hashlib.sha256(canonical(fixtures)).hexdigest(),
        previewHash=digest.hexdigest(),
    )
    with out.open("x") as f:
        json.dump(report, f, indent=2)
    print(totals)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for field in ("reference", "trial", "out"):
        p.add_argument(field, type=Path)
    args = p.parse_args()
    exercise(args.reference, args.trial, args.out)
