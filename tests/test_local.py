"""All inputs, including Git history, are synthesized in temporary directories."""

import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/prouse/scripts"
sys.dont_write_bytecode = True
sys.path.insert(0, str(SCRIPTS))
import pack  # noqa: E402
import workspace as local  # noqa: E402


class PathDraft(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="prose-local-")
        self.addCleanup(tmp.cleanup)
        self.temp = Path(tmp.name).resolve()
        self.project = self.temp / "checkout"
        self.previous = self.temp / "previous"
        self.input = self.temp / "plan.json"
        self.out = self.project / ".prouse" / "demo"
        for folder in (self.project, self.previous):
            (folder / "src").mkdir(parents=True)
        self.name = "src/商品 search.ts"
        self.current = self.project / self.name
        self.current.write_bytes(b"show(rows)\r\n")
        (self.previous / self.name).write_bytes(b"show([])\n")
        self.spec = dict(title="商品列表", beforeLabel="baseline", files=[self.name], features=[
            dict(title="展示搜索结果", summary="搜索后展示命中的商品。", files=["src/"],
                 checks=[dict(path=self.name, side="after", question="是否展示结果？", line=1)])])
        self.write()

    def write(self):
        self.input.write_bytes(pack.encode(self.spec))

    def prepare(self):
        return local.prepare(self.input, self.out, before_dir=self.previous)

    def publish(self):
        m = pack.build(*self.prepare(), self.out)
        self.assertEqual(m, pack.check(self.out))
        return m

    def call(self, *argv):
        return subprocess.run([sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                               str(self.input), str(self.out), *argv], capture_output=True, check=False)

    def test_existing_case_variant_on_disk_is_not_a_destination_or_source(self):
        self.publish()
        renamed = self.project / ".ProUse"
        scratch = self.project / "renaming"
        self.out.parent.rename(scratch)
        scratch.rename(renamed)
        self.assertIn(".ProUse", os.listdir(self.project))
        with self.assertRaises((OSError, ValueError)):
            pack.check(self.out)
        other = self.project / ".prouse/other"
        with self.assertRaisesRegex(ValueError, "lowercase"):
            local.prepare(self.input, other, before_dir=self.previous)
        self.assertFalse(other.exists())

    def test_reader_defaults_and_full_file_ids_must_fit_before_publication(self):
        m = self.publish()
        visible_size = (self.out / "manifest.json").stat().st_size
        expanded = len(pack.encode(m))
        self.assertLess(visible_size, expanded)
        for maximum in (visible_size, expanded):
            with patch.object(pack, "MAX_MANIFEST", maximum):
                with self.assertRaisesRegex(ValueError, "Expanded manifest"):
                    pack.check(self.out)
                dest = self.out.with_name(str(maximum))
                with self.assertRaisesRegex(ValueError, "Expanded manifest"):
                    pack.build(*local.prepare(self.input, dest, before_dir=self.previous), dest)
                self.assertFalse(dest.exists())

    def test_shared_anchor_is_required_in_each_feature(self):
        other = "src/other.ts"
        (self.previous / other).write_text("before")
        (self.project / other).write_text("after")
        self.spec["files"].append(other)
        f = self.spec["features"][0]
        f.update(scope="显示", reason="列表", sharedReasons={self.name: "结果顺序"})
        f["checks"][0].update(path=other, rationale="可能漏掉结果")
        self.spec["features"].append(dict(title="布局", summary="窄屏保留结果文本。",
            scope="样式", reason="避免溢出", files=[self.name],
            sharedReasons={self.name: "查看布局规则"},
            checks=[dict(path=self.name, question="行高正确吗？", side="after", line=1,
                         rationale="窄屏可能遮挡")]))
        self.write()
        spec, data = self.prepare()
        self.assertEqual([g.get("pending", False) for g in spec["plan"]["modules"]], [True, False])
        self.assertEqual(pack.pending_count(pack.build(spec, data, self.out)), 1)
        self.spec.pop("features")
        self.spec["plan"] = spec["plan"]
        del self.spec["plan"]["modules"][0]["pending"]
        self.write()
        with self.assertRaisesRegex(ValueError, "shared"):
            self.out = self.out.with_name("unverified")
            self.prepare()

    def test_metadata_limits_cover_stage_answer_and_many_empty_groups(self):
        with patch.object(pack, "MAX_MANIFEST", 256):
            self.input.write_bytes(b" " * 300)
            with self.assertRaisesRegex(ValueError, "limit"):
                pack.local(self.input.parent, self.input.name)
            with self.assertRaisesRegex(ValueError, "limit"):
                pack.read_stage(self.input)
            with self.assertRaisesRegex(ValueError, "Expanded manifest"):
                pack.preflight([], {"modules": [{"fileIds": []}] * 4})

    def test_equivalent_paths_and_empty_answers_are_not_silently_accepted(self):
        for names in (["src/a", "src/A"], ["src/caf\u00e9", "src/cafe\u0301"]):
            with self.assertRaisesRegex(ValueError, "Ambiguous file spellings"):
                local.working(self.project, local.inventory(names), before_dir=self.previous)
        for path in (".ssh", ".git", ".prouse"):
            self.assertTrue(pack.sensitive(path))
        proc = self.call("--before-dir", self.previous, "--answer", "")
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn(b"relative answer", proc.stderr)
        self.assertFalse(self.out.exists())

    def test_directories_can_replace_files_in_either_direction(self):
        old = self.previous / "src/item"
        old.write_bytes(b"single")
        new = self.project / "src/item/row.ts"
        new.parent.mkdir()
        new.write_bytes(b"row")
        self.spec["files"].extend([dict(oldPath="src/item"), dict(newPath="src/item/row.ts")])
        self.write()
        first = self.publish()
        self.assertEqual([f["kind"] for f in first["files"]], ["modified", "deleted", "added"])
        self.project, self.previous = self.previous, self.project
        self.out = self.project / ".prouse/swap"
        self.spec["files"][1:] = [dict(newPath="src/item"), dict(oldPath="src/item/row.ts")]
        self.write()
        second = self.publish()
        self.assertEqual([f["kind"] for f in second["files"]], ["modified", "added", "deleted"])

    def test_absent_checkpoint_reason_remains_pending(self):
        self.spec["features"][0].update(scope="搜索", reason="检查结果")
        self.write()
        self.assertEqual(pack.pending_count(self.publish()), 1)

    def test_cannot_hide_an_incomplete_check_behind_another(self):
        self.spec["features"][0].update(scope="列表", reason="检查搜索结果")
        self.write()
        original = self.publish()
        m = original["plan"]["modules"][0]
        m.pop("pending")
        for reason in ("", "。"):
            m["focus"][0]["rationale"] = reason
            with self.assertRaisesRegex(ValueError, "incomplete guidance"):
                pack.validate(original, {k: 1 for k in (
                    original["files"][0]["beforeRef"], original["files"][0]["afterRef"])})
        answer = self.temp / "answer.json"
        plan = pack.check(self.out)["plan"]
        plan.update(revision=2, parentRevision=1)
        g = plan["modules"][0]
        g.pop("pending")
        g["focus"].append(dict(g["focus"][0], id="q2", question="重试后是否清除旧内容？",
                               rationale="重试可能残留旧结果"))
        answer.write_bytes(pack.encode(plan))
        dest = self.out.with_name("wrong")
        with self.assertRaises(ValueError):
            pack.revise(self.out / "manifest.json", answer, dest)
        self.assertFalse(dest.exists())

    def test_pending_punctuation_reason_can_be_extended_but_not_overwritten(self):
        feature = self.spec["features"][0]
        feature.update(scope="搜索", reason="检查结果")
        feature["checks"][0]["rationale"] = "。"
        self.write()
        plan = self.publish()["plan"]
        plan.update(revision=2, parentRevision=1)
        group = plan["modules"][0]
        del group["pending"]
        answer = self.temp / "answer.json"
        dest = self.out.with_name("done")
        for reason in ("旧结果可能被覆盖", "。…", "。旧结果可能被覆盖"):
            group["focus"][0]["rationale"] = reason
            answer.write_bytes(pack.encode(plan))
            if not reason.startswith("。旧"):
                with self.assertRaises(ValueError):
                    pack.revise(self.out / "manifest.json", answer, dest)
                self.assertFalse(dest.exists())
            else:
                revised = pack.revise(self.out / "manifest.json", answer, dest)
                self.assertEqual(pack.pending_count(revised), 0)
                self.assertEqual(pack.check(dest)["plan"], plan)

    def test_raw_limits_apply_before_parsing_a_renamed_wire_file(self):
        self.publish()
        src = self.out / "draft.json"
        src.write_bytes((self.out / "manifest.json").read_bytes())
        with patch.object(pack, "MAX_MANIFEST", src.stat().st_size - 1), \
             patch.object(pack.json, "loads", side_effect=AssertionError("parsed oversized draft")):
            with self.assertRaisesRegex(ValueError, "limit"):
                pack.revise(src, self.temp / "answer.json", self.out.with_name("revision"))

    def test_reference_budgets_apply_before_expansion_and_blob_reads(self):
        self.publish()
        path = self.out / "manifest.json"
        valid = json.loads(path.read_bytes())
        for kind in ("member", "related", "groups", "focus", "rows"):
            wire = copy.deepcopy(valid)
            group = wire["plan"]["modules"][0]
            if kind == "member":
                group["fileIds"] = ["0"] * 32
            elif kind == "related":
                group["focus"][0]["relatedFileIds"] = ["0"] * 32
            elif kind == "groups":
                wire["plan"]["modules"] *= 24
            elif kind == "focus":
                group["focus"] *= 48
            else:
                wire["files"] *= 12
            with self.subTest(kind=kind), patch.object(pack, "MAX_MANIFEST", 1800), \
                 patch.object(pack, "remap", side_effect=AssertionError("expanded first")), \
                 patch.object(pack.PrivateDirectory, "read", side_effect=AssertionError("read first")):
                with self.assertRaises(ValueError):
                    pack.expand(pack.PrivateDirectory(self.out), wire)

    def test_cli_relative_output_and_pending_summary(self):
        for pending in (1, 0):
            folder = f".prouse/draft-{pending}"
            if not pending:
                self.spec["features"][0].update(scope="商品搜索", reason="结果可能被覆盖")
                self.spec["features"][0]["checks"][0]["rationale"] = "过期数据可能出现"
                self.write()
            run = subprocess.run([sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                                  self.input, folder, "--before-dir", self.previous],
                                 cwd=self.project, capture_output=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            info = json.loads(run.stdout)
            self.assertEqual(info["transport"], "workspace")
            self.assertEqual(info["pendingGroups"], pending)
            check = subprocess.check_output([sys.executable, "-B", str(SCRIPTS / "pack.py"),
                                             "check", folder], cwd=self.project)
            self.assertEqual(json.loads(check)["pendingGroups"], pending)
            self.assertEqual(json.loads(check)["transport"], "workspace")

    def test_manifest_and_in_place_draft_can_each_receive_guidance(self):
        original = self.publish()
        plan = copy.deepcopy(original["plan"])
        plan.update(revision=2, parentRevision=1)
        m = plan["modules"][0]
        m.update(scope="商品列表", reason="防止旧内容覆盖")
        m["focus"][0]["rationale"] = "旧数据可能覆盖新结果"
        del m["pending"]
        (self.out / "draft.json").write_bytes(pack.encode(original))
        (self.out / "answer.json").write_bytes(pack.encode(plan))
        for file in ("manifest.json", "draft.json"):
            out = self.out.parent / ("revision-" + file.split(".")[0])
            run = subprocess.run([sys.executable, "-B", str(SCRIPTS / "pack.py"), "revise",
                                  file, "answer.json", out], cwd=self.out, capture_output=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertEqual(json.loads(run.stdout)["pendingGroups"], 0)
            self.assertEqual(json.loads(run.stdout)["transport"], "workspace")
            self.assertEqual(pack.check(out), dict(original, plan=plan))
            self.assertEqual(pack.check(self.out), original)

    def test_large_supplement_uses_verified_portable_package(self):
        for field in ("MAX_SEGMENT", "MAX_BASIS"):
            dest = self.out.parent / field
            with patch.object(pack, field, 4):
                m = pack.build(*self.prepare(), dest)
            self.assertTrue((dest / "blobs").is_dir())
            self.assertFalse((dest / "basis.bin").exists())
            self.assertEqual(pack.check(dest), m)

    def test_supplement_limits_and_trailing_bytes_checked_before_consuming(self):
        self.publish()
        for field in ("MAX_SEGMENT", "MAX_BASIS"):
            with patch.object(pack, field, 4), self.assertRaises(ValueError):
                pack.check(self.out)
        with (self.out / "basis.bin").open("r+b") as f:
            f.truncate(256 * 1024 * 1024 + 1)
        with self.assertRaises(ValueError):
            pack.check(self.out)

    def test_disallow_hidden_nested_outputs_before_reading_versions(self):
        for dest in [self.out.parent / ".partial", self.out / ".prouse/another"]:
            with patch.object(local, "revisions", side_effect=AssertionError("read too early")):
                with self.assertRaises(ValueError):
                    local.prepare(self.input, dest, commits=["0" * 40, "1" * 40])
            self.assertFalse(dest.exists())

    def test_directories_with_no_staging_or_per_file_blobs(self):
        spec, data = self.prepare()
        v1 = pack.build(spec, data, self.temp / "portable")
        v2 = self.publish()
        self.assertEqual(v1, v2)
        self.assertEqual(pack.unpack(self.temp / "portable"), pack.unpack(self.out))
        self.assertEqual((self.out / "basis.bin").read_bytes(), b"show([])\n")
        self.assertEqual(self.current.read_bytes(), b"show(rows)\r\n")
        self.assertEqual((self.out.parent / ".gitignore").read_bytes(), b"*\n")
        self.assertFalse((self.out / "blobs").exists())
        wire = json.loads((self.out / "manifest.json").read_bytes())
        self.assertEqual(wire["files"][0]["after"], [pack.sha(self.current.read_bytes()), None])
        self.assertNotIn(str(self.project), str(wire))
        self.assertEqual(wire["plan"]["modules"][0]["fileIds"], ["0"])
        self.assertNotIn("show(", str(wire))

    def test_lightweight_only_new_and_renamed(self):
        self.spec["files"] = [dict(oldPath=self.name, newPath="src/moved.ts"), dict(newPath="src/add")]
        self.spec["features"][0]["checks"][0].update(path="src/moved.ts", related=["src/add"])
        self.current.unlink()
        (self.project / "src/moved.ts").write_bytes((self.previous / self.name).read_bytes())
        (self.project / "src/add").write_bytes(b"")
        self.write()
        result = self.call("--before-dir", self.previous)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual({p.name for p in self.out.iterdir()}, {"manifest.json"})
        m = pack.check(self.out)
        self.assertEqual(m["plan"]["modules"][0]["focus"][0]["relatedFileIds"], [m["files"][1]["id"]])

    def test_unmatched_paths_are_preserved_and_shared_only_once(self):
        for f in ("a", "b"):
            (self.previous / "src" / f).write_bytes(b"\x00old")
            self.spec["files"].append(dict(oldPath="src/" + f))
        self.write()
        self.publish()
        self.assertEqual((self.out / "basis.bin").read_bytes(), b"show([])\n\x00old")
        full = pack.unpack(self.out)[1]
        self.assertEqual(len(full), 3)
        self.assertEqual(full[pack.sha(b"\x00old")], b"\x00old")

    def test_empty_old_blob_needs_a_zero_length_basis(self):
        (self.previous / self.name).write_bytes(b"")
        self.publish()
        self.assertEqual((self.out / "basis.bin").read_bytes(), b"")
        (self.out / "basis.bin").unlink()
        with self.assertRaises(OSError):
            pack.check(self.out)

    def test_existing_plan_and_binary_fallback(self):
        self.spec.pop("features")
        self.spec["plan"] = dict(revision=1, preferFlat=True, modules=[])
        self.current.write_bytes(b"\x00ab")
        self.write()
        self.assertTrue(self.publish()["plan"]["preferFlat"])
        self.assertEqual(self.current.read_bytes(), b"\x00ab")

    def test_mismatched_working_tree_aborts_before_publish(self):
        spec, data = self.prepare()
        self.current.write_bytes(b"unrelated()\n")
        with self.assertRaises(ValueError):
            pack.build(spec, data, self.out)
        self.assertFalse(self.out.exists())
        self.assertEqual({p.name for p in self.out.parent.iterdir()}, {".gitignore"})

    def test_check_rejects_changed_path_and_damaged_spans(self):
        self.publish()
        data = self.current.read_bytes()
        self.current.write_bytes(b"later")
        with self.assertRaises(ValueError):
            pack.check(self.out)
        self.current.write_bytes(data)
        f = self.out / "basis.bin"
        for corrupt in [b"show([])", b"show([1])", b"show([])\nextra"]:
            f.write_bytes(corrupt)
            with self.assertRaises(ValueError):
                pack.check(self.out)

    def test_no_manifest_or_output_root_can_redirect_checkout(self):
        self.spec["root"] = str(self.previous)
        self.write()
        with self.assertRaises(ValueError):
            self.prepare()
        del self.spec["root"]
        self.write()
        self.out = self.temp / "unexpected"
        with self.assertRaises(ValueError):
            self.prepare()
        self.assertFalse(self.out.exists())

    def test_undeclared_or_ambiguous_side_is_rejected(self):
        for record in ({"newPath": self.name}, {"oldPath": self.name}, {"newPath": "missing.ts"},
                       {"oldPath": self.name, "newPath": "elsewhere.ts"}, "../escape", ".git/config",
                       "src/.env", "/absolute", "src/key.pem", "target/test.ts"):
            self.spec["files"] = [record]
            self.write()
            with self.assertRaises(ValueError):
                self.prepare()

    def test_links_are_rejected_or_staged_from_explicit_bytes(self):
        spec, data = self.prepare()
        self.current.unlink()
        self.current.symlink_to(self.previous / self.name)
        with self.assertRaises((ValueError, OSError)):
            self.prepare()
        with self.assertRaises((ValueError, OSError)):
            pack.build(spec, data, self.out)
        # Portable staged data never substitutes a linked file's contents.
        result = pack.build(spec, dict(data), self.out)
        self.assertEqual(pack.check(self.out), result)
        self.assertIn(b"show(rows)", (self.out / "basis.bin").read_bytes())

    def test_invalid_wire_ordinal_ref_or_source_never_normalizes_silently(self):
        self.publish()
        f = self.out / "manifest.json"
        original = json.loads(f.read_bytes())
        for field, val in [("path", ".prouse/demo/manifest.json"), ("oldPath", "../outside"),
                           ("after", ["0"*64, None]), ("before", ["a", -1]), ("before", [None, False])]:
            wire = copy.deepcopy(original)
            wire["files"][0][field] = val
            f.write_bytes(pack.encode(wire))
            with self.assertRaises((OSError, ValueError)):
                pack.check(self.out)
        for key in ("00", ["100"], ["-1"], ["00"]):
            wire = copy.deepcopy(original)
            wire["plan"]["modules"][0]["fileIds"] = key
            f.write_bytes(pack.encode(wire))
            with self.assertRaises((ValueError, KeyError)):
                pack.check(self.out)

    def test_shared_reasons_and_checkpoints_survive_expansion(self):
        g = self.spec["features"][0]
        g["sharedReasons"] = {self.name: "展示结果时核查列表内容。"}
        self.spec["features"].append(dict(g, title="布局", summary="小屏上保持列表可见。",
                                          sharedReasons={self.name: "核查窄屏布局。"}))
        self.write()
        manifest = self.publish()
        k = manifest["files"][0]["id"]
        self.assertEqual([m["sharedReasons"][k] for m in manifest["plan"]["modules"]],
                         ["展示结果时核查列表内容。", "核查窄屏布局。"])

    def test_nonexistent_or_overlapping_prefixes_and_incomplete_assignment(self):
        for choices in ([], ["absent/"], ["src/", self.name], ["../"], ["src/*"], ["src"]):
            self.spec["features"][0]["files"] = choices
            self.write()
            with self.assertRaises(ValueError):
                self.prepare()
        self.spec["features"][0]["files"] = [self.name]
        self.spec["files"].append(dict(newPath="extra.ts"))
        (self.project / "extra.ts").write_text("x")
        self.write()
        with self.assertRaises(ValueError):
            self.publish()
        self.assertFalse(self.out.exists())

    def test_automatic_grouping_still_uses_evidence(self):
        self.spec.pop("features")
        self.spec["context"] = dict(sources=[dict(id="s", label="search", status="checked")], goals=[
            dict(id="show", title="展示搜索结果", when="输入后", result="看到商品", excludes="重试",
                 terms=["rows"], risk="列表空白", impact="behavior", sourceIds=["s"])])
        self.write()
        proc = self.call("--before-dir", self.previous)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(pack.check(self.out)["plan"]["modules"][0]["id"], "show")


class LocalGit(unittest.TestCase):
    def git(self, *args):
        return subprocess.check_output(
            ["/usr/bin/git", "-C", str(self.repo), "-c", "core.hooksPath=/dev/null", *args],
            env={"PATH": "/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
                 "GIT_AUTHOR_NAME": "Synthetic", "GIT_COMMITTER_NAME": "Synthetic",
                 "GIT_AUTHOR_EMAIL": "tests@invalid.invalid", "GIT_COMMITTER_EMAIL": "tests@invalid.invalid"},
            stderr=subprocess.DEVNULL).decode().strip()

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="prouse-commits-")
        self.addCleanup(t.cleanup)
        self.temp = Path(t.name).resolve()
        self.repo = self.temp / "repo"
        src = self.repo / "src"
        src.mkdir(parents=True)
        self.out = self.repo / ".prouse" / "commit"
        self.input = self.temp / "goal.json"
        self.git("init", "-q")
        self.live = src / "search.ts"
        self.live.write_bytes(b"old\n")
        (src / "原名.ts").write_bytes(b"stable\n")
        (src / "deleted.ts").write_bytes(b"deleted\n")
        self.git("add", "src")
        self.git("commit", "-qm", "baseline")
        self.a = self.git("rev-parse", "HEAD")
        self.live.write_bytes(b"new\n")
        (src / "原名.ts").rename(src / "new name.ts")
        (src / "deleted.ts").unlink()
        (src / "extra.ts").write_bytes(b"binary\0\n")
        self.git("add", "src")
        self.git("commit", "-qm", "update")
        self.b = self.git("rev-parse", "HEAD")
        self.paths = ["src/search.ts", dict(oldPath="src/原名.ts", newPath="src/new name.ts"),
                      dict(oldPath="src/deleted.ts"), dict(newPath="src/extra.ts")]
        self.spec = dict(title="测试", features=[dict(title="搜索", summary="展示结果", files=["src/"])])
        self.input.write_bytes(pack.encode(self.spec))

    def staged(self):
        return local.prepare(self.input, self.out, commits=[self.a, self.b])

    def test_commit_context_and_answer_preserve_manual_assignments(self):
        sources = [dict(id="s", label="功能概览", status="checked")]
        goals = [dict(id=k, title=name, when="输入后", result="看到商品", excludes="重试",
                      terms=[k], risk="列表空白", impact="behavior", sourceIds=["s"])
                 for k, name in (("show", "展示结果"), ("load", "加载结果"))]
        ctx = dict(sources=sources, goals=goals,
                   claims=[dict(sourceId="s", relation=r) for r in ("combine", "separate")])
        placed = {"src/search.ts": ["load"]}
        self.input.write_bytes(pack.encode(dict(title="搜索", context=ctx, decision=dict(placements=placed))))
        cmd = [sys.executable, "-B", str(SCRIPTS / "workspace.py"), self.input, self.out,
               "--commits", self.a, self.b]
        first = subprocess.run(cmd, capture_output=True)
        self.assertEqual(first.returncode, 2, first.stderr)
        reply = json.loads(first.stdout)
        self.assertFalse(reply["published"])
        self.assertTrue(reply["questions"])
        self.assertEqual(reply["decision"]["placements"], placed)
        self.assertFalse(self.out.exists())
        more = {k: ["show"] for k in ("src/extra.ts", "src/deleted.ts", "src/new name.ts")}
        (self.temp / "answer.json").write_bytes(pack.encode(dict(mode="separate", placements=more)))
        final = subprocess.run(cmd + ["--answer", "answer.json"], capture_output=True)
        self.assertEqual(final.returncode, 0, final.stderr)
        m = pack.check(self.out)
        load = next(g for g in m["plan"]["modules"] if g["id"] == "load")
        selected = [f["newPath"] for f in m["files"] if f["id"] in load["fileIds"]]
        self.assertEqual(selected, ["src/search.ts"])

    def test_modified_rename_can_reuse_the_old_file_in_the_checkout(self):
        old, new = self.repo / "old.ts", self.repo / "new.ts"
        before = b"const key = 5;\\n" * 20
        old.write_bytes(before)
        self.git("add", old.name)
        self.git("commit", "-qm", "prepare")
        a = self.git("rev-parse", "HEAD")
        old.rename(new)
        new.write_bytes(before + b"changed\\n")
        self.git("add", "-A")
        self.git("commit", "-qm", "rename")
        b = self.git("rev-parse", "HEAD")
        old.write_bytes(before)
        self.spec["features"][0]["files"] = ["new.ts"]
        self.input.write_bytes(pack.encode(self.spec))
        m = pack.build(*local.prepare(self.input, self.out, commits=[a, b]), self.out)
        self.assertEqual(m["files"][0]["kind"], "renamed")
        self.assertEqual(pack.check(self.out), m)
        self.assertFalse((self.out / "basis.bin").exists())
        (self.out / "basis.bin").write_bytes(b"unexpected")
        with self.assertRaises(ValueError):
            pack.check(self.out)

    def test_sensitive_names_abort_before_collecting_contents(self):
        for name in (".env.local", "id_ecdsa", "example.P12", "test.pfx", "key.pem", "sample.key.bak.old"):
            self.assertFalse(pack.path_source(name))
        (self.repo / ".env").write_text("synthetic fixture")
        self.git("add", ".env")
        self.git("commit", "-qm", "fixture")
        b = self.git("rev-parse", "HEAD")
        with patch.object(local, "blobs", side_effect=AssertionError("read before review")):
            with self.assertRaisesRegex(ValueError, "sensitive"):
                local.prepare(self.input, self.out, commits=[self.a, b])
        self.assertFalse(self.out.exists())

    def test_editor_backups_and_hidden_key_names(self):
        for name in [".id_rsa", "src/.id_ed25519.bak", ".env~", ".npmrc~", "id_rsa~",
                     "server.key~", "server.key.", "test.pem.bak.", "cert.P12.old~~",
                     ".key", "sub/.SSH~/config", "src/app.Key", "sub/secret.key~.bak",
                     "server.key.local", "cert.pem.local.old", ".envrc", "sub/.env-local",
                     ".env_DEV", ".kube/config", ".docker/config.json", "id_ed25519_sk.bak"]:
            with self.subTest(name=name):
                self.assertTrue(pack.sensitive(name))
                self.assertFalse(pack.path_source(name))
        for name in ["src/env.ts", "src/keys.ts", "src/cache.key.ts", "src/pem",
                     "src/config.env.ts", "src/id_rsaUtils.ts"]:
            self.assertTrue(pack.path_source(name), name)

    def test_private_config_families_block_source_reads_before_git_batch(self):
        left = self.b
        for name in [".env", ".env.local", ".netrc", ".npmrc", "sub/.NPMRC.backup",
                     "sub/.netrc.local", ".pypirc", ".git-credentials", "sub/.aws/config",
                     ".ssh/agent", ".prouse/manifest.json", "backup/ID_ED25519.bak",
                     "backup/.id_ed25519.bak", ".id_rsa", "key.pem.", ".env~",
                     "server.key.local", "cert.pem.local", "key.pem~", "id_rsa~"]:
            with self.subTest(name=name):
                target = self.repo / name
                target.parent.mkdir(exist_ok=True)
                target.write_text("ordinary fixture text")
                self.git("add", "-f", "--", name)
                self.git("commit", "-qm", "synthetic")
                right = self.git("rev-parse", "HEAD")
                with patch.object(local, "blobs", side_effect=AssertionError("requested raw objects")), \
                     patch.object(pack.PrivateDirectory, "read", side_effect=AssertionError("opened checkout")):
                    with self.assertRaisesRegex(ValueError, "sensitive"):
                        local.revisions(self.repo, [left, right])
                left = right
        for name in [".gitignore", ".github/workflows/build.yml", ".editorconfig", "src/env.ts",
                     ".environment.ts", ".npmrcParser.ts", "src/config.env.ts", "src/cache.key.ts"]:
            self.assertFalse(pack.sensitive(name))
        self.assertFalse(self.out.exists())

    def test_worktree_supports_a_directory_replaced_with_a_file(self):
        d = self.repo / "src/folder"
        d.mkdir()
        f = d / "item.ts"
        f.write_bytes(b"old")
        self.git("add", "src")
        self.git("commit", "-qm", "directory")
        a = self.git("rev-parse", "HEAD")
        f.unlink()
        d.rmdir()
        d.write_bytes(b"new")
        self.spec["files"] = [dict(oldPath="src/folder/item.ts"), dict(newPath="src/folder")]
        self.input.write_bytes(pack.encode(self.spec))
        spec, data = local.prepare(self.input, self.out, base=a)
        self.assertEqual(data["src/folder/item.ts", "before"], b"old")
        self.assertEqual(data["src/folder", "after"], b"new")
        self.assertEqual(pack.build(spec, data, self.out), pack.check(self.out))

    def test_bulk_git_matches_two_immutable_commits(self):
        with patch.object(local, "git", wraps=local.git) as run:
            spec, data = self.staged()
        self.assertEqual(run.call_count, 2)
        self.assertEqual(len(data), 6)
        m = pack.build(spec, data, self.out)
        self.assertEqual({f["kind"] for f in m["files"]}, {"added", "modified", "deleted", "renamed"})
        self.assertEqual(len((self.out / "basis.bin").read_bytes()), len(b"old\ndeleted\n"))
        self.assertEqual(pack.check(self.out), m)
        self.assertFalse(self.git("status", "--porcelain"))
        self.assertEqual(self.git("rev-parse", "HEAD"), self.b)

    def test_dirty_worktree_keeps_cr_and_local_edits_separate(self):
        self.live.write_bytes(b"unrelated uncommitted data")
        (self.repo / "src/extra.ts").unlink()
        before = self.git("status", "--porcelain")
        self.git("config", "diff.external", "/does/not/exist")
        spec, data = self.staged()
        self.assertEqual(data["src/search.ts", "after"], b"new\n")
        self.assertEqual(data["src/extra.ts", "after"], b"binary\0\n")
        m = pack.build(spec, data, self.out)
        self.assertEqual(m, pack.check(self.out))
        self.assertNotIn(b"unrelated", (self.out / "basis.bin").read_bytes())
        self.assertEqual(self.git("status", "--porcelain"), before)
        self.assertEqual(self.live.read_bytes(), b"unrelated uncommitted data")

    def test_worktree_reads_requested_paths_and_pins_the_visible_edits(self):
        self.spec["files"] = self.paths
        self.live.write_bytes(b"current working tree")
        self.input.write_bytes(pack.encode(self.spec))
        spec, data = local.prepare(self.input, self.out, base=self.a)
        self.assertEqual(data["src/search.ts", "after"], b"current working tree")
        self.assertEqual(data["src/search.ts", "before"], b"old\n")
        self.assertEqual(data["src/deleted.ts", "before"], b"deleted\n")
        self.assertEqual(pack.build(spec, data, self.out), pack.check(self.out))

    def test_commit_arguments_must_be_fixed_and_the_full_scope_verifiable(self):
        for value in ("--help", "HEAD", self.a[:10], "f"*40, self.git("rev-parse", "HEAD:src")):
            with self.assertRaises(ValueError):
                local.prepare(self.input, self.out, commits=[self.a, value])
        self.spec["files"] = self.paths[:-1]
        self.input.write_bytes(pack.encode(self.spec))
        with self.assertRaises(ValueError):
            self.staged()
        self.assertFalse(self.out.exists())

    def test_outside_link_target_is_never_used_as_a_resident_source(self):
        self.live.unlink()
        outside = self.temp / "outside.ts"
        outside.write_bytes(b"new\n")
        self.live.symlink_to(outside)
        m = pack.build(*self.staged(), self.out)
        outside.unlink()
        self.assertEqual(pack.check(self.out), m)
        self.assertIn(b"new\n", (self.out / "basis.bin").read_bytes())

    def test_category_folder_local_changes_and_remote_diff(self):
        # 1. Remote diff into a category subfolder .prouse/<category>/<draft>
        self.git("update-ref", "refs/remotes/origin/main", self.a)
        self.git("branch", "-M", "main")
        cat_remote = self.repo / ".prouse" / "搜索模块" / "remote-diff"
        cmd_remote = [sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                      self.input, cat_remote, "--remote-diff"]
        res_remote = subprocess.run(cmd_remote, capture_output=True, text=True)
        self.assertEqual(res_remote.returncode, 0, res_remote.stderr)
        summary_remote = json.loads(res_remote.stdout)
        self.assertEqual(summary_remote["category"], "搜索模块")
        self.assertEqual(summary_remote["files"], 4)
        self.assertEqual(pack.check(cat_remote)["snapshotId"], summary_remote["snapshotId"])

        # 2. Auto-detected uncommitted local changes (modify + delete + untracked) into the same category
        self.live.write_bytes(b"working-tree edit\n")
        (self.repo / "src" / "extra.ts").unlink()
        (self.repo / "src" / "fresh.ts").write_bytes(b"export const fresh = 1;\n")
        cat_local = self.repo / ".prouse" / "搜索模块" / "local-edits"
        cmd_local = [sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                     self.input, cat_local, "--local-changes"]
        res_local = subprocess.run(cmd_local, capture_output=True, text=True)
        self.assertEqual(res_local.returncode, 0, res_local.stderr)
        summary_local = json.loads(res_local.stdout)
        self.assertEqual(summary_local["category"], "搜索模块")
        self.assertEqual(summary_local["files"], 3)
        checked = pack.check(cat_local)
        self.assertEqual({f["kind"] for f in checked["files"]}, {"modified", "deleted", "added"})

    def test_fixed_commits_and_portable_flag_survive_worktree_edits(self):
        # 1. --commits defaults to portable and stays valid after edits and deletions
        commits_out = self.repo / ".prouse" / "fixed-commits"
        cmd_commits = [sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                       self.input, commits_out, "--commits", self.a, self.b]
        res_commits = subprocess.run(cmd_commits, capture_output=True, text=True)
        self.assertEqual(res_commits.returncode, 0, res_commits.stderr)
        summary_commits = json.loads(res_commits.stdout)
        self.assertEqual(summary_commits["transport"], "portable")
        self.assertTrue((commits_out / "blobs").is_dir())
        self.assertFalse((commits_out / "basis.bin").exists())

        # 2. --remote-diff defaults to portable
        self.git("update-ref", "refs/remotes/origin/main", self.a)
        self.git("branch", "-M", "main")
        remote_out = self.repo / ".prouse" / "remote-portable"
        cmd_remote = [sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                      self.input, remote_out, "--remote-diff"]
        res_remote = subprocess.run(cmd_remote, capture_output=True, text=True)
        self.assertEqual(res_remote.returncode, 0, res_remote.stderr)
        summary_remote = json.loads(res_remote.stdout)
        self.assertEqual(summary_remote["transport"], "portable")

        # 3. --local-changes stays lightweight by default, and supports --portable
        self.live.write_bytes(b"first edit\n")
        local_portable = self.repo / ".prouse" / "local-portable"
        cmd_local_portable = [sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                              self.input, local_portable, "--local-changes", "--portable"]
        res_lp = subprocess.run(cmd_local_portable, capture_output=True, text=True)
        self.assertEqual(res_lp.returncode, 0, res_lp.stderr)
        self.assertEqual(json.loads(res_lp.stdout)["transport"], "portable")

        local_light = self.repo / ".prouse" / "local-light"
        cmd_local_light = [sys.executable, "-B", str(SCRIPTS / "workspace.py"),
                           self.input, local_light, "--local-changes"]
        res_ll = subprocess.run(cmd_local_light, capture_output=True, text=True)
        self.assertEqual(res_ll.returncode, 0, res_ll.stderr)
        self.assertEqual(json.loads(res_ll.stdout)["transport"], "workspace")

        # Mutate and delete working-tree files after draft generation
        self.live.write_bytes(b"later edit\n")
        (self.repo / "src" / "extra.ts").unlink()
        self.assertEqual(pack.check(commits_out)["snapshotId"], summary_commits["snapshotId"])
        self.assertEqual(pack.check(remote_out)["snapshotId"], summary_remote["snapshotId"])
        self.assertEqual(pack.check(local_portable)["files"][0]["kind"], "modified")
        with self.assertRaisesRegex(ValueError, "Workspace file changed"):
            pack.check(local_light)


if __name__ == "__main__":
    unittest.main()
