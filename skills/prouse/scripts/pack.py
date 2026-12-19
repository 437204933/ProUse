"""Deterministic local handoff for ProUse. Python 3.10+, stdlib only."""

import argparse
import hashlib
import json
import os
import re
import stat
import tempfile
import unicodedata
from copy import deepcopy
from pathlib import Path

DIGEST = re.compile("[a-f0-9]{64}")
ID = re.compile("[a-zA-Z0-9_.-]{1,128}")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def encode(data):
    return json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def identifier(parts):
    return sha(encode(parts))


def valid_path(p):
    return (
        isinstance(p, str)
        and p
        and not p.startswith(("/", "~"))
        and not any(t in ("", ".", "..") for t in p.split("/"))
        and not re.search(r"[\\:\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]", p)
    )


def boundary(path):
    """Validate a host-chosen directory before reading or publishing under it.

    The host uses a private, quiescent directory. On macOS the system aliases
    /var and /tmp point to their exact counterparts beneath /private.
    """
    path = Path(path)
    require(".." not in path.parts, "No parent traversal in host paths")
    path = path.absolute()
    anchor = Path(path.anchor)
    for i, part in enumerate(path.parts[1:]):
        anchor = anchor / part
        if anchor.is_symlink():
            system = i == 0 and part in ("tmp", "var") and os.uname().sysname == "Darwin"
            require(system, "Symlink in host directory")
            anchor = anchor.resolve(strict=True)
            require(anchor == Path("/private") / part, "Unexpected temporary directory alias")
    return anchor


class PrivateDirectory:
    """One host-selected, quiescent directory. No content or file decisions are cached."""

    def __init__(self, root):
        self.root = os.fspath(boundary(root))
        self.identity = os.lstat(self.root)
        require(stat.S_ISDIR(self.identity.st_mode), "Expected a directory")

    @staticmethod
    def version(item):
        return item.st_dev, item.st_ino, item.st_size, item.st_mtime_ns, item.st_ctime_ns

    def open_relative(self, parts, flags):
        # On platforms without macOS O_NOFOLLOW_ANY, resolve each component
        # relative to a pinned parent, with no symlinks at any level.
        parent_flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
        host = Path(self.root)
        parent = os.open(host.anchor, parent_flags)
        try:
            for part in host.parts[1:]:
                child = os.open(part, parent_flags, dir_fd=parent)
                os.close(parent)
                parent = child
            require(os.path.samestat(os.fstat(parent), self.identity), "Input directory changed")
            for part in parts[:-1]:
                child = os.open(part, parent_flags, dir_fd=parent)
                os.close(parent)
                parent = child
            return os.open(parts[-1], flags, mode=0o600, dir_fd=parent)
        finally:
            os.close(parent)

    def read(self, name):
        require(valid_path(name), "Expected a safe relative path")
        parts = name.split("/")
        full = self.root
        parents = []
        for part in parts[:-1]:
            full = os.path.join(full, part)
            info = os.lstat(full)
            require(stat.S_ISDIR(info.st_mode), "Expected an ordinary subdirectory")
            parents.append((full, info))
        full = os.path.join(full, parts[-1])
        expected = os.lstat(full)
        require(stat.S_ISREG(expected.st_mode), "Expected a regular file")
        flags = os.O_RDONLY | os.O_NONBLOCK
        # Darwin treats O_NOFOLLOW_ANY and O_NOFOLLOW as mutually exclusive.
        no_links = getattr(os, "O_NOFOLLOW_ANY", 0)
        fd = os.open(full, flags | no_links) if no_links else self.open_relative(parts, flags | os.O_NOFOLLOW)
        try:
            observed = os.fstat(fd)
            require(
                stat.S_ISREG(observed.st_mode) and self.version(expected) == self.version(observed),
                "Input changed while opening",
            )
            require(os.path.samestat(self.identity, os.lstat(self.root)), "Input directory changed")
            with os.fdopen(fd, "rb", closefd=False) as source:
                data = source.read()
            end = os.fstat(fd)
            require(os.path.samestat(self.identity, os.lstat(self.root)), "Input directory changed")
            for parent, info in parents:
                require(os.path.samestat(info, os.lstat(parent)), "Input subdirectory changed")
            require(
                len(data) == observed.st_size
                and self.version(observed) == self.version(end) == self.version(os.lstat(full)),
                "Input changed while reading",
            )
            return data
        finally:
            os.close(fd)


def local(root, name):
    return PrivateDirectory(root).read(name)


def line_count(buf):
    try:
        if b"\0" in buf:
            return None
        buf.decode("utf8")
    except UnicodeDecodeError:
        return None
    return buf.count(b"\n") + int(bool(buf) and not buf.endswith(b"\n"))


def entry(old, new, before, after):
    require(old or new, "Both sides missing")
    for name, ref in ((old, before), (new, after)):
        require(
            (name is None and ref is None)
            or (valid_path(name) and isinstance(ref, str) and DIGEST.fullmatch(ref)),
            "Inconsistent path and content",
        )
    kind = "added" if old is None else "deleted" if new is None else "renamed" if old != new else "modified"
    return dict(
        id="f-" + identifier([old, new, kind, before, after]),
        oldPath=old,
        newPath=new,
        kind=kind,
        beforeRef=before,
        afterRef=after,
    )


def snapshot_id(manifest):
    return "s-" + identifier(
        [manifest["beforeLabel"], manifest["afterLabel"], sorted(f["id"] for f in manifest["files"])]
    )


def check_fields(obj, allowed, required=""):
    require(
        isinstance(obj, dict) and set(obj) <= set(allowed.split()) and set(required.split()) <= set(obj),
        "Unsupported or missing fields in local package",
    )


def unique_id(record, ids):
    key = record["id"]
    require(
        isinstance(key, str) and ID.fullmatch(key) and key not in (".", "..") and key not in ids,
        "Duplicate or invalid ID",
    )
    ids.add(key)


def strings(obj, fields):
    for key in fields.split():
        require(isinstance(obj.get(key, ""), str), "Expected text for " + key)


def display_name(s):
    return unicodedata.normalize("NFKC", s).strip().casefold()


# isprintable handles controls, separators and format characters. Exclude
# invisible fillers and default-ignorable nonspacing marks as well, without
# banning ordinary accents or combining marks used by natural languages.
INVISIBLE = re.compile(
    r"[\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2800\u3164\ufe00-\ufe0f\uffa0\U000e0100-\U000e01ef]"
)


def printable_line(s):
    return s.isprintable() and not INVISIBLE.search(s)


def feature(group, outcomes, *, complete=True):
    """One explicit user outcome may cover several independently anchored behaviors."""
    title = group["title"]
    require(printable_line(title), "Use a visible, single-line module title")
    if complete:
        require(title == title.strip() and len(title) <= 64 and substance(title),
                "Use a short module title with letters or digits, without surrounding whitespace")
    if "feature" not in group:
        name = display_name(group["title"])
        require(outcomes.setdefault(name, None) is None, "An explicit feature hides a different module title")
        return None
    value = group["feature"]
    check_fields(value, "title summary", "title summary")
    for key, bound in (("title", 64), ("summary", 160)):
        s = value[key]
        require(isinstance(s, str) and 0 < len(s) <= bound and s == s.strip()
                and substance(s) and printable_line(s),
                "Use a short, single-line feature " + key)
    name = display_name(value["title"])
    require(outcomes.setdefault(name, value) is not None, "An explicit feature hides a different module title")
    require(outcomes[name] == value, "Use consistent spelling and summary per feature")
    return value


def gaps(plan):
    """Track each missing guide field separately so a revision cannot trade one gap for another."""
    missing = set()
    reasons = {}
    for group in plan["modules"]:
        mid = group["id"]
        pending = group.get("pending", False)
        for field in ("purpose", "scope", "reason"):
            if not substance(group.get(field, "")) and not pending:
                missing.add((mid, field))
        questions = group.get("focus", [])
        if not questions and not pending:
            missing.add((mid, "focus"))
        for q in questions:
            if q.get("line") is None and not pending:
                missing.add((mid, "anchor", q["id"]))
        for fid in group["fileIds"]:
            why = substance(group.get("sharedReasons", {}).get(fid, ""))
            reasons.setdefault(fid, []).append((mid, why))
    for fid, links in reasons.items():
        if len(links) < 2:
            continue
        by_reason = {}
        for mid, why in links:
            if not why:
                missing.add((mid, "reason", fid))
            else:
                by_reason.setdefault(why, []).append(mid)
        for why, owners in by_reason.items():
            if len(owners) > 1:
                for mid in owners:
                    missing.add((mid, "duplicate", fid, why))
    return missing


def validate(manifest, lengths, *, complete=True):
    fields = "schemaVersion snapshotId title sourceLabel beforeLabel afterLabel files plan"
    check_fields(manifest, fields, fields)
    strings(manifest, "title sourceLabel beforeLabel afterLabel")
    require(
        type(manifest["schemaVersion"]) is int
        and manifest["schemaVersion"] == 1
        and manifest["title"].strip()
        and manifest["files"],
        "Missing title, unsupported version or empty change",
    )
    files, paths = {}, [set(), set()]
    for item in manifest["files"]:
        expected = entry(item["oldPath"], item["newPath"], item["beforeRef"], item["afterRef"])
        fid = item["id"]
        require(item == expected and fid not in files, "File ID, kind or content fingerprint mismatch")
        for i, path in enumerate([item["oldPath"], item["newPath"]]):
            if path is not None:
                require(path not in paths[i], "Duplicate file path")
                paths[i].add(path)
        files[fid] = [lengths[r] for r in (item["beforeRef"], item["afterRef"]) if r is not None]
    require(manifest["snapshotId"] == snapshot_id(manifest), "Snapshot mismatch")
    by_id = {f["id"]: f for f in manifest["files"]}
    plan = manifest["plan"]
    check_fields(plan, "revision parentRevision sources modules openQuestions preferFlat", "revision modules")
    for rev in [plan["revision"], plan.get("parentRevision")]:
        require(rev is None or type(rev) is int and 0 <= rev < 2**63, "Invalid revision")
    require(
        plan["revision"] is not None and isinstance(plan.get("preferFlat", False), bool),
        "Invalid mode or revision",
    )
    require(
        isinstance(plan["modules"], list)
        and isinstance(plan.get("sources", []), list)
        and isinstance(plan.get("openQuestions", []), list)
        and all(isinstance(q, str) for q in plan.get("openQuestions", [])),
        "Invalid plan",
    )
    source_ids, group_ids, titles, coverage = set(), set(), set(), set()
    outcomes = {}
    for src in plan.get("sources", []):
        check_fields(src, "id label locator status", "id label status")
        strings(src, "label locator status")
        unique_id(src, source_ids)
    for group in plan["modules"]:
        check_fields(
            group,
            "id title purpose scope importance reason fileIds focus sourceIds sharedReasons pending feature",
            "id title importance fileIds",
        )
        unique_id(group, group_ids)
        strings(group, "title purpose scope reason importance")
        feature(group, outcomes, complete=complete)
        title = display_name(group["title"])
        members = group["fileIds"]
        require(
            isinstance(members, list) and len(set(members)) == len(members) and set(members) <= files.keys(),
            "Unknown or repeated file reference",
        )
        if complete:
            require(
                title and title not in titles and members,
                "Title, importance or membership incomplete",
            )
        require(
            group["importance"] in ("high", "medium", "low") or (not complete and group["importance"] == ""),
            "Invalid importance",
        )
        titles.add(title)
        coverage.update(members)
        require(
            isinstance(group.get("pending", False), bool)
            and isinstance(group.get("focus", []), list)
            and isinstance(group.get("sourceIds", []), list)
            and set(group.get("sourceIds", [])) <= source_ids,
            "Invalid source or focus",
        )
        reasons = group.get("sharedReasons", {})
        require(
            isinstance(reasons, dict)
            and reasons.keys() <= set(members)
            and all(isinstance(v, str) for v in reasons.values()),
            "Invalid shared reason",
        )
        used = set()
        for hint in group.get("focus", []):
            check_fields(hint, "id fileId question rationale side line symbol relatedFileIds", "id fileId question")
            unique_id(hint, used)
            strings(hint, "question rationale")
            fid = hint["fileId"]
            require(fid in members and hint["question"].strip(), "Focus outside its owning module")
            related = hint.get("relatedFileIds", [])
            require(isinstance(related, list) and all(isinstance(k, str) and k in members for k in related)
                    and fid not in related and len(set(related)) == len(related),
                    "Related files must be distinct members of the same module")
            require(hint.get("symbol") is None or isinstance(hint["symbol"], str), "Invalid symbol")
            if hint.get("line") is None and hint.get("side") is None:
                require(not hint.get("symbol"), "A symbol needs a valid original location")
                require(
                    not complete or group.get("pending"),
                    "An unlocated question must be marked pending on its module",
                )
                continue
            side = hint.get("side")
            require(side in ("before", "after"), "Use an original side for focus")
            ref = by_id[fid][side + "Ref"]
            require(
                None not in files[fid]
                and ref is not None
                and type(hint["line"]) is int
                and 1 <= hint["line"] <= lengths[ref],
                "Focus outside original line range",
            )
    if complete and not plan.get("preferFlat"):
        require(coverage == files.keys(), f"Unclassified files: {len(files.keys() - coverage)}")
        require(not gaps(plan), "Explain shared files separately and mark incomplete guidance pending")
    if complete and plan.get("preferFlat"):
        require(not plan["modules"], "A flat draft must contain a unique file list only")
    return manifest


def check(path, *, complete=True):
    source = PrivateDirectory(path)
    manifest = json.loads(source.read("manifest.json"))
    lengths = {}
    for item in manifest["files"]:
        for side in ("beforeRef", "afterRef"):
            ref = item[side]
            if ref is not None and ref not in lengths:
                require(isinstance(ref, str) and DIGEST.fullmatch(ref), "Invalid content reference")
                buf = source.read("blobs/" + ref)
                require(sha(buf) == ref, "Content hash mismatch")
                lengths[ref] = line_count(buf)
    return validate(manifest, lengths, complete=complete)


def workspace_output(destination):
    """Only the host-chosen output path can opt in. Never read a root from a manifest."""
    container = destination.parent
    root = container.parent
    # Deny these directories (including macOS system aliases) before mkdir.
    system = Path(destination.anchor)
    var = system / "var"
    blocked = (system, Path.home(), system / "tmp", var, var / "tmp", Path(tempfile.gettempdir()))
    require(destination.is_absolute() and root.is_dir()
            and not any(p.is_dir() and root.samefile(p) for p in blocked),
            "Choose an absolute output path in an existing project directory")
    require(valid_path(destination.name) and not destination.name.startswith("."),
            "Choose a visible draft name")
    container.mkdir(mode=0o700, exist_ok=True)
    folder = PrivateDirectory(container)
    require(folder.identity.st_uid == os.getuid() and not folder.identity.st_mode & 0o077,
            "Use a private .prouse directory (0700), or store outside the workspace")
    ignore = container / ".gitignore"
    if not os.path.lexists(ignore):
        fd = folder.open_relative([".gitignore"], os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW)
        with os.fdopen(fd, "wb") as out:
            out.write(b"*\n")
    require(folder.read(".gitignore") in (b"*", b"*\n", b"*\r\n"),
            "Unexpected .prouse/.gitignore. Use a new private output outside this workspace")


def revision_check(checked, previous):
    if previous is not None:
        after = gaps(checked["plan"])
        require(not (after - gaps(previous)), "Revision introduced new guidance gaps")
        for old, new in zip(previous["modules"], checked["plan"]["modules"], strict=True):
            if old.get("pending") and not new.get("pending"):
                require(not any(gap[0] == new["id"] for gap in after), "Still missing shared guidance")
                shared = {
                    f for f in new["fileIds"] if sum(f in m["fileIds"] for m in previous["modules"]) > 1
                }
                require(
                    shared <= {q["fileId"] for q in new.get("focus", []) if q.get("line")},
                    "Keep pending while a shared location is unresolved",
                )


def verify_copy(package, encoded, content):
    """Compare every byte with the prevalidated inputs before the atomic publish."""
    source = PrivateDirectory(package)
    require(source.read("manifest.json") == encoded, "Manifest changed while writing")
    for h, data in content.items():
        require(source.read("blobs/" + h) == data, "Content changed while writing")


def publish(header, files, plan, content, destination, *, previous=None):
    destination = Path(destination)
    boundary(destination)
    require(not destination.exists() and not destination.is_symlink(), "Choose a fresh output directory")
    manifest = {k: header[k] for k in ("title", "sourceLabel", "beforeLabel", "afterLabel")}
    manifest.update(schemaVersion=1, files=files, plan=plan)
    manifest["snapshotId"] = snapshot_id(manifest)
    # Preserve editable drafts, but never present the last unresolved
    # group as repaired while the complete package would still fail.
    final_repair = (
        previous is not None
        and any(g.get("pending") for g in previous["modules"])
        and not any(g.get("pending") for g in plan["modules"])
    )
    complete = previous is None or final_repair
    # Validate the serialized representation and every reference before creating
    # either kind of output directory. Byte-for-byte readback below deliberately
    # avoids hashing, decoding and validating the same inputs a second time.
    encoded = encode(manifest)
    lengths = {}
    for key, blob in content.items():
        require(DIGEST.fullmatch(key) and sha(blob) == key, "Changed source content")
        lengths[key] = line_count(blob)
    checked = validate(json.loads(encoded), lengths, complete=complete)
    revision_check(checked, previous)
    workspace_depth = sum(p.casefold() == ".prouse" for p in destination.absolute().parts)
    if workspace_depth:
        require(workspace_depth == 1 and destination.parent.name == ".prouse",
                "Use .prouse/<draft-name> directly below the workspace")
        workspace_output(destination)
    else:
        destination.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    published_parent = boundary(destination.parent)
    publish_identity = os.lstat(published_parent)
    require(stat.S_ISDIR(publish_identity.st_mode), "Expected output directory")
    with tempfile.TemporaryDirectory(prefix=".reader-", dir=destination.parent) as temp:
        package = Path(temp) / "package"
        (package / "blobs").mkdir(mode=0o700, parents=True)
        package.chmod(0o700)
        for h, data in content.items():
            (package / "blobs" / h).write_bytes(data)
        (package / "manifest.json").write_bytes(encoded)
        verify_copy(package, encoded, content)
        current = boundary(destination.parent)
        require(
            current == published_parent and os.path.samestat(publish_identity, os.lstat(current)),
            "Output parent changed",
        )
        require(not destination.exists() and not destination.is_symlink(), "Output appeared during packing")
        os.rename(package, destination)
    return checked


def build(spec, data, destination):
    index, files, content = {}, [], {}
    for item in spec["files"]:
        key = item["key"]
        require(key and key not in index, "Duplicate staged key")
        refs = []
        for side in ("before", "after"):
            blob = data.get((key, side))
            refs.append(None if blob is None else sha(blob))
            if blob is not None:
                content[refs[-1]] = blob
        record = entry(item.get("oldPath"), item.get("newPath"), *refs)
        files.append(record)
        index[key] = record["id"]
    plan = deepcopy(spec["plan"])
    for group in plan["modules"]:
        group["fileIds"] = [index[f] for f in group["fileIds"]]
        group["sharedReasons"] = {index[f]: why for f, why in group.get("sharedReasons", {}).items()}
        for hint in group.get("focus", []):
            hint["fileId"] = index[hint["fileId"]]
            if "relatedFileIds" in hint:
                require(isinstance(hint["relatedFileIds"], list)
                        and all(isinstance(f, str) and f in index for f in hint["relatedFileIds"]),
                        "Expected related file keys from the input")
                hint["relatedFileIds"] = [index[f] for f in hint["relatedFileIds"]]
    return publish(spec, files, plan, content, destination)


def read_stage(path):
    path = Path(path)
    source = PrivateDirectory(path.parent)
    spec = json.loads(source.read(path.name))
    keys = set()
    require(isinstance(spec.get("files"), list) and spec["files"], "No files")
    for item in spec["files"]:
        check_fields(item, "key oldPath newPath before after", "key")
        unique_id({"id": item["key"]}, keys)
        for side, name in (("before", "oldPath"), ("after", "newPath")):
            require((item.get(side) is None) == (item.get(name) is None), "Missing side or staged file")
    data = {
        (f["key"], s): source.read(f[s])
        for f in spec["files"]
        for s in ("before", "after")
        if f.get(s) is not None
    }
    return spec, data


def substance(value):
    """Ignore punctuation, case and spacing when detecting repeated evidence."""
    return "".join(c for c in unicodedata.normalize("NFKC", value).casefold() if c.isalnum())


def real_additions(old, new, shared):
    """Keys, whitespace, empty optional attributes and duplicated questions add no evidence."""
    fields = ("purpose", "scope", "reason")
    if any(not substance(old.get(f, "")) and substance(new.get(f, "")) for f in fields):
        return True
    if any(
        substance(new.get("sharedReasons", {}).get(f, ""))
        and not substance(old.get("sharedReasons", {}).get(f, ""))
        for f in shared
    ):
        return True
    prior = {q["id"]: q for q in old.get("focus", [])}
    previous = {(q["fileId"], substance(q["question"])) for q in prior.values()}
    for q in new.get("focus", []):
        if q.get("line") is None or not substance(q.get("rationale", "")):
            continue
        if q["id"] in prior:
            was = prior[q["id"]]
            if was.get("line") is None or not was.get("rationale", "").strip():
                return True
        elif substance(q["question"]) and (q["fileId"], substance(q["question"])) not in previous:
            return True
    return False


def revise(path, plan_path, destination):
    path, plan_path = Path(path), Path(plan_path)
    source = PrivateDirectory(path.parent)
    base = json.loads(source.read(path.name))
    plan = json.loads(local(plan_path.parent, plan_path.name))
    previous = base["plan"]
    require(
        plan.get("parentRevision") == previous["revision"] and plan["revision"] == previous["revision"] + 1,
        "Revision must extend the provided draft",
    )

    def choices(p):
        return [(m["id"], m["title"], m["fileIds"], m["importance"], m.get("feature")) for m in p["modules"]]

    require(
        choices(plan) == choices(previous)
        and plan.get("preferFlat", False) == previous.get("preferFlat", False),
        "Do not change the user's features, membership, order, titles, importance or mode",
    )
    for field in ("sources", "openQuestions"):
        require(
            plan.get(field, [])[: len(previous.get(field, []))] == previous.get(field, []),
            "Keep prior sources and questions",
        )
    content = {}
    for f in base["files"]:
        for ref in (f["beforeRef"], f["afterRef"]):
            if ref is not None and ref not in content:
                require(DIGEST.fullmatch(ref), "Invalid blob")
                content[ref] = source.read("blobs/" + ref)
    lengths = {key: line_count(b) for key, b in content.items()}
    validate(base, lengths, complete=False)
    metadata = set()
    for f in base["files"]:
        counts = [lengths[r] for r in (f["beforeRef"], f["afterRef"]) if r is not None]
        if None in counts or not any(counts):
            metadata.add(f["id"])
    prior_gaps = gaps(previous)
    for old, new in zip(previous["modules"], plan["modules"], strict=True):
        require(
            set(old.get("sourceIds", [])) <= set(new.get("sourceIds", [])), "Keep prior evidence references"
        )
        require(
            old.get("pending") or not new.get("pending"), "Cannot create new pending flags in a supplement"
        )
        extended = False
        for fid, value in old.get("sharedReasons", {}).items():
            if not value.strip():
                continue
            updated_reason = new.get("sharedReasons", {}).get(fid, "")
            if updated_reason == value:
                continue
            suffix = updated_reason[len(value) :]
            require(
                old.get("pending")
                and (
                    (old["id"], "duplicate", fid, substance(value)) in prior_gaps
                    or (old["id"], "reason", fid) in prior_gaps
                )
                and updated_reason.startswith(value)
                and substance(suffix)
                and substance(suffix) not in substance(value),
                "Keep existing reasons. Only append evidence to a duplicate or empty reason on a pending group",
            )
            extended = True
        if old.get("pending") and not new.get("pending"):
            feature(new, {}, complete=True)
            shared = {f for f in old["fileIds"] if sum(f in m["fileIds"] for m in previous["modules"]) > 1}
            require(
                all(substance(new.get(f, "")) for f in ("title", "importance", "purpose", "scope", "reason"))
                and new["fileIds"]
                and new.get("focus")
                and sum(
                    display_name(m["title"]) == display_name(new["title"]) for m in plan["modules"]
                )
                == 1
                and all(q.get("line") is not None for q in new["focus"])
                and (extended or real_additions(old, new, shared)),
                "Do not clear a pending flag without supplying the missing guidance",
            )
        for field in ("purpose", "scope", "reason"):
            if old.get(field, "").strip():
                addition = new.get(field, "")
                require(
                    addition == old[field]
                    or (
                        old.get("pending")
                        and not substance(old[field])
                        and addition.startswith(old[field])
                        and substance(addition)
                    ),
                    "Keep existing nonblank guidance. Pending punctuation placeholders can only be extended",
                )
        updated = {q["id"]: q for q in new.get("focus", [])}
        order = [q["id"] for q in old.get("focus", [])]
        require(list(updated)[: len(order)] == order, "Keep existing questions in order")
        for q in old.get("focus", []):
            newer = updated.get(q["id"], {})
            links = q.get("relatedFileIds", [])
            require(links == newer.get("relatedFileIds", []) or (old.get("pending") and not links),
                    "Only supply missing file links to a pending question")
            require(
                all(
                    newer.get(k) == v
                    for k, v in q.items()
                    if k != "relatedFileIds" and v is not None and (not isinstance(v, str) or v.strip())
                ),
                "Retain the user's questions and existing evidence",
            )
        distinct = {(q["fileId"], substance(q["question"])) for q in old.get("focus", [])}
        for q in new.get("focus", [])[len(order) :]:
            key = q["fileId"], substance(q["question"])
            require(key[1] and key not in distinct, "Only add distinct questions")
            distinct.add(key)
            require(
                (q.get("line") is not None or (new.get("pending") and q["fileId"] in metadata))
                and substance(q.get("rationale", "")),
                "New questions need evidence and an anchor, except pending metadata questions",
            )
    # Existing membership / name / importance gaps are frozen by choices().
    # The on-disk validation also compares each individual guidance gap.
    return publish(base, base["files"], plan, content, destination, previous=previous)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    cmd = parser.add_subparsers(dest="action", required=True)
    for name in ("build", "check", "revise"):
        item = cmd.add_parser(name)
        item.add_argument("input", type=Path)
        if name == "check":
            item.add_argument("--draft", action="store_true", help="Allow unfinished membership and guidance")
        if name == "revise":
            item.add_argument("plan", type=Path)
        if name != "check":
            item.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.action == "build":
        result = build(*read_stage(args.input), args.output)
    elif args.action == "check":
        result = check(args.input, complete=not args.draft)
    else:
        result = revise(args.input, args.plan, args.output)
    print(
        json.dumps(
            dict(
                snapshotId=result["snapshotId"],
                files=len(result["files"]),
                groups=len(result["plan"]["modules"]),
                manifest=str(getattr(args, "output", args.input) / "manifest.json"),
            )
        )
    )


if __name__ == "__main__":
    try:
        main()
    except (ValueError, TypeError, OSError, KeyError, AttributeError) as e:
        raise SystemExit(
            "Package rejected: " + (str(e) if type(e) is ValueError else type(e).__name__)
        ) from None
