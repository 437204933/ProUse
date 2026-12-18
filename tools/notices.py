"""Build a local third-party index using the locked, native Cargo graph."""

import argparse
import hashlib
import json
import platform
import re
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parents[1]
target = ("aarch64" if platform.machine() == "arm64" else "x86_64") + "-apple-darwin"
dest = root / "licenses"
supplied = root / "vendor/notices"


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked", "--offline"], cwd=root, text=True)


def graph():
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
    nodes = cargo(
        "tree",
        "--target",
        target,
        "-p",
        "prouse",
        "-e",
        "normal",
        "--prefix",
        "none",
        "--no-dedupe",
        "-f",
        "{p}",
    )
    selected = {" ".join(row.split()[:2]) for row in nodes.splitlines()}
    result = [p for p in metadata["packages"] if p["source"] and f"{p['name']} v{p['version']}" in selected]
    return sorted(result, key=lambda p: (p["name"], p["version"]))


def collect(p):
    folder = Path(p["manifest_path"]).parent
    existing = sorted(
        f
        for f in folder.iterdir()
        if f.is_file() and re.match(r"^(licen[cs]e|copying|unlicense|notice|copyright)", f.name, re.I)
    )
    texts = [(f.name, f.read_text(errors="replace").strip()) for f in existing]
    upstream = supplied / (p["name"] + "-" + p["version"] + ".txt")
    if upstream.is_file():
        texts.append(("upstream", upstream.read_text().strip()))
    if not texts and p["license"] == "MIT":
        # Some published archives declare only the SPDX identifier. Reuse the
        # standard permission text, retain the crate's own metadata above.
        notice = (root / "vendor/rscode-diff/NOTICE.txt").read_text()
        texts.append(
            (
                "MIT (declared by crate; no separate license file in archive)",
                notice[notice.index("Permission is hereby granted") :].strip(),
            )
        )
    return texts


def missing(packages):
    deps = []
    for p in packages:
        if p["license"] == "MIT" and collect(p)[0][0].startswith("MIT (declared"):
            vcs = Path(p["manifest_path"]).with_name(".cargo_vcs_info.json")
            deps.append(
                dict(
                    name=p["name"],
                    version=p["version"],
                    url=p["repository"],
                    ref=json.loads(vcs.read_bytes())["git"]["sha1"] if vcs.exists() else None,
                )
            )
    return deps


def write(packages):
    lines = [
        "ProUse · macOS · " + target,
        "Dependency notices and package metadata from the locked native dependency graph.",
        "See the separate RSCode notices for the embedded diff crate.",
        "When a dependency offers Apache-2.0, the Apache-2.0 text is also included with RSCode.",
        "The license expressions and upstream links below are as declared by their packages.",
        "Shared texts appear once, indexed by the first 16 hexadecimal digits of SHA-256.",
        "",
    ]
    sections = {}
    for p in packages:
        parts = [
            p["name"] + " " + p["version"],
            p["license"] or p["license_file"] or "",
            p["repository"] or p["homepage"] or "https://crates.io/crates/" + p["name"],
        ]
        label = re.sub(r"\s*<[^>]*>", "", " · ".join(p["authors"]))
        if label.strip():
            parts.append(label)
        for name, text in collect(p):
            digest = hashlib.sha256(text.encode()).hexdigest()[:16]
            if text:
                assert sections.setdefault(digest, text) == text
                parts.append(name + " " + digest)
        lines.append("  |  ".join(parts))
    for key, text in sections.items():
        lines.extend(["", "=" * 20 + " " + key + " " + "=" * 20, text])
    dest.mkdir(exist_ok=True)
    (dest / "ThirdPartyNotices.txt").write_text("\n".join(lines) + "\n")
    print(
        len(packages),
        "packages",
        len(sections),
        "texts",
        len(missing(packages)),
        "packages with SPDX-only MIT metadata and a shared MIT text",
    )


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--missing", action="store_true")
    args = cli.parse_args()
    packages = graph()
    if args.missing:
        print(json.dumps(missing(packages)))
    else:
        write(packages)
