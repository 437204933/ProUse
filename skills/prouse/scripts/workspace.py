"""Make a path draft in the approved project. No Git operation in the reader."""

import argparse
import io
import hashlib
import json
import os
import re
import stat
import subprocess
import sys
import unicodedata
from collections import Counter
from pathlib import Path

import pack
from pack import PrivateDirectory, check_fields, require


def git(root, *args, data=b""):
    """Only the operator's project and fixed plumbing commands can select objects."""
    dot = root / ".git"
    mode = dot.lstat().st_mode
    require(stat.S_ISDIR(mode) or stat.S_ISREG(mode), "Choose a local checkout")
    result = subprocess.run(
        ["/usr/bin/git", "--no-pager", "--no-lazy-fetch", "--no-replace-objects",
         "--literal-pathspecs", "--git-dir=" + str(dot), "--work-tree=" + str(root),
         "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
         "-c", "core.attributesFile=/dev/null", "-c", "diff.renames=false", *args],
        cwd=root, input=data, capture_output=True, timeout=60, check=False,
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1",
             "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0",
             "GIT_ALLOW_PROTOCOL": "", "GIT_OPTIONAL_LOCKS": "0", "GIT_NO_LAZY_FETCH": "1"},
    )
    require(result.returncode == 0, "Local Git read failed. Verify the pinned commits or use a staged package")
    return result.stdout


def query(ids):
    return "".join(x + "\n" for x in ids).encode("ascii")


def check_ids(commits):
    require(all(re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", x) for x in commits),
            "Pass full, pinned commit IDs")


def blobs(root, ids, commits):
    # Validate the commit objects in the same bounded-lifetime batch as the
    # file contents. No checkout, filters, user aliases or per-path commands.
    raw = io.BytesIO(git(root, "cat-file", "--batch", "--buffer", data=query([*commits, *ids])))
    result = {}
    for kind, objects in ((b"commit", commits), (b"blob", ids)):
        for oid in objects:
            header = raw.readline().split()
            require(len(header) == 3 and header[:2] == [oid.encode(), kind], "Missing commit or blob")
            size = int(header[2])
            require(size >= 0, "Invalid Git object length")
            value = raw.read(size)
            require(len(value) == size and raw.read(1) == b"\n", "Incomplete Git content")
            if kind == b"blob":
                result[oid] = value
    require(not raw.read(1), "Unexpected Git data")
    return result


def key(old, new):
    require((old or new) and all(p is None or pack.valid_path(p) for p in (old, new)),
            "Expected a relative source path")
    return dict(key=new or old, oldPath=old, newPath=new)


def object_id(buf, width):
    # Protocol interoperability only. The draft itself always uses SHA-256.
    h = hashlib.new("sha256" if width == 64 else "sha1", usedforsecurity=False)
    h.update(f"blob {len(buf)}\0".encode("ascii"))
    h.update(buf)
    return h.hexdigest()


def revisions(root, commits):
    """One raw inventory and one bulk read, independent of the current checkout."""
    check_ids(commits)
    fields = iter(git(root, "diff-tree", "--raw", "-r", "-z", "--no-abbrev", "--no-commit-id",
                      "--no-ext-diff", "--no-textconv", "--ignore-submodules=none",
                      "--find-renames", *commits, "--").split(b"\0"))
    items, refs = [], {}
    for raw in fields:
        if not raw:
            break
        a, b, left, right, status = raw.decode("ascii").split()
        mode = (a.removeprefix(":"), b)
        require(all(m in {"000000", "100644", "100755"} for m in mode)
                and status[0] in "ADMR", "Use a staged inventory for special Git entries")
        first = next(fields, b"").decode()
        old = None if status == "A" else first
        new = None if status == "D" else next(fields, b"").decode() if status.startswith("R") else first
        item = key(old, new)
        require(not any(pack.sensitive(p) for p in (old, new) if p),
                "Review potentially sensitive paths before collecting Git contents")
        items.append(item)
        for side, path, oid in (("before", old, left), ("after", new, right)):
            if path is not None:
                refs[item["key"], side] = oid
    require(len({f["key"] for f in items}) == len(items), "Use distinct staged keys for conflicting paths")
    # Reuse matching bytes only after verifying the repository's own blob ID.
    # Path hints are re-read and compared against SHA-256 immediately before publish.
    checkout = PrivateDirectory(root)
    content, observed = {}, {}
    for item in items:
        # A modified rename may have either version, both, or neither on disk.
        for p in dict.fromkeys((item["newPath"], item["oldPath"])):
            if not pack.path_source(p):
                continue
            try:
                buf = checkout.read(p, limit=pack.MAX_PATH_BYTES)
            except (OSError, ValueError):
                continue
            for side in ("after", "before"):
                oid = refs.get((item["key"], side))
                if not oid:
                    continue
                if object_id(buf, len(oid)) == oid:
                    observed[p] = content[oid] = buf
                    break
    missing = dict.fromkeys(oid for oid in refs.values() if oid not in content)
    content.update(blobs(root, missing, commits))
    data = pack.LocalData(observed)
    data.update((k, content[v]) for k, v in refs.items())
    return items, data


def inventory(rows):
    require(isinstance(rows, list) and rows, "List all changed relative paths")
    items = []
    for row in rows:
        if isinstance(row, str):
            item = key(row, row)
        else:
            check_fields(row, "oldPath newPath")
            item = key(row.get("oldPath"), row.get("newPath"))
        items.append(item)
    for field in ("key", "oldPath", "newPath"):
        names = [f[field] for f in items if f[field] is not None]
        require(len(set(names)) == len(names), "Duplicate path or ambiguous key. Use a staged inventory")
    return items


def git_base(root, commit, names):
    check_ids([commit])
    refs = {}
    # Bound argv even for long paths. --literal-pathspecs disables path magic.
    names = sorted(names)
    for start in range(0, len(names), 96):
        paths = names[start:start + 96]
        raw = git(root, "ls-tree", "--full-tree", "-z", commit, "--", *paths)
        for row in raw.split(b"\0"):
            if row:
                head, name = row.split(b"\t", 1)
                mode, kind, oid = head.decode("ascii").split()
                path = name.decode()
                if kind == "tree" and mode == "040000" and path in paths:
                    continue
                require(path in paths and kind == "blob" and mode in ("100644", "100755"),
                        "Use a staged source for links and special entries")
                refs[path] = oid
    payloads = blobs(root, dict.fromkeys(refs.values()), [commit])
    return {p: payloads[h] for p, h in refs.items()}


def read_paths(root, paths):
    source = PrivateDirectory(root)
    result = {}
    for p in paths:
        try:
            buf = source.read(p, allow_nonfile=True)
            if buf is not None:
                result[p] = buf
        except FileNotFoundError:
            continue
    return result


def working(root, items, *, before_dir=None, base=None):
    """The host supplies the exact changed paths, including adds and deletions."""
    old = {f["oldPath"] for f in items} - {None}
    new = {f["newPath"] for f in items} - {None}
    names = old | new
    # Directories on common macOS volumes alias case and canonical Unicode variants.
    require(len({unicodedata.normalize("NFD", path).casefold() for path in names}) == len(names),
            "Ambiguous file spellings. Use fixed commits or supply a staged inventory")
    require(all(pack.path_source(path) for path in names), "Stage hidden, excluded or sensitive files separately")
    left = git_base(root, base, names) if base is not None else read_paths(before_dir, names)
    right = read_paths(root, names)
    require(left.keys() == old and right.keys() == new,
            "The inventory and the two source trees disagree")
    data = pack.LocalData(right)
    for item in items:
        for field, side, content in (("oldPath", "before", left), ("newPath", "after", right)):
            if item[field] is not None:
                data[item["key"], side] = content[item[field]]
    return data


def select_files(choices, files):
    """Only a literal trailing slash expands. Never walk the project or interpret globs."""
    require(isinstance(choices, list) and choices, "List each feature's affected paths")
    available = {f["key"] for f in files}
    result = []
    for p in choices:
        require(isinstance(p, str) and p, "Use explicit paths or directory prefixes")
        if p.endswith("/"):
            require(pack.valid_path(p[:-1]), "Invalid path prefix")
            found = [f["key"] for f in files if f["key"].startswith(p)]
            require(found, "Directory does not match the inventory")
            result.extend(found)
        else:
            require(p in available, "Unknown file in feature")
            result.append(p)
    require(len(set(result)) == len(result), "Overlapping paths within a feature")
    return result


def simple_plan(features, files):
    require(isinstance(features, list) and features, "Expected a feature list")
    groups = []
    for i, f in enumerate(features, 1):
        check_fields(f, "title summary files checks importance scope reason sharedReasons",
                     "title summary files")
        require(isinstance(f.get("checks", []), list), "Expected a list of checkpoints")
        focus = []
        for n, question in enumerate(f.get("checks", []), 1):
            check_fields(question, "path question side line rationale symbol related", "path question")
            q = dict(question, id=f"q{n}")
            q["fileId"] = q.pop("path")
            if "related" in q:
                q["relatedFileIds"] = q.pop("related")
            focus.append(q)
        m = dict(id=f"g{i}", title=f["title"], purpose=f["summary"], fileIds=select_files(f["files"], files),
                 feature={"title": f["title"], "summary": f["summary"]},
                 importance=f.get("importance", "medium"), scope=f.get("scope", ""),
                 reason=f.get("reason", ""), sharedReasons=f.get("sharedReasons", {}), focus=focus)
        if (not pack.substance(m["scope"]) or not pack.substance(m["reason"]) or not focus
                or any(q.get("line") is None or not pack.substance(q.get("rationale", "")) for q in focus)):
            m["pending"] = True
        groups.append(m)
    return dict(revision=1, modules=groups)


def prepare(stage, output, *, commits=None, before_dir=None, base=None):
    # Roots, commits and output are explicit command arguments only.
    output = pack.boundary(output)
    require(output.parent.name == ".prouse" and pack.valid_path(output.name)
            and not output.name.startswith(".")
            and sum(p.casefold() == ".prouse" for p in output.parts) == 1,
            "Use .prouse/<visible-draft-name> directly below the project")
    require(not os.path.lexists(output), "Choose a fresh output directory")
    root = pack.boundary(output.parent.parent)
    pack.check_project(root)
    require(sum(x is not None for x in (commits, base, before_dir)) == 1, "Select one comparison")
    spec = json.loads(PrivateDirectory(stage.parent).read(stage.name, limit=pack.MAX_MANIFEST))
    check_fields(spec, "title sourceLabel beforeLabel afterLabel files features plan context decision", "title")
    require(sum(k in spec for k in ("features", "plan", "context")) == 1,
            "Choose features, a full plan or grouping evidence")
    require("decision" not in spec or "context" in spec, "Keep user decisions with grouping evidence")
    spec.setdefault("sourceLabel", "本地改动")
    if commits is not None:
        require(len(commits) == 2, "Expected two commits")
        items, data = revisions(root, commits)
        if "files" in spec:
            listed = inventory(spec["files"])
            require({i["key"]: i for i in listed} == {i["key"]: i for i in items},
                    "The complete commit range does not match the supplied inventory")
        spec.setdefault("beforeLabel", commits[0])
        spec.setdefault("afterLabel", commits[1])
    else:
        items = inventory(spec.get("files"))
        if base is not None:
            spec.setdefault("beforeLabel", base)
        require(spec.get("beforeLabel"), "Identify the comparison baseline")
        spec.setdefault("afterLabel", "工作区")
        data = working(root, items, before_dir=before_dir, base=base)
    require(items, "No changes in this range")
    simplified = "features" in spec
    if simplified:
        spec["plan"] = simple_plan(spec.pop("features"), items)
    if "plan" in spec:
        # A shared file needs its own checkpoint per owner. A related file
        # mention is not an anchor. Preserve explicit plans exactly as supplied.
        groups = spec["plan"]["modules"]
        owners = Counter(k for g in groups for k in g["fileIds"])
        for g in groups:
            anchored = {q["fileId"] for q in g.get("focus", []) if q.get("line") is not None}
            if any(owners[k] > 1 and k not in anchored for k in g["fileIds"]):
                require(simplified or g.get("pending"), "Mark missing shared file locations pending")
                if simplified:
                    g["pending"] = True
    spec["files"] = items
    return spec, data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("output", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--commits", nargs=2, metavar=("BASE", "HEAD"))
    mode.add_argument("--worktree", metavar="BASE", dest="base")
    mode.add_argument("--before-dir", type=Path)
    parser.add_argument("--answer", help="Relative reply in the private input folder, for context only")
    args = parser.parse_args()
    require(args.answer is None or pack.valid_path(args.answer), "Supply a relative answer filename")
    args.output = pack.boundary(args.output)
    spec, data = prepare(args.input, args.output, commits=args.commits, base=args.base,
                         before_dir=args.before_dir)
    if "context" in spec:
        import group

        reply = (lambda _: json.loads(pack.local(args.input.parent, args.answer))) if args.answer is not None else None
        result = group.run(args.input, args.output, respond=reply, supplied_answer=reply is not None,
                           prepared=(spec, data))
        if not result["published"]:
            print(json.dumps(result, ensure_ascii=False))
            return 2
        manifest = result["manifest"]
    else:
        require(args.answer is None, "Only unresolved grouping evidence accepts an answer")
        manifest = pack.build(spec, data, args.output)
    basis = args.output / "basis.bin"
    print(json.dumps(dict(snapshotId=manifest["snapshotId"], files=len(manifest["files"]),
                          groups=len(manifest["plan"]["modules"]), pendingGroups=pack.pending_count(manifest),
                          transport="portable" if (args.output / "blobs").is_dir() else "workspace",
                          manifestBytes=(args.output / "manifest.json").stat().st_size,
                          basisBytes=basis.stat().st_size if basis.exists() else 0), ensure_ascii=False))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, TypeError, OSError, KeyError, AttributeError, subprocess.TimeoutExpired) as exc:
        msg = str(exc) if type(exc) is ValueError else type(exc).__name__
        raise SystemExit("Local draft rejected: " + msg) from None
