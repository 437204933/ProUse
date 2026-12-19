"""Offline acceptance tests. Only dev data and public synthetic examples are read."""

import base64
import copy
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/prouse"
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "bench"))
sys.path.insert(0, str(SKILL / "scripts"))

import group  # noqa: E402
import pack  # noqa: E402
from run import cohort  # noqa: E402
from score import case_score, directed_question, matching  # noqa: E402


class Inputs(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory(prefix="test-reader-")
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.data = self.root / "input"
        self.data.mkdir()
        self.stage = self.data / "stage.json"
        self.out = self.root / "draft"

    def stub(self, name):
        case = cohort("dev", "inputs")[name]
        for file, buf in case["content"].items():
            path = self.data / file
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_bytes(base64.b64decode(buf))
        self.stage.write_bytes(pack.encode(case["stage"]))
        return case

    def cli(self, file, *args, code=0):
        p = subprocess.run(
            [sys.executable, "-B", "scripts/" + file + ".py", *args],
            cwd=SKILL,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(p.returncode, code, p.stderr)
        return json.loads(p.stdout) if p.stdout else None

    def test_binary_supplement_must_stay_pending_and_grounded(self):
        self.stub("D14")
        base = group.run(self.stage, self.out)["manifest"]
        binary = next(f["id"] for f in base["files"] if (f["newPath"] or "").endswith(".bin"))
        old = next(m for m in base["plan"]["modules"] if binary in m["fileIds"])
        old["pending"] = True
        draft = self.out / "draft.json"
        draft.write_bytes(pack.encode(base))
        change = self.root / "revision.json"
        for variant in ("metadata", "line", "empty", "clear", "other-file", "incomplete"):
            with self.subTest(variant=variant):
                plan = copy.deepcopy(base["plan"])
                plan.update(revision=2, parentRevision=1)
                g = next(m for m in plan["modules"] if m["id"] == old["id"])
                item = dict(
                    id="metadata",
                    fileId=binary,
                    question="替换后的资源类型和大小是否一致？",
                    rationale="核对资源替换范围",
                )
                if variant == "line":
                    item.update(line=1, side="after")
                if variant == "empty":
                    item.update(rationale=" ")
                if variant == "clear":
                    g["pending"] = False
                if variant == "other-file":
                    item["fileId"] = next(i for i in g["fileIds"] if i != binary)
                if variant == "incomplete":
                    item.update(symbol="fakePointer")
                g["focus"].append(item)
                change.write_bytes(pack.encode(plan))
                dest = self.root / variant
                if variant == "metadata":
                    pack.revise(draft, change, dest)
                    self.assertEqual(pack.check(dest)["plan"], plan)
                else:
                    with self.assertRaises(ValueError):
                        pack.revise(draft, change, dest)
                    self.assertFalse(dest.exists())

    def test_clearing_last_pending_requires_complete_package(self):
        self.stub("D03")
        original = group.run(self.stage, self.out)["manifest"]
        draft = self.out / "draft.json"
        update = self.root / "candidate.json"
        for variant in ("unclassified", "prefer-flat", "keep-pending", "valid"):
            with self.subTest(variant=variant):
                base = copy.deepcopy(original)
                g, h = base["plan"]["modules"]
                if variant in ("unclassified", "keep-pending"):
                    removed = next(f for f in h["fileIds"] if f not in g["fileIds"])
                    h["fileIds"].remove(removed)
                    h["focus"] = [q for q in h["focus"] if q["fileId"] != removed]
                if variant == "prefer-flat":
                    base["plan"]["preferFlat"] = True
                g.update(pending=True, reason="")
                draft.write_bytes(pack.encode(base))
                plan = copy.deepcopy(base["plan"])
                plan.update(revision=2, parentRevision=1)
                plan["modules"][0].update(pending=variant == "keep-pending", reason="启动后可中止")
                update.write_bytes(pack.encode(plan))
                dest = self.root / variant
                if variant in ("keep-pending", "valid"):
                    pack.revise(draft, update, dest)
                    self.assertEqual(pack.check(dest, complete=variant == "valid")["plan"], plan)
                else:
                    with self.assertRaises(ValueError):
                        pack.revise(draft, update, dest)
                    self.assertFalse(dest.exists())

    def test_explicit_reply_must_be_an_object(self):
        self.stub("D04")
        (self.data / "answer.json").write_text("null")
        self.cli("group", self.stage, self.out, "--answer", "answer.json", code=1)
        self.assertFalse(self.out.exists())

    def test_flat_mode_checks_declared_evidence(self):
        original = self.stub("D04")["stage"]
        for variant in ("unknown", "relation", "source", "extra"):
            with self.subTest(variant=variant):
                spec = copy.deepcopy(original)
                spec["decision"] = {"mode": "flat"}
                ctx = spec["context"]
                if variant == "unknown":
                    ctx["claims"][0]["sourceId"] = "missing"
                if variant == "relation":
                    ctx["claims"][0]["relation"] = "unexpected"
                if variant == "source":
                    ctx["goals"][0]["sourceIds"] = ["missing"]
                if variant == "extra":
                    ctx["claims"][0]["other"] = "unused"
                self.stage.write_bytes(pack.encode(spec))
                dest = self.root / variant
                with self.assertRaises(ValueError):
                    group.run(self.stage, dest)
                self.assertFalse(dest.exists())

    def test_partial_overlap_and_absent_targets_are_specific(self):
        spec = self.stub("D03")["stage"]
        original = spec["context"]["goals"][0]
        spec["context"]["goals"].append(
            dict(original, id="another", title="另一项独立行为", terms=["alsoBegin"])
        )
        for variant in ("overlap", "absent"):
            with self.subTest(variant=variant):
                altered = copy.deepcopy(spec)
                altered["context"]["goals"][0]["terms"] = ["startCase"]
                altered["context"]["goals"][1]["terms"] = ["stopCase"]
                for item in altered["files"]:
                    source = (
                        "startCase(); alsoBegin();"
                        if item["key"] == "k1" and variant == "overlap"
                        else ("startCase();" if item["key"] == "k1" else "stopCase();")
                    )
                    for side in ("before", "after"):
                        if item.get(side):
                            (self.data / item[side]).write_text(source)
                self.stage.write_bytes(pack.encode(altered))
                result = group.run(self.stage, self.root / variant)
                self.assertFalse(result["published"])
                q = result["questions"][0]
                if variant == "overlap":
                    self.assertEqual(set(q["goals"]), {original["id"], "another"})
                    self.assertEqual(len(q["files"]), 1)
                    expected = {
                        "manual": {},
                        "partialBoundary": {"goals": [original["id"], "another"], "keys": ["k1"]},
                    }
                    self.assertTrue(directed_question(altered, expected, q))
                    self.assertFalse(directed_question(altered, expected, {**q, "partial": False}))
                else:
                    self.assertEqual(q["absentGoals"], ["another"])
                self.assertFalse((self.root / variant).exists())

    def test_empty_or_misdirected_questions_do_not_count(self):
        case = self.stub("D04")
        expected = cohort("dev", "truth")["D04"]
        answer = cohort("dev", "responses")["D04"]
        result = group.run(self.stage, self.out, respond=lambda q: answer)
        q = result["questions"][0]
        for change in (
            {"files": ["missing"]},
            {"goals": []},
            {"prompt": " "},
            {"options": ["flat"]},
            {"reason": ""},
            {"requiresMode": False},
        ):
            with self.subTest(change=change):
                score, _ = case_score(case, expected, result["manifest"], [{**q, **change}])
                self.assertIn("clarification", score["errors"])
                self.assertEqual(score["askHit"], 0)

    def test_duplicate_shared_repair_only_permits_an_addition_to_pending_reason(self):
        self.stub("D03")
        base = group.run(self.stage, self.out)["manifest"]
        left, right = base["plan"]["modules"]
        fid = next(iter(left["sharedReasons"]))
        left["pending"] = True
        keep = left["sharedReasons"][fid]
        right["sharedReasons"][fid] = keep
        draft = self.out / "draft.json"
        draft.write_bytes(pack.encode(base))
        change = self.root / "fix.json"
        for variant in ("extend", "erase", "no-pending", "no-change", "blank", "punctuation"):
            with self.subTest(variant=variant):
                new = copy.deepcopy(base["plan"])
                new.update(revision=2, parentRevision=1)
                g, h = new["modules"]
                g["pending"] = False
                if variant == "erase":
                    g["sharedReasons"][fid] = "与用户原文无关"
                if variant == "no-pending":
                    h["sharedReasons"][fid] += " 补充理由"
                if variant == "extend":
                    g["sharedReasons"][fid] += " 仅核对启动时的回调登记。"
                if variant == "blank":
                    g["sharedReasons"][fid] += "   "
                if variant == "punctuation":
                    g["sharedReasons"][fid] += " ……"
                dest = self.root / variant
                change.write_bytes(pack.encode(new))
                if variant == "extend":
                    pack.revise(draft, change, dest)
                    self.assertEqual(pack.check(dest)["plan"], new)
                else:
                    with self.assertRaises(ValueError):
                        pack.revise(draft, change, dest)
                    self.assertFalse(dest.exists())

    def test_evidence_buckets_are_disjoint(self):
        case = self.stub("D03")
        expected = cohort("dev", "truth")["D03"]
        m = group.run(self.stage, self.out)["manifest"]
        a, b = m["plan"]["modules"]
        target = next(q for q in b["focus"] if q["fileId"] not in a["fileIds"])
        a["fileIds"].append(target["fileId"])
        a["focus"].append({**target, "id": "invalid"})
        e = case_score(case, expected, m, [])[0]["evidence"]
        self.assertEqual(e["focusMisassigned"], [0, 1])
        for i in (0, 1):
            self.assertEqual(
                e["focus"][i],
                sum(e[k][i] for k in ("focusWithLocation", "focusWithoutLocation", "focusMisassigned")),
            )

    def test_binary_and_range_error_only_one_invalid_focus(self):
        case = self.stub("D14")
        expected = cohort("dev", "truth")["D14"]
        m = group.run(self.stage, self.out)["manifest"]
        fid = next(f["id"] for f in m["files"] if (f["newPath"] or "").endswith(".bin"))
        g = next(g for g in m["plan"]["modules"] if fid in g["fileIds"])
        g["focus"].append(dict(id="broken", fileId=fid, side="after", line=99999, question="不能跳转"))
        self.assertEqual(case_score(case, expected, m, [])[0]["invalid"], 1)

    def test_punctuation_and_spacing_do_not_create_new_evidence(self):
        self.stub("D03")
        base = group.run(self.stage, self.out)["manifest"]
        g = base["plan"]["modules"][0]
        g["pending"] = True
        draft = self.out / "draft.json"
        draft.write_bytes(pack.encode(base))
        revised = copy.deepcopy(base["plan"])
        revised.update(revision=2, parentRevision=1)
        first = revised["modules"][0]
        first["pending"] = False
        q = first["focus"][0]
        first["focus"].append({**q, "id": "new", "question": "  ".join(q["question"]) + "！？"})
        change = self.root / "candidate.json"
        change.write_bytes(pack.encode(revised))
        with self.assertRaises(ValueError):
            pack.revise(draft, change, self.root / "padded")

    def test_equivalent_shared_reasons_rejected_across_all_gates(self):
        case = self.stub("D03")
        expected = cohort("dev", "truth")["D03"]
        original = group.run(self.stage, self.out)["manifest"]
        for first, second in [
            ("dup extra", "dup EXTRA。"),
            ("Shared reason", "shAred REASON!"),
            ("多处 使用", "多处，使用"),
            ("ＡＢＣ", "abc"),
            ("ｄｕｐ", "dup"),
            ("...", "legitimate"),
            ("，。！？", "独立的核对方向"),
        ]:
            with self.subTest(reasons=(first, second)):
                m = copy.deepcopy(original)
                left, right = m["plan"]["modules"]
                fid = next(iter(left["sharedReasons"]))
                left["sharedReasons"][fid] = first
                right["sharedReasons"][fid] = second
                (self.out / "manifest.json").write_bytes(pack.encode(m))
                with self.assertRaises(ValueError):
                    pack.check(self.out)
                score = case_score(case, expected, m, [])[0]
                self.assertIn("shared-reason", score["errors"])
                self.assertEqual(len(score["evidence"]["sharedReasonErrors"]), 1)
        for base_pair, extras, ok in [
            (("dup", "dup"), (" extra", " EXTRA。"), False),
            (("dup", "DUP!"), (" 一", "一"), False),
            (("dup", "DUP。"), (" 先核对开始", " 再核对结束"), True),
            (("...", "有效内容"), (" 补充启动边界", ""), True),
        ]:
            with self.subTest(extras=extras):
                m = copy.deepcopy(original)
                draft = self.out / "draft.json"
                update = self.root / "next.json"
                for g, reason, appendix in zip(m["plan"]["modules"], base_pair, extras, strict=True):
                    g["sharedReasons"][fid] = reason
                    g["pending"] = bool(appendix)
                draft.write_bytes(pack.encode(m))
                plan = copy.deepcopy(m["plan"])
                plan.update(revision=2, parentRevision=1)
                for g, appendix in zip(plan["modules"], extras, strict=True):
                    g["sharedReasons"][fid] += appendix
                    g["pending"] = False
                update.write_bytes(pack.encode(plan))
                dest = self.root / ("rev-" + str(len(list(self.root.iterdir()))))
                if ok:
                    pack.revise(draft, update, dest)
                    self.assertEqual(pack.check(dest)["plan"], plan)
                else:
                    with self.assertRaises(ValueError):
                        pack.revise(draft, update, dest)
                    self.assertFalse(dest.exists())

    def test_mixed_anchor_accuracy_is_conservative_per_membership(self):
        case = self.stub("D03")
        truth = cohort("dev", "truth")["D03"]
        m = group.run(self.stage, self.out)["manifest"]
        before = case_score(case, truth, m, [])[0]["evidence"]
        g = m["plan"]["modules"][0]
        q = next(q for q in g["focus"] if q["fileId"] in g["sharedReasons"])
        g["focus"].append({**q, "id": "another", "line": q["line"] + 1})
        after = case_score(case, truth, m, [])[0]["evidence"]
        for k in ("anchors", "requiredAnchors", "sharedAnchors"):
            self.assertEqual(after[k], [before[k][0] - 1, before[k][1]])

    def test_cli_usage_is_not_a_request_for_a_decision(self):
        # Argument errors also use exit code 2 but have no question JSON.
        self.assertIsNone(self.cli("group", code=2))
        self.assertIsNone(self.cli("pack", "check", code=2))
        key, reply = next(iter(cohort("dev", "responses").items()))
        self.stub(key)
        out = self.root / "path with spaces"
        result = self.cli("group", self.stage, out, code=2)
        self.assertIs(result.get("published"), False)
        self.assertTrue(result["questions"])
        self.assertFalse(out.exists())
        (self.data / "answer.json").write_bytes(pack.encode(reply))
        summary = self.cli("group", self.stage, out, "--answer", "answer.json")
        checked = self.cli("pack", "check", out)
        for field in ["snapshotId", "files", "groups", "manifest"]:
            self.assertEqual(checked[field], summary[field])
        self.assertTrue(Path(checked["manifest"]).is_file())
        self.assertIsNone(self.cli("group", self.stage, out, "--answer", "answer.json", code=1))
        self.assertEqual(self.cli("pack", "check", out), checked)

    def test_comment_handling_keeps_original_lines_and_strings(self):
        item = dict(key="probe", newPath="example.ts")
        for body, line in [
            ("// falseGoal initBogus()\n\ncallAction(x);", 3),
            ("/* falseGoal initBogus()\n * function fake() */\ncallAction(x);", 3),
            ("/* falseGoal */ callAction(x); // initBogus()\n", 1),
            ('const url = "//assets/a"; callAction(url); // falseGoal', 1),
            (r'const s = "ab\"//"; callAction(s); /* falseGoal */', 1),
            ("const t = `//assets\n/* */`;\ncallAction(t); // falseGoal", 3),
            ('const s="/* literal */";callAction(s);/* falseGoal */', 1),
            ("callAction(x);/* falseGoal\n initBogus() */", 1),
        ]:
            with self.subTest(body=body):
                d = group.inspect(item, {("probe", "after"): body.encode()})
                self.assertIn("callaction", d.signals)
                self.assertNotIn("falsegoal", d.signals)
                self.assertNotIn("initBogus", d.used)
                self.assertNotIn("fake", d.defined)
                self.assertEqual(group.locate(d, {"callaction"}), {"side": "after", "line": line})
        for kind in ("txt", "md"):
            d = group.inspect(
                dict(item, newPath="guide." + kind),
                {("probe", "after"): b"// referenceGoal\n/* fallbackGoal */"},
            )
            self.assertTrue({"referencegoal", "fallbackgoal"} <= d.signals)
        d = group.inspect(item, {("probe", "after"): b'const route="//assets/viewGoal"; // falseGoal'})
        self.assertIn("viewgoal", d.signals)
        self.assertNotIn("falsegoal", d.signals)
        old = group.inspect(
            dict(key="probe", oldPath="deleted.ts"),
            {("probe", "before"): b"/* falseGoal */\ncallAction();\n"},
        )
        self.assertEqual(group.locate(old, {"callaction"}), {"side": "before", "line": 2})

    def test_shared_helper_follows_real_callers_despite_comment(self):
        bodies = {
            "a": "function initialAction() { callback(); }",
            "b": "function finalAction() { callback(); }",
            "c": "// initialAction support\nfunction callback(){ work() }",
            "d": "// unrelated finalAction()\nrun(initialAction());",
        }
        docs = {
            k: group.inspect(dict(key=k, newPath=k + ".ts"), {(k, "after"): v.encode()})
            for k, v in bodies.items()
        }
        goals = [dict(id="g1", terms=["initialAction"]), dict(id="g2", terms=["finalAction"])]
        owners = group.assign(docs, goals, {}, group.vocabulary(goals))
        self.assertEqual(owners, {"a": {"g1"}, "b": {"g2"}, "c": {"g1", "g2"}, "d": {"g1"}})
        self.assertEqual(group.locate(docs["c"], {"initialaction"}), {"side": "after", "line": 2})
        self.assertEqual(group.assign(docs, goals, {"c": ["g1"]}, group.vocabulary(goals))["c"], {"g1"})

    def test_filtering_only_changes_evidence_not_package_bytes(self):
        item = dict(key="probe", oldPath="a.ts", newPath="a.md")
        d = group.inspect(
            item, {("probe", "before"): b"// wrongBefore\nrunOld()\n", ("probe", "after"): b"// validAfter\n"}
        )
        self.assertNotIn("wrongbefore", set().union(*(tokens for _, _, tokens in d.changed)))
        self.assertIn("validafter", d.signals)
        for ext in ("ts", "js", "mjs", "cjs", "mts", "cts", "TS"):
            with self.subTest(ext=ext):
                data = {
                    (
                        "probe",
                        "after",
                    ): b"const n = 2 /* ignoreThis */ / 3;\r\n\r\nendCall(); // bogusCall()\r\n"
                }
                d = group.inspect(dict(key="probe", newPath="mod." + ext), data)
                self.assertEqual(group.locate(d, {"endcall"}), {"side": "after", "line": 3})
                self.assertNotIn("ignorethis", d.signals)
                self.assertNotIn("bogusCall", d.used)
        case = self.stub("D10")
        raw = group.run(self.stage, self.out)["manifest"]
        for entry in raw["files"]:
            f = next(f for f in case["stage"]["files"] if f.get("newPath") == entry["newPath"])
            for side in ["before", "after"]:
                if f.get(side):
                    expected = base64.b64decode(case["content"][f[side]])
                    self.assertEqual((self.out / "blobs" / entry[side + "Ref"]).read_bytes(), expected)
        self.assertEqual(pack.check(self.out), raw)

    def test_comment_only_edit_has_no_changed_code_or_located_question(self):
        key = "k"
        item = dict(key=key, oldPath="widget.ts", newPath="widget.ts")
        for old, new in [
            ("runAction();", "runAction(); // otherAction()"),
            ("runAction();", "runAction(); /* otherAction() */  "),
            ("runAction(); // first", "runAction(); // otherAction()"),
            ("/* old */\nrunAction();", "/* otherAction()\nmore */\nrunAction();"),
            ("runAction();\r\n", "runAction(); // otherAction()\r\n"),
        ]:
            with self.subTest(new=new):
                d = group.inspect(item, {(key, "before"): old.encode(), (key, "after"): new.encode()})
                self.assertEqual(d.changed, [])
                self.assertEqual(group.locate(d, {"otheraction"}), {})
                self.assertNotIn("otheraction", d.signals)

    def test_comment_delimiters_in_regular_expressions_are_literals(self):
        for literal in [r"/[/*]/", r"/^[a-z]+\/\//", r"/[//]/i", r"/a\\b/"]:
            with self.subTest(literal=literal):
                expr = "const re = " + literal + "; replacePath(re); // discard()"
                masked = group.code_evidence(expr, "find.mjs")
                self.assertIn(literal, masked)
                self.assertIn("replacePath", masked)
                self.assertNotIn("discard", masked)
        self.assertEqual(group.code_evidence("first/**/second", "op.js"), "first/**/second")
        self.assertEqual(group.code_evidence("const/**/second=1;", "op.js"), "const second=1;")
        self.assertEqual(group.code_evidence("first/*\n\n*/second", "op.js").count("\n"), 2)

    def test_regex_in_expression_positions_preserves_calls(self):
        samples = [
            "const f = s => /[/*]/.test(s);\nexport function realFn(x) { return stopRetry(x); }\n/* falseGoal */",
            "const f = s => /[//]/.test(s); stopRetry(x); // falseGoal",
            "const x =\n   /[//]/; stopRetry(x); // falseGoal",
            "const x = /* falseGoal */ /[//]/; stopRetry(x);",
            "const x = /[/*]/*2; stopRetry(x); // falseGoal",
            "const x = /[//]//2; stopRetry(x); // falseGoal",
            "const x = /[//]//* falseGoal */; stopRetry(x);",
            'const x = /["]/*2; stopRetry(x); // falseGoal',
            'const x = c ? /"/ : 1; stopRetry(x); // falseGoal',
            "const ok = cond ? /`/ : fn();\n// falseGoal\nstopRetry(x);",
            "function* test(){ yield /[/*]/; stopRetry(x); } // falseGoal",
            "if (ok) /[//]/.test(s); stopRetry(x); // falseGoal",
            "if (fn(i)) { /[/*]/.test(x); stopRetry(x); } /* falseGoal */",
            "const t = ready && /[//]/.test(s); stopRetry(x); /* falseGoal */",
            "switch (v) { case /[/*]/: stopRetry(x); } // falseGoal",
            "const x = value / /[/*]/.exec(s).length; stopRetry(x); // falseGoal",
            "if (ok) {} /[/*]/.test(s); stopRetry(x); // falseGoal",
            "const r = await /[/*]/.exec(s); stopRetry(x); // falseGoal",
        ]
        for source in samples:
            with self.subTest(source=source):
                filtered = group.code_evidence(source, "code.ts")
                self.assertIn("stopRetry(x)", filtered)
                self.assertNotIn("falseGoal", filtered)
                self.assertEqual(filtered.count("\n"), source.count("\n"))
                d = group.inspect(dict(key="f", newPath="f.ts"), {("f", "after"): source.encode()})
                self.assertIn("stopRetry", d.used)
                self.assertNotIn("falsegoal", d.signals)
                if "realFn" in source:
                    self.assertIn("realFn", d.defined)
                line = source[: source.index("stopRetry")].count("\n") + 1
                self.assertEqual(group.locate(d, {"stopretry"}), dict(line=line, side="after"))

    def test_template_layers_preserve_urls_inside_strings_and_remove_expression_comments(self):
        for source in [
            "const s = `${`//assets/viewGoal`}`; stopRetry(x); // falseGoal",
            'const s = `${/* falseGoal */ stopRetry("viewGoal")}`;',
            'const s = `${{x:`${ /[//]/.test(k) ? "viewGoal" : "" }`}.x}`; stopRetry(x); // falseGoal',
            'const s = `${(function () { /* falseGoal */ return "//assets/viewGoal"; })()}`; stopRetry(x);',
            r"const s = `\` /*viewGoal*/ \${x}`; stopRetry(x); // falseGoal",
            "const s = `${// falseGoal\n  `//assets/viewGoal`}`; stopRetry(x);",
            'const s = `//assets/${ "}" /* falseGoal */ }/viewGoal`; stopRetry(x);',
        ]:
            with self.subTest(source=source):
                text = group.code_evidence(source, "test.ts")
                self.assertIn("viewGoal", text)
                self.assertIn("stopRetry(", text)
                self.assertNotIn("falseGoal", text)
                self.assertEqual(source.count("\n"), text.count("\n"))
        old = "const s = `viewGoal \n end`;\n// old comment"
        new = old.replace("Goal ", "Goal   ")
        d = group.inspect(
            dict(key="x", oldPath="f.js", newPath="f.js"),
            {("x", "before"): old.encode(), ("x", "after"): new.encode()},
        )
        self.assertEqual(group.locate(d, {"viewgoal"}), {"side": "after", "line": 1})

    def test_division_after_member_and_postfix_operators(self):
        for lhs in [
            "obj.return",
            "obj?.return",
            "obj. /* ignored */ return",
            "obj.throw",
            "a++",
            "a--",
            "getValue()",
            "a[0]",
            "42",
            "x!",
            "({p:1})",
            "tag`s`",
        ]:
            for comment in ["/* falseGoal */", "// falseGoal()\n"]:
                source = f"const a = {lhs} / 2; {comment} const b = z / 2; stopRetry(b);"
                with self.subTest(source=source):
                    if lhs == "x!":
                        self.assertEqual(group.code_evidence(source, "code.js"), source)
                    filtered = group.code_evidence(source, "code.ts" if lhs == "x!" else "code.js")
                    self.assertNotIn("falseGoal", filtered)
                    self.assertIn("stopRetry(b)", filtered)
                    self.assertIn("/ 2;", filtered)
                    self.assertEqual(filtered.count("\n"), source.count("\n"))

    def test_regex_adjacent_to_arithmetic_after_keywords_and_blocks(self):
        for prefix in (
            "function* f(){ yield ",
            "async function f(){ await ",
            "if (ok) {} ",
            "for (const v of ",
        ):
            for op in ("*", "/"):
                source = (
                    prefix
                    + "/a/"
                    + op
                    + "2"
                    + (") {} " if prefix.startswith("for ") else "; ")
                    + "stopRetry(x); /* falseGoal */"
                )
                if "function" in source:
                    source += " }"
                with self.subTest(source=source):
                    text = group.code_evidence(source, "main.ts")
                    self.assertIn("/a/" + op + "2", text)
                    self.assertIn("stopRetry(x)", text)
                    self.assertNotIn("falseGoal", text)
                    d = group.inspect(dict(key="q", newPath="main.ts"), {("q", "after"): source.encode()})
                    self.assertIn("stopRetry", d.used)
                    self.assertNotIn("falsegoal", d.signals)

    def test_contextual_names_and_expression_braces_before_division(self):
        for lhs in [
            "of",
            "flag && {valueOf: () => 4}",
            "flag || {}",
            "1 + {}",
            "flag ?? {}",
            "1 * {}",
            "-{}",
            "await {}",
            "void {}",
            "typeof {}",
            "!{}",
        ]:
            for prefix in ["const of = 4; const t = ", "export default "]:
                for comment in ("// falseGoal()\n", "/* falseGoal() */", "/* don't */ // falseGoal\n"):
                    source = prefix + lhs + ' / Number("2") ' + comment + "; realCall(t);"
                    with self.subTest(source=source):
                        text = group.code_evidence(source, "main.mjs")
                        self.assertNotIn("falseGoal", text)
                        self.assertIn("realCall(t)", text)
                        self.assertIn('Number("2")', text)

    def test_synthetic_pairs_agree_with_masked_offsets(self):
        sources = [
            'const source = "//docs/next";',
            "use(42); // skip()",
            "/* block\ntext */",
            "const pattern = /[/*]/g;",
            "let test = k => /[//]/.test(k);",
            "const q = 3 / 2; /* skip() */",
            "return /[/*]/;",
            'const t = a ? /"/ : /d/;',
            'const s = "/* keep */";',
            "obj?.return / 5; // skip()",
            "let s = 'x\\'//y';",
            "/* lead */ const p = /[/*]/; // tail",
            'x = "a" /* mid */ + y;',
            "if (ok) /[//]/.test(v);",
            "x /= 3; // next",
            "fn(1); // /* overlap",
            "const f = x => /[/*]/.exec(x); // second",
            'const folder = "' + "\\" + "//" + '"; // hint',
            'const multi = "a\\\r\n//b"; // tail',
            "let a = " + chr(96) + "//test" + chr(96) + "; /* outside */",
        ]
        for start in sources:
            for end in sources:
                for separator in ("\n", "\r\n", " ", "\u2028"):
                    text = start + separator + end
                    raw = group.syntax().comment_ranges(text, "js")
                    spans = group.comment_ranges(text, "js")
                    self.assertEqual(spans, raw or [])
                    filtered = group.code_evidence(text, "a.js")
                    if raw is None:
                        self.assertEqual(filtered, text)
                    elif "//" in text or "/*" in text:
                        self.assertEqual(
                            re.sub(r"\s+", "", filtered),
                            re.sub(
                                r"\s+",
                                "",
                                "".join(
                                    c for i, c in enumerate(text) if not any(a <= i < b for a, b in spans)
                                ),
                            ),
                        )

    def test_ordinary_js_comments_parse_once_and_preserve_evidence(self):
        from unittest.mock import patch

        source = (
            'const path="//local/start"; const pat = s => /[//]/.test(s); /* falseGoal */ tap(x); // discard'
        )
        with patch.object(group.syntax(), "analyze", wraps=group.syntax().analyze) as walk:
            masked = group.code_evidence(source, "module.mjs")
            self.assertEqual(walk.call_count, 1)
        self.assertIn('path="//local/start"', masked)
        self.assertIn("tap(x)", masked)
        self.assertIn("/[//]/", masked)
        self.assertNotIn("falseGoal", masked)
        self.assertNotIn("discard", masked)

    def test_for_await_and_declarations_start_regexps(self):
        for before, after in [
            ("for await (const k of ", ") {}"),
            ("async function f() {} ", ";"),
            ("class A extends B {} ", ";"),
            ("export default function(){} ", ";"),
            ("export default class {} ", ";"),
            ("function f({x}={}) {} ", ";"),
            ("const g = () => { return 2 }; ", ";"),
        ]:
            source = before + "/[/*]/*2" + after + " realCall(); /* falseGoal() */"
            with self.subTest(source=source):
                kept = group.code_evidence(source, "app.mjs")
                self.assertIn("/[/*]/*2", kept)
                self.assertIn("realCall()", kept)
                self.assertNotIn("falseGoal", kept)

    def test_contextual_bindings_and_callable_values_end_expressions(self):
        for lhs in [
            "function f(){}",
            "async function f(){}",
            "function*(){}",
            "class {}",
            "class K extends Base {}",
            "function f({x} = {x:1}) {return x}",
            "class K extends make({x:1}) {}",
            "function() {function nested() {} return 2}",
        ]:
            for operator in (" = ", " = f || "):
                source = "const n" + operator + lhs + ' / Number("2") /* falseGoal() */; realCall();'
                with self.subTest(source=source):
                    kept = group.code_evidence(source, "app.mjs")
                    self.assertIn('Number("2")', kept)
                    self.assertIn("realCall()", kept)
                    self.assertNotIn("falseGoal", kept)
        for name in ["yield", "await"]:
            source = f'var {name} = 4; const v = {name} / Number("2") // falseGoal()\n; realCall(v);'
            with self.subTest(source=source):
                kept = group.code_evidence(source, "app.cjs")
                self.assertIn("realCall(v)", kept)
                self.assertNotIn("falseGoal", kept)

    def test_indented_comments_keep_all_original_line_positions(self):
        for indent in [" ", "    ", "\t", " \t "]:
            for eol in ["\n", "\r\n"]:
                for prefix in ["", "before(); ", "  前置();"]:
                    body = prefix + indent + "/** 第一行" + eol + indent + " * 中间" + eol + indent + " */  "
                    for side in ["before", "after"]:
                        with self.subTest(indent=indent, eol=eol, prefix=prefix, side=side):
                            src = eol.join(["const a = 1;", body, "stopRetry(x);", ""])
                            masked = group.code_evidence(src, "a.ts")
                            self.assertIn("stopRetry(x)", masked)
                            self.assertNotIn("中间", masked)
                            self.assertEqual(masked.split("\n").index("stopRetry(x);" + eol[:-1]), 4)
                            self.assertEqual(
                                re.findall(r"[\r\n\u2028\u2029]", src),
                                re.findall(r"[\r\n\u2028\u2029]", masked),
                            )
                            item = dict(key="k", oldPath="a.ts", newPath="a.ts")
                            d = group.inspect(item, {("k", side): src.encode()})
                            self.assertEqual(group.locate(d, {"stopretry"}), {"side": side, "line": 5})
        test = "start(); \t/* x\u2028y\u2029z\rA */\nend();"
        self.assertEqual(group.code_evidence(test, "a.ts"), "start();\u2028\u2029\r\nend();")

    def test_switch_and_label_blocks_can_precede_regexps(self):
        for before, after in [
            ("switch (x) { case a?.b: {} ", "}"),
            ("switch (x) { case a?.b ?? c: {} ", "}"),
            ("switch (x) { case x ?? y ? a : b: {} ", "}"),
            ("outer: {} ", ""),
            ("if (ready) outer: {} ", ""),
            ("function f(){ label: {} ", "}"),
            ("var yield=4; const obj={ *m(){ yield ", "} };"),
            ("var await=4; const f=async () => { await ", "};"),
            ("var await=4; const f=async x => { await ", "};"),
            ("var await=4; const obj={ async m(){ await ", "}};"),
        ]:
            for literal in ("/a//2", "/[/*]/*2", "/[//]/"):
                with self.subTest(before=before, literal=literal):
                    src = before + literal + "; useMe(); " + after + " /* falseGoal() */"
                    masked = group.code_evidence(src, "file.js")
                    self.assertIn(literal, masked)
                    self.assertIn("useMe()", masked)
                    self.assertNotIn("falseGoal", masked)

    def test_arrow_value_division_and_legacy_bindings_preserve_comments_afterward(self):
        for expr in [
            "function() {}",
            "function* () {}",
            "class {}",
            "async function() {}",
            "function(): { a: number } {return {a: 1};}",
        ]:
            for before in ["const k = () => ", "const k = "]:
                for tail in [" / Number('2') /* falseGoal() */; useMe();", " / 2;\n// falseGoal()\nuseMe();"]:
                    with self.subTest(expr=expr, before=before, tail=tail):
                        masked = group.code_evidence(before + expr + tail, "file.ts")
                        self.assertIn("useMe()", masked)
                        self.assertNotIn("falseGoal", masked)
        for before, after in [
            ("var n=1, yield=4; const k = yield", ""),
            ("{var yield=4;} const k=yield", ""),
            ("try {} catch (yield) {const k=yield", "}"),
            ("try {} catch (await) {const k=await", "}"),
        ]:
            src = before + " / Number('2') /* falseGoal() */; useMe(k);" + after
            with self.subTest(src=src):
                self.assertNotIn("falseGoal", group.code_evidence(src, "file.cjs"))
        incomplete = "const x = /[missing\nuseMe(); // falseGoal()\n"
        text = group.code_evidence(incomplete, "file.js")
        self.assertIn("useMe()", text)
        self.assertEqual(text, incomplete)

    def test_unpaired_slash_is_not_a_regexp_and_ambiguous_slashes_still_use_context(self):
        from unittest.mock import patch

        for eol in ["\r\n", "\n", "\u2028", "\u2029", "\r"]:
            src = "const a = run() / 2;" + eol + "useMe(); // falseGoal()"
            with (
                self.subTest(eol=eol),
                patch.object(group.syntax(), "analyze", wraps=group.syntax().analyze) as call,
            ):
                self.assertEqual(group.code_evidence(src, "a.ts"), "const a = run() / 2;" + eol + "useMe();")
                self.assertEqual(call.call_count, 1)
            inner = "const t = f / /[/*]/.test(s);" + eol + "useMe(); /* falseGoal() */"
            with patch.object(group.syntax(), "analyze", wraps=group.syntax().analyze) as walk:
                self.assertEqual(
                    group.code_evidence(inner, "a.js"), "const t = f / /[/*]/.test(s);" + eol + "useMe();"
                )
                self.assertEqual(walk.call_count, 1)

    def test_asi_and_classic_script_method_scopes_keep_real_calls(self):
        bodies = [
            "function* g() {\n const a=1\n b, yield /[/*]/;\n useMe();\n}",
            "async function g() {\n var a=1\n b, await /[/*]/;\n useMe();\n}",
            "var await = 2; const f = async () => await /[/*]/; useMe();",
            "var await = 2, yield = 2; const o = { async *m() { await /[/*]/; yield /[/*]/; useMe(); } };",
            'var yield = 2; const o = { *["m"]() { yield /[/*]/; useMe(); } };',
        ]
        for body in bodies:
            with self.subTest(body=body):
                source = body + " // falseGoal()"
                for suffix in ("js", "cjs"):
                    path = "sample." + suffix
                    self.assertEqual(group.code_evidence(source, path), body)
                    probe = group.inspect(dict(key="f", newPath=path), {("f", "after"): source.encode()})
                    self.assertIn("useMe", probe.used)
                    self.assertNotIn("falsegoal", probe.signals)
                    self.assertEqual(
                        group.locate(probe, {"useme"}),
                        dict(side="after", line=1 + body[: body.index("useMe")].count("\n")),
                    )

    def test_complex_types_and_legacy_script_bindings_do_not_leak_comment_targets(self):
        for pre, post in [
            ("try {} catch (e) {var yield=2;}", ""),
            ("var { yield } = o;", ""),
            ("function g({ yield }) {", "}"),
            ("function g(...yield) {", "}"),
            ("var yield=2; function g(){", "}"),
        ]:
            source = pre + ' const k=yield / Number("2") /* falseGoal() */; useMe(k);' + post
            with self.subTest(source=source):
                filtered = group.code_evidence(source, "legacy.js")
                self.assertIn("useMe(k)", filtered)
                self.assertNotIn("falseGoal", filtered)
        for ty in [
            "(x: number) => { a: number }",
            "new () => {a: number}",
            "x is {a:number}",
            "[{a:number},number]",
            "T extends string ? {a:number} : {b:number}",
        ]:
            source = "const f = function<T>(x: T): " + ty + " { throw 0; } / 2; // falseGoal()\nuseMe();"
            with self.subTest(ty=ty):
                self.assertEqual(group.code_evidence(source, "f.ts"), source.replace(" // falseGoal()", ""))

    def test_large_and_small_comment_masks_preserve_original_evidence_positions(self):
        for extension in ("ts", "js", "cts", "cjs", "mjs", "mts"):
            for pad in (0, 4000, 4096, 8193):
                with self.subTest(extension=extension, padding=pad):
                    path = "sample." + extension
                    before = 'const s = "😀 // view";\r\n' + " " * pad
                    source = (
                        before
                        + " /* falseGoal() \u2028\r\n block */ \t\nconst b = s / 2; useMe(); // falseGoal()\r\n"
                    )
                    expected = before.rstrip(" ") + "\u2028\r\n\nconst b = s / 2; useMe();\r\n"
                    self.assertEqual(group.code_evidence(source, path), expected)
                    d = group.inspect(dict(key="p", newPath=path), {("p", "after"): source.encode()})
                    self.assertIn("useMe", d.used)
                    self.assertEqual(group.locate(d, {"useme"}), dict(side="after", line=4))
                    self.assertNotIn("falsegoal", d.signals)

    def test_unparsed_ambiguous_source_keeps_the_original(self):
        bad = "const t = " + chr(96) + "$" + "{ \nuseMe(); /* comment */\n"
        for n in (0, 5000):
            source = " " * n + bad
            self.assertEqual(group.code_evidence(source, "input.js"), source)
        self.assertEqual(group.code_evidence(bad, "view.tsx"), bad)

    def test_stale_syntax_extension_is_rejected(self):
        from unittest.mock import patch

        native = group.syntax()
        group.syntax.cache_clear()
        with patch.object(native, "sources", return_value=("",) * 4):
            with self.assertRaisesRegex(ValueError, "Rebuild"):
                group.code_evidence("if (ready) /[/*]/; callMe(); // end", "f.js")
        self.assertEqual(
            group.code_evidence("if (ready) /[/*]/; callMe(); // end", "f.js"), "if (ready) /[/*]/; callMe();"
        )

    def test_comment_clusters_do_not_invent_edits_or_anchors(self):
        for original, annotated in [
            ("stopRetry();", "/* note */ stopRetry();"),
            ("stopRetry();", "/* note */ /* two */ stopRetry();"),
            ("    stopRetry();", "    /* note */ stopRetry();"),
            ("stopRetry();", "stopRetry(); /* one */ /* two */"),
            ("stopRetry();", "stopRetry(); /* one */ // two"),
            ("stopRetry();", "stopRetry();/**/ /**/\t// two"),
            ("stopRetry();", "stopRetry/* detail */();"),
            ("check(value);", "check(/* note */value);"),
            ("check(value);", "check(/* note */ value);"),
            ("check(x, value);", "check(x, /* note */ value);"),
            ("check(x, value);", "check(x,/* note */ value);"),
            ("check(x, value);", "check(x, /* note */value);"),
            ("if (ok) stopRetry();", "if (ok) /* a */ stopRetry();"),
            ("const value = 3;", "const/* type */value = 3;"),
            ("obj.useMe();", "obj./**/useMe();"),
            ("const x = f(y);", "const x = f(/* var */ y /* tag */);"),
            ("const x = 2;", "const x = 2/* tag */;"),
            ("const x = 2;", "const x = 2 /* tag */;"),
            ("const x = 2;", "const x = 2 /* tag */ ;"),
            ("const k = 2; useMe();", "const k = 2; /* tag */ useMe();"),
        ]:
            for pad in (0, 4500):
                with self.subTest(original=original, annotated=annotated, pad=pad):
                    prefix = "const p = '" + ("a" * pad) + "';\n"
                    plain = prefix + original + "\n"
                    decorated = prefix + annotated + "\n"
                    self.assertEqual(group.code_evidence(decorated, "edit.ts"), plain)
                    item = dict(key="d", oldPath="edit.ts", newPath="edit.ts")
                    d = group.inspect(
                        item, {("d", "before"): plain.encode(), ("d", "after"): decorated.encode()}
                    )
                    self.assertEqual(d.changed, [])
                    self.assertEqual(group.locate(d, {"stopretry"}), {})
                    self.assertEqual(group.locate(d, {"useme"}), {})

    def test_pure_annotation_cannot_cause_shared_assignment(self):
        goals = [dict(id="s", terms=["stopRetry"]), dict(id="v", terms=["validateInput"])]
        terms = group.vocabulary(goals)
        for a in ["/* note */ stopRetry();", "stopRetry(); /* a */ /* b */", "stopRetry(); /* a */ // b"]:
            for padding in (0, 5000):
                with self.subTest(a=a, padding=padding):
                    first = "const p='" + ("c" * padding) + "';\n"
                    old = first + "stopRetry();\nvalidateInput(0);\n"
                    new = first + a + "\nvalidateInput(1);\n"
                    d = group.inspect(
                        dict(key="d", oldPath="edit.ts", newPath="edit.ts"),
                        {("d", "before"): old.encode(), ("d", "after"): new.encode()},
                    )
                    self.assertEqual(group.assign({"d": d}, goals, {}, terms)["d"], {"v"})
                    self.assertEqual(group.locate(d, terms["v"]), dict(side="after", line=3))
                    self.assertEqual(group.score(d, terms["s"]), 2)

    def test_masked_script_vocabulary_is_preserved(self):
        # The unmodified Unicode definitions provide the reference on ASCII, all
        # control characters, digits before letters and non-ASCII identifiers.
        fragments = ["_alpha", "1abc2", "A7", "x.y", "Z_2", "$", "echo", "return", "enum", "async", "Object"]
        sep = "".join(chr(i) for i in range(128))
        for extra in ["", "汉字()", "Δx(x);", "café", "ð()", "🦀"]:
            text = (sep + "\n").join(
                f"const {a} = {b}();\tfunction {b}(x){{}}" for a in fragments for b in fragments
            ) + extra
            self.assertGreater(len(text), 4096)
            expected = group.words(text)
            defined = set(group.DECL.findall(text))
            used = set(group.CALL.findall(text)) - defined
            for ext in ["ts", "JS", "mjs", "cts", "py", "txt"]:
                self.assertEqual(group.script_evidence(text, "lib." + ext), (expected, defined, used))

    def test_tokens_with_spaces_do_not_promote_unedited_lines(self):
        goals = [dict(id="s", terms=["stopRetry"]), dict(id="v", terms=["validateInput"])]
        terms = group.vocabulary(goals)
        for bare, decorated in [
            ("import { stopRetry } from './s';", "import { /* note */ stopRetry } from './s';"),
            ("const o = { stopRetry: 1 };", "const o = { stopRetry: 1 /* note */ };"),
            ("check( stopRetry );", "check( /* note */ stopRetry /* note */ );"),
            ("const a = [ stopRetry ];", "const a = [  /* note */ stopRetry ];"),
            ("const a = [stopRetry];", "const a = [ /* note */ stopRetry /* note */ ];"),
            ("check(\tstopRetry\t);", "check(\t/* note */\tstopRetry\t);"),
            ("check(停, stopRetry);", "check(停,/* 中文 */stopRetry);"),
            ("const a = n + +stopRetry;", "const a = n +/* note */+stopRetry;"),
            ("const a = n - -stopRetry;", "const a = n -/* note */-stopRetry;"),
        ]:
            for padding in [0, 5000]:
                for ext in ("js", "ts", "mts", "mjs", "cts", "cjs"):
                    if bare.startswith("import") and ext == "cjs":
                        continue
                    with self.subTest(source=bare, extension=ext, padding=padding):
                        path = "manual." + ext
                        prefix = "const p = '" + "p" * padding + "';\n"
                        before = prefix + bare + "\nvalidateInput(0);\n"
                        after = prefix + decorated + "\nvalidateInput(1);\n"
                        d = group.inspect(
                            dict(key="d", oldPath=path, newPath=path),
                            {("d", "before"): before.encode(), ("d", "after"): after.encode()},
                        )
                        self.assertEqual(group.score(d, terms["s"]), 2)
                        self.assertEqual(group.assign({"d": d}, goals, {}, terms)["d"], {"v"})
                        self.assertEqual(group.locate(d, terms["v"]), {"side": "after", "line": 3})
                        self.assertEqual({row[1] for row in d.changed}, {3})

    def test_invalid_script_preserves_uncertain_source_on_both_paths(self):
        for body in [
            "// @flow\nconst el = <span>https:" + "/" * 2 + "example.com</span>; useMe();",
            "const el = <span>https:" + "/" * 2 + "example.com</span>; useMe();",
            "const a = 1; /* truncated\nuseMe();",
            "const t = 1; /*\n/* inner\nuseMe();",
            "const s = 'oops\n// tag\nuseMe();",
            "const = ; // name\nuseMe();",
            "const x = /[missing\nuseMe(); // falseGoal()\n",
            "const x = \x60broken\n// note\nuseMe();",
        ]:
            for padding in [0, 5000]:
                source = body + "\n" + " " * padding
                with self.subTest(source=body, padding=padding):
                    self.assertEqual(group.code_evidence(source, "code.js"), source)
                    doc = group.inspect(dict(key="x", newPath="code.js"), {("x", "after"): source.encode()})
                    self.assertIn("useMe", doc.used)
                    self.assertEqual(
                        group.locate(doc, {"useme"}),
                        {"side": "after", "line": 1 + body.split("useMe")[0].count("\n")},
                    )

    def test_raw_token_contents_and_boundaries_still_change(self):
        for a, b in [
            ('useMe("a b");', 'useMe("a  b");'),
            ("useMe(\x60a b\x60);", "useMe(\x60a  b\x60);"),
            ("useMe(\x60a\n b\x60);", "useMe(\x60a\n  b\x60);"),
            ("useMe(/a b/);", "useMe(/a  b/);"),
            ("useMe(a + +b);", "useMe(a++ + b);"),
            ("useMe(a + +b);", "useMe(a + b);"),
            ("useMe(x);", "useMe(xx);"),
        ]:
            with self.subTest(before=a, after=b):
                item = dict(key="a", oldPath="a.js", newPath="a.js")
                doc = group.inspect(
                    item, {("a", "before"): a.encode(), ("a", "after"): (b + " // changed").encode()}
                )
                self.assertTrue(doc.changed)
                self.assertEqual({row[1] for row in doc.changed}, {2 if "\n" in b else 1})

    def test_token_rows_keep_duplicate_suffix_out_of_changed_evidence(self):
        before = "oldCall();\n" + "stopRetry();\n" * 400
        after = "/* comment */\nnewCall();\n" + "stopRetry();\n" * 400
        doc = group.inspect(
            dict(key="r", oldPath="x.ts", newPath="x.ts"),
            {("r", "before"): before.encode(), ("r", "after"): after.encode()},
        )
        self.assertEqual(doc.changed, [("after", 2, {"newcall"}), ("before", 1, {"oldcall"})])
        self.assertEqual(group.score(doc, {"stopretry"}), 2)
        for n in (0, 1, 50, 100):
            original = ("a();\n" * n) + "b();\n" + ("z();\n" * n)
            edited = ("a();\n" * n) + "// note\nc();\n/* note */\nd();\n" + ("z();\n" * n)
            for reverse in (False, True):
                first, last = (edited, original) if reverse else (original, edited)
                doc = group.inspect(
                    dict(key="r", oldPath="x.js", newPath="x.js"),
                    {("r", "before"): first.encode(), ("r", "after"): last.encode()},
                )
                self.assertEqual(
                    {(i, next(iter(terms))) for side, i, terms in doc.changed},
                    {(n + 1, "b"), (n + 2, "c"), (n + 4, "d")},
                )

    def test_literal_whitespace_line_uses_a_physical_anchor_and_keeps_the_owning_call(self):
        goals = [dict(id="s", terms=["msg"]), dict(id="v", terms=["validateInput"])]
        terms = group.vocabulary(goals)
        for old, new in [
            ("", "\n"),
            (" \n", "    \n"),
            ("\t\n", "  \n"),
            ("", "\u2028\n"),
            ("\u2029\n", "\u2028\n"),
        ]:
            for prefix, suffix in [("const msg = ", ";"), ("msg(", ");"), ("const msg: string = ", ";")]:
                for first in ["a", "a $" + "{value}", "a $" + "{\nvalue\n}"]:
                    for n in [0, 4300]:
                        lead = "const pad='" + "a" * n + "';\n"
                        a = (
                            lead
                            + prefix
                            + "\x60"
                            + first
                            + "\n"
                            + old
                            + "b\x60"
                            + suffix
                            + "\nvalidateInput(0); // note"
                        )
                        b = (
                            lead
                            + prefix
                            + "\x60"
                            + first
                            + "\n"
                            + new
                            + "b\x60"
                            + suffix
                            + "\nvalidateInput(1); // note"
                        )
                        with self.subTest(old=old, new=new, first=first, prefix=prefix, n=n):
                            doc = group.inspect(
                                dict(key="x", oldPath="file.ts", newPath="file.ts"),
                                {("x", "before"): a.encode(), ("x", "after"): b.encode()},
                            )
                            self.assertEqual(
                                group.locate(doc, terms["s"]),
                                {"side": "after", "line": 3 + first.count("\n")},
                            )
                            self.assertEqual(group.assign({"x": doc}, goals, {}, terms)["x"], {"s", "v"})
                            self.assertEqual(
                                group.locate(doc, terms["v"]), {"side": "after", "line": 1 + b.count("\n")}
                            )

    def test_hashbang_add_change_and_remove_even_when_a_later_comment_is_present(self):
        for name in ["app.js", "app.mjs", "app.cjs", "app.ts", "app.cts", "app.mts"]:
            for newline in ("\n", "\r\n"):
                for a, b, side in [("node", "bun", "after"), ("", "bun", "after"), ("node", "", "before")]:
                    with self.subTest(a=a, b=b, name=name, newline=newline):

                        def script(runtime):
                            return (
                                ("#!/usr/bin/env " + runtime + newline if runtime else "")
                                + "foo(); // note"
                                + newline
                            ).encode()

                        doc = group.inspect(
                            dict(key="s", oldPath=name, newPath=name),
                            {("s", "before"): script(a), ("s", "after"): script(b)},
                        )
                        self.assertEqual(group.locate(doc, {"node", "bun"}), {"side": side, "line": 1})
                        self.assertFalse(any("foo" in terms for _, _, terms in doc.changed))

    def test_no_false_change_when_only_one_side_parses_or_is_a_script(self):
        before = "const o = { /* note */ stopRetry: 1 };\nvalidateInput();\n"
        for name, last in [("f.ts", "const = ;"), ("f.ts", "/* unfinished"), ("f.md", "plain text")]:
            with self.subTest(name=name, last=last):
                doc = group.inspect(
                    dict(key="s", oldPath="f.ts", newPath=name),
                    {("s", "before"): before.encode(), ("s", "after"): (before + last).encode()},
                )
                self.assertTrue(doc.changed)
                self.assertEqual({i for _, i, _ in doc.changed}, {3})

    def test_comment_trivia_is_not_changed_code(self):
        for old, new in [
            ("invoke();\n// line\n", "invoke();\r\n// other\r\n"),
            ("foo();\r\n", "foo(); // note\n"),
            ("invoke();\n", "<!-- falseGoal()\ninvoke();\n"),
            ("invoke();\n", "\n--> falseGoal()\ninvoke();\n"),
            ("useMe();\n", "useMe();\n/* note\nbody */\n"),
        ]:
            with self.subTest(before=old, after=new):
                doc = group.inspect(
                    dict(key="s", oldPath="f.js", newPath="f.js"),
                    {("s", "before"): old.encode(), ("s", "after"): new.encode()},
                )
                self.assertEqual(doc.changed, [])
                self.assertNotIn("falsegoal", doc.signals)
        repeated = "stopRetry();\n" * 400
        doc = group.inspect(
            dict(key="s", oldPath="f.mjs", newPath="f.mjs"),
            {
                ("s", "before"): ("a();\n" + repeated + "b(); // note\n").encode(),
                ("s", "after"): ("c();\n" + repeated + "d(); // note\n").encode(),
            },
        )
        self.assertEqual({i for _, i, _ in doc.changed}, {1, 402})
        self.assertEqual(group.score(doc, {"stopretry"}), 2)

    def test_unaligned_repeated_blocks_are_not_changes(self):
        for extension in ("js", "cjs", "mjs", "ts", "cts", "mts"):
            for note in ("", " /* t */", " // t"):
                for block in [
                    "stopRetry();\n" * 200,
                    "stopRetry();\nidle();\n" * 120,
                    "stopRetry();\n" * 120 + "idle();\n" * 118,
                ]:
                    for a, b in [
                        ("a();\n" + block + "b();\n", "c();\n" + block + "d();\ne();\n"),
                        ("a();\n" + block + "b();\nx();\n", "c();\nw();\n" + block + "d();\n"),
                    ]:
                        for old, new in [(a, b), (b, a)]:
                            with self.subTest(ext=extension, note=note, length=len(old), rev=old == b):
                                key = "r." + extension
                                body = new.replace("stopRetry();", "stopRetry();" + note)
                                doc = group.inspect(
                                    dict(key="x", oldPath=key, newPath=key),
                                    {("x", "before"): old.encode(), ("x", "after"): body.encode()},
                                )
                                self.assertTrue(doc.changed)
                                self.assertEqual(group.score(doc, {"stopretry"}), 2)
                                self.assertFalse(
                                    any({"idle", "stopretry"} & terms for _, _, terms in doc.changed)
                                )
                                self.assertEqual(
                                    [(side, i) for side, i, _ in doc.changed if side == "after"],
                                    [
                                        ("after", i + 1)
                                        for i, line in enumerate(body.splitlines())
                                        if not line.startswith(("stopRetry", "idle"))
                                    ],
                                )
                                self.assertEqual(
                                    [(side, i) for side, i, _ in doc.changed if side == "before"],
                                    [
                                        ("before", i + 1)
                                        for i, line in enumerate(old.splitlines())
                                        if not line.startswith(("stopRetry", "idle"))
                                    ],
                                )

    def test_deleted_repeated_rows_are_changes(self):
        for k in [200, 1000]:
            a = "a();\n" + "stopRetry();\n" * k + "b();\n"
            b = "c();\n" + "stopRetry(); // note\n" * (k - 1) + "d();\ne();\n"
            doc = group.inspect(
                dict(key="x", oldPath="f.js", newPath="f.js"),
                {("x", "before"): a.encode(), ("x", "after"): b.encode()},
            )
            hits = [s for s, _, v in doc.changed if "stopretry" in v]
            self.assertEqual(hits, ["before"])

    def test_comment_line_terminators_and_actual_asi(self):
        for ext in ("js", "cjs", "mjs", "ts", "cts", "mts"):
            filename = "r." + ext

            def change(a, b):
                return group.inspect(
                    dict(key="x", oldPath=filename, newPath=filename),
                    {("x", "before"): a.encode(), ("x", "after"): b.encode()},
                )

            for eol in ("\u2028", "\u2029", "\r", "\r\u2028\u2029"):
                note = "/* falseGoal()" + eol + " x */"
                for part in [
                    "stopRetry();" + note,
                    note + "stopRetry();",
                    "stopRetry(" + note + ");",
                    "stopRetry();" + note + "idle();",
                ]:
                    with self.subTest(ext=ext, eol=eol, part=part):
                        old = part.replace(note, "") + "\nvalidateInput(0);\n"
                        new = part + "\nvalidateInput(1);\n"
                        doc = change(old, new)
                        self.assertEqual([(s, i) for s, i, _ in doc.changed], [("after", 2), ("before", 2)])
                        self.assertEqual(group.score(doc, {"stopretry"}), 2)
                        self.assertNotIn("falsegoal", doc.signals)
                for a, b in [
                    ("function run(){return value;}", "function run(){return " + note + "value;}"),
                    ("function* run(){yield value;}", "function* run(){yield " + note + "value;}"),
                    ("const label=\x60ab\x60;", "const label=\x60a" + eol + "b\x60; // note"),
                ]:
                    with self.subTest(ext=ext, eol=eol, b=b):
                        self.assertTrue(change(a, b).changed)

    def test_unmarked_multi_line_literals_preserve_blank_only_edits(self):
        for ext in ("js", "cjs", "mjs", "ts", "cts", "mts"):
            filename = "r." + ext
            for old, new in [("", "  \n"), ("", "\n"), (" \n", "\t\n"), (" \n", "\u2028\n")]:
                for head, tail in [
                    ("const msg = \x60a\n", "b\x60;"),
                    ("msg(\x60a\n", "b\x60);"),
                    ("const msg = \x60a $" + "{value}\n", "b\x60;"),
                ]:
                    for note in ("", " // note"):
                        with self.subTest(ext=ext, old=old, new=new, head=head, note=note):
                            left = head + old + tail + "\nvalidateInput(0);" + note + "\n"
                            right = head + new + tail + "\nvalidateInput(1);" + note + "\n"
                            doc = group.inspect(
                                dict(key="x", oldPath=filename, newPath=filename),
                                {("x", "before"): left.encode(), ("x", "after"): right.encode()},
                            )
                            goals = [dict(id="a", terms=["msg"]), dict(id="b", terms=["validateInput"])]
                            lex = group.vocabulary(goals)
                            self.assertEqual(group.locate(doc, lex["a"]), dict(side="after", line=2))
                            self.assertEqual(group.assign({"x": doc}, goals, {}, lex)["x"], {"a", "b"})
                            self.assertEqual(group.locate(doc, lex["b"]), dict(side="after", line=4))
            for sep in ("\n", "\r\n"):

                def make(padding):
                    return ("const msg = 'a\\" + sep + padding + "\\" + sep + "b';" + sep).encode()

                doc = group.inspect(
                    dict(key="x", oldPath=filename, newPath=filename),
                    {("x", "before"): make(" "), ("x", "after"): make("   ")},
                )
                with self.subTest(extension=ext, sep=sep):
                    self.assertTrue(any("msg" in row[2] for row in doc.changed))
                    self.assertEqual(group.locate(doc, {"msg"}), dict(side="after", line=2))

    def test_repeated_common_suffix_and_neutral_member_gaps(self):
        for x, y in [("aba", "baa"), ("abcba", "cbca"), ("cbaab", "abacb"), ("aababb", "ababab")]:
            a, b = x * 120, y * 120
            m = n = 0
            removed = added = 0
            for i, j, k, l in group.edit_ranges(a, b, True):
                self.assertEqual(a[m:i], b[n:k])
                removed += j - i
                added += l - k
                m, n = j, l
            self.assertEqual(a[m:], b[n:])
            self.assertEqual(len(a) - removed, len(b) - added)
            self.assertGreater(len(a) - removed, 100)
        for ext in ("js", "mjs", "cjs", "ts", "mts", "cts"):
            name = "f." + ext
            for value in [
                "obj.return @ (x);",
                "obj?.yield @ (x);",
                "async @ (x);",
                "const thing = {return @ (x) {}};",
            ]:
                with self.subTest(value=value, ext=ext):
                    a = value.replace("@", "")
                    b = value.replace("@", "/* mention\u2028hidden() */")
                    doc = group.inspect(
                        dict(key="x", oldPath=name, newPath=name),
                        {("x", "before"): a.encode(), ("x", "after"): b.encode()},
                    )
                    self.assertFalse(doc.changed)
                    self.assertNotIn("hidden", doc.signals)
            several = "obj.return @ (x);\n" * 7 + "function check() {return @ (y);}\n"
            doc = group.inspect(
                dict(key="x", oldPath=name, newPath=name),
                {
                    ("x", "before"): several.replace("@", "").encode(),
                    ("x", "after"): several.replace("@", "/* note\u2029x */").encode(),
                },
            )
            self.assertEqual({n for _, n, _ in doc.changed}, {8})
            groups = "obj.return @ (x);\n" * 14
            doc = group.inspect(
                dict(key="x", oldPath=name, newPath=name),
                {
                    ("x", "before"): groups.replace("@", "").encode(),
                    ("x", "after"): groups.replace("@", "/* note\u2029x */").encode(),
                },
            )
            self.assertFalse(doc.changed)

    def test_retained_topics_in_text_indexes_use_their_own_current_lines(self):
        goals = [dict(id="a", terms=["reopen"]), dict(id="b", terms=["reprint"])]
        vocabulary = group.vocabulary(goals)
        for name, old, new, first, second in [
            ("manual.txt", "reopen\n", "reopen\nreprint\n", 1, 2),
            ("Help.MD", "# Commands\n\n- reopen\n", "# Commands\n\n- reopen\n- reprint\n", 3, 4),
            ("index.markdown", "* `reopen`\r\n", "* `reopen`\r\n* `reprint`\r\n", 1, 2),
            ("sections.rst", "reopen\n", "reprint\nreopen\n", 2, 1),
        ]:
            with self.subTest(name=name):
                d = group.inspect(
                    dict(key="manual", oldPath=name, newPath=name),
                    {("manual", "before"): old.encode(), ("manual", "after"): new.encode()},
                )
                docs = {d.key: d}
                self.assertEqual(group.assign(docs, goals, {}, vocabulary)[d.key], {"a", "b"})
                for gid, line in (("a", first), ("b", second)):
                    self.assertEqual(group.locate(d, vocabulary[gid]), {"side": "after", "line": line})
                self.assertEqual(group.assign(docs, goals, {d.key: ["b"]}, vocabulary)[d.key], {"b"})

    def test_incidental_mentions_are_not_promoted_as_topic_entries(self):
        goals = [dict(id="a", terms=["reopen"]), dict(id="b", terms=["reprint"])]
        vocab = group.vocabulary(goals)
        for name, old, new in [
            ("code.ts", "reopen\n", "reopen\nreprint\n"),
            ("notes.txt", "Do not use reopen\n", "Do not use reopen\nreprint\n"),
            ("changes.md", "Example only\n- reopen\n", "Example only\n- reopen\n- reprint\n"),
            ("notes.md", "```\nreopen\n```\n", "```\nreopen\n```\nreprint\n"),
            ("topics.txt", "reopen\n", "reopen\nreprint is the only topic here\n"),
        ]:
            with self.subTest(name=name, body=old):
                d = group.inspect(
                    dict(key="doc", oldPath=name, newPath=name),
                    {("doc", "before"): old.encode(), ("doc", "after"): new.encode()},
                )
                self.assertEqual(group.assign({"doc": d}, goals, {}, vocab)["doc"], {"b"})
                self.assertEqual(
                    group.locate(d, vocab["b"]), {"side": "after", "line": len(new.splitlines())}
                )
        removed = group.inspect(
            dict(key="doc", oldPath="manual.md"), {("doc", "before"): b"reopen\nreprint\n"}
        )
        self.assertEqual(group.locate(removed, vocab["b"]), {"side": "before", "line": 2})
        binary = group.inspect(
            dict(key="doc", oldPath="manual.txt", newPath="manual.txt"),
            {("doc", "before"): b"\x00", ("doc", "after"): b"reopen\nreprint\n"},
        )
        self.assertEqual(group.locate(binary, vocab["a"]), {})

    def test_non_entries_and_untouched_indexes_keep_the_prior_weight(self):
        for name, before, after in [
            ("brief.md", "# reopen\n- start\n", "# reopen\n- start\n- reprint\n"),
            ("blob.md", "    reopen\n", "    reopen\n    reprint\n"),
            ("sample.md", "- " + chr(96) + "reopen\n", "- " + chr(96) + "reopen\n- reprint\n"),
            ("index.rst", "don't use\nreopen\n", "reopen\nreprint\n"),
            ("example.txt", "reopen\nreprint\n", "reopen\nreprint\n"),
            ("code.txt", "reopen()\n", "reopen()\nreprint\n"),
            ("code.txt", "reopen\n", "reopen\n" + chr(96) * 2 + "reprint" + chr(96) * 2 + "\n"),
            ("topics.tsx", "reopen\n", "reopen\nreprint\n"),
        ]:
            with self.subTest(name=name, old=before):
                doc = group.inspect(
                    dict(key="k", oldPath=name, newPath=name),
                    {("k", "before"): before.encode(), ("k", "after"): after.encode()},
                )
                self.assertEqual(group.score(doc, {"reopen"}), 2)
                self.assertFalse(doc.topics and "reopen" in doc.topics.retained)
        # The repeated row is explicitly new, so it keeps the changed-word score
        # even though a duplicate does not establish a distinct added topic.
        repeated = group.inspect(
            dict(key="k", oldPath="example.txt", newPath="example.txt"),
            {("k", "before"): b"reopen\n", ("k", "after"): b"reopen\n\nreopen\n"},
        )
        self.assertEqual(group.score(repeated, {"reopen"}), 6)
        self.assertEqual(group.locate(repeated, {"reopen"}), dict(side="after", line=3))
        self.assertIsNone(repeated.topics)
        # A retained topic can occur multiple times. Prefer its new edited occurrence.
        doc = group.inspect(
            dict(key="k", oldPath="alpha.md", newPath="alpha.md"),
            {("k", "before"): b"- reopen\n", ("k", "after"): b"- reopen\n- reprint\n- reopen\n"},
        )
        self.assertEqual(group.locate(doc, {"reopen"}), {"side": "after", "line": 3})

    def test_list_growth_does_not_elevate_an_old_topic_across_semantic_changes(self):
        for oldname, newname, old, new in [
            ("code.ts", "index.md", "reopen\n", "reopen\nreprint\n"),
            ("index.md", "code.ts", "reopen\n", "reopen\nreprint\n"),
            ("index.md", "index.md", "reopen\nrevert\n", "reopen\nreprint\n"),
            ("index.md", "index.md", "- reopen\n", "- reopen\n+ reprint\n"),
            ("index.md", "index.md", "- reopen\n", "- reopen\n- reprint(1)\n"),
            ("index.md", "index.md", "- reopen\n", "- reopen\n- reprint.\n"),
            ("index.txt", "index.txt", "reopen\nother\n", "reopen\n"),
        ]:
            with self.subTest(old=old, new=new, oldname=oldname, newname=newname):
                doc = group.inspect(
                    dict(key="a", oldPath=oldname, newPath=newname),
                    {("a", "before"): old.encode(), ("a", "after"): new.encode()},
                )
                self.assertEqual(group.score(doc, {"reopen"}), 2)
                self.assertIsNone(doc.topics)

    def test_standalone_topic_placeholders_do_not_override_flat_or_explicit_splits(self):
        # Use the normal publication path, independent from the frozen document case.
        self.stub("D01")
        spec = json.loads(self.stage.read_text())
        goal = spec["context"]["goals"][0]
        goal.update(title="重开", terms=["reopen"])
        spec["context"]["goals"].append(
            dict(goal, id="print", title="打印", terms=["reprint"], result="重新打印")
        )
        spec["files"] = [
            dict(key="doc", oldPath="actions.md", newPath="actions.md", before="old.md", after="new.md"),
            dict(key="ui", newPath="panel.js", after="panel.js"),
        ]
        (self.data / "old.md").write_text("# 动作\n\n- reopen\n")
        (self.data / "new.md").write_text("# 动作\n\n- reopen\n- reprint\n")
        (self.data / "panel.js").write_text("reopen();\n")
        for n, choice in enumerate(
            [{}, {"mode": "flat"}, {"mode": "separate", "placements": {"doc": ["print"]}}]
        ):
            spec["decision"] = choice
            self.stage.write_text(json.dumps(spec))
            result = group.run(self.stage, self.root / f"publication-{n}")
            with self.subTest(choice=choice):
                self.assertTrue(result["published"])
                self.assertFalse(result["questions"])
                plan = result["manifest"]["plan"]
                self.assertEqual(plan.get("preferFlat", False), n == 1)
                if n == 1:
                    self.assertEqual(plan["modules"], [])
                else:
                    ref = next(f["id"] for f in result["manifest"]["files"] if f["newPath"] == "actions.md")
                    modules = [m for m in plan["modules"] if ref in m["fileIds"]]
                    self.assertEqual(
                        {m["id"] for m in modules}, {"print"} if n == 2 else {goal["id"], "print"}
                    )
                    expected = {"print": 4, goal["id"]: 3}
                    for m in modules:
                        if n == 0:
                            self.assertIn(ref, m["sharedReasons"])
                        q = next(q for q in m["focus"] if q["fileId"] == ref)
                        self.assertEqual((q["side"], q["line"]), ("after", expected[m["id"]]))

    def test_expandable_index_requires_stable_peers_and_a_recognized_addition(self):
        def parse(src, dst):
            return group.inspect(
                dict(key="x", newPath="commands.md", oldPath="commands.md"),
                {("x", "before"): src.encode(), ("x", "after"): dst.encode()},
            )

        for old, new in [
            ("- reopen\n", "- reopen\n  - reprint\n"),
            ("# Commands\n- reopen\n", "# Flags\n- reopen\n- reprint\n"),
            ("- reopen\n", "- reopen\n\t- reprint\n"),
            ("reopen\n- run\n", "reopen\n- run\n- reprint\n"),
            ("- reopen\n- run\n", "- run\n- reopen\n- reprint\n"),
            ("- reopen\n- reopen\n", "- reopen\n- reprint\n"),
            ("  - reopen\n", "  - reopen\n   - reprint\n"),
            ("# reopen\n", "# reopen\n- reprint\n"),
            ("- reopen\n", "- reopen\n- \x60reprint\x60\x60\n"),
            ("  - reopen\n", "  - reopen\n  - reprint calls\n"),
            ("- reopen\n", "\t- reopen\n\t- reprint\n"),
            ("- reopen\n", "- reopen\n- reprint\n- do not use\n"),
        ]:
            with self.subTest(before=old, after=new):
                self.assertIsNone(parse(old, new).topics)
        goals = [
            dict(id="return", terms=["reopen", "restore", "resume"]),
            dict(id="print", terms=["reprint"]),
        ]
        spec = group.vocabulary(goals)
        d = parse("reopen\nrestore\nresume\n", "reopen\nrestore\nresume\nreprint\n")
        self.assertEqual(group.assign({"x": d}, goals, {}, spec)["x"], {"return", "print"})
        self.assertEqual(group.locate(d, spec["return"]), {"side": "after", "line": 1})
        self.assertEqual(group.locate(d, spec["print"]), {"side": "after", "line": 4})
        d = parse("reopen\nreprint\n", "reopen\nreprint\nother\n")
        self.assertEqual(group.assign({"x": d}, goals, {}, spec)["x"], {"return", "print"})
        self.assertEqual(group.assign({"x": d}, goals, {"x": ["return"]}, spec)["x"], {"return"})

    def test_topic_additions_need_exclusive_evidence_and_preserve_prior_owners(self):
        def doc(before, after):
            return group.inspect(
                dict(key="x", oldPath="panel.md", newPath="panel.md"),
                {("x", "before"): before.encode(), ("x", "after"): after.encode()},
            )

        goals = [
            dict(id="a", terms=["reopen", "help"]),
            dict(id="b", terms=["reprint", "recycle", "revisit", "help"]),
            dict(id="c", terms=["rewind"]),
        ]
        lex = group.vocabulary(goals)
        for addition in ["help", "unknown"]:
            d = doc(
                "reopen\nreprint\nrecycle\nrevisit\n", "reopen\nreprint\nrecycle\nrevisit\n" + addition + "\n"
            )
            self.assertEqual(group.assign({"x": d}, goals, {}, lex)["x"], {"b"})
        d = doc("reopen\nrewind\n", "reopen\nreprint\nrewind\n")
        self.assertEqual(group.assign({"x": d}, goals, {}, lex)["x"], {"a", "b", "c"})
        self.assertEqual(group.locate(d, lex["c"]), dict(side="after", line=3))
        self.assertEqual(group.assign({"x": d}, goals, {"x": ["b", "c"]}, lex)["x"], {"b", "c"})
        # Preserve the strong original owner with more than one match.
        d = doc("reprint\nrevisit\n", "reopen\nreprint\nrevisit\n")
        self.assertEqual(group.assign({"x": d}, goals, {}, lex)["x"], {"a", "b"})

    def test_peer_membership_does_not_hide_an_absent_goal_or_existing_overlap(self):
        self.stub("D01")
        spec = json.loads(self.stage.read_text())
        g = spec["context"]["goals"][0]
        g.update(terms=["reopen"])
        spec["context"]["goals"].append(
            dict(g, id="print", title="打印", terms=["reprint"], result="重新打印")
        )
        spec["context"]["claims"] = []
        spec["decision"] = {}
        index = group.inspect(
            dict(key="x", oldPath="m.md", newPath="m.md"),
            {("x", "before"): b"reopen\n", ("x", "after"): b"reopen\nreprint\n"},
        )
        action = group.inspect(dict(key="b", newPath="print.js"), {("b", "after"): b"reprint();\n"})
        for docs in ({"x": index}, {"x": index, "b": action}):
            with self.subTest(keys=list(docs)):
                _, owners, _, qs = group.resolve(spec, docs)
                self.assertEqual(len(qs), 1)
                self.assertEqual(qs[0].get("absentGoals"), [g["id"]])
                self.assertEqual(owners["x"], {"print"})
        spec["context"]["goals"].append(dict(g, id="undo", title="撤回", terms=["rewind"], result="撤回"))
        common = group.inspect(dict(key="a", newPath="common.js"), {("a", "after"): b"reopen(); rewind();\n"})
        _, owners, _, qs = group.resolve(spec, {"x": index, "a": common})
        self.assertEqual(len(qs), 1)
        self.assertEqual(qs[0].get("overlapSets"), [[g["id"], "undo"]])
        self.assertEqual(owners["x"], {"print"})

    def test_index_memberships_do_not_propagate_to_other_files(self):
        public = [dict(id="a", terms=["reopen"]), dict(id="b", terms=["reprint"])]
        old = b"type\nWidget\nreopen\n"
        doc = group.inspect(
            dict(key="x", oldPath="f.txt", newPath="f.txt"),
            {("x", "before"): old, ("x", "after"): old + b"reprint\n"},
        )
        action = group.inspect(dict(key="y", newPath="other.js"), {("y", "after"): b"Widget();"})
        # The old declaration regex also matches across the 'type' and 'Widget' rows.
        # The new index membership must remain local to the index.
        owners = group.assign({"x": doc, "y": action}, public, {}, group.vocabulary(public))
        self.assertEqual(owners["x"], {"a", "b"})
        self.assertEqual(owners["y"], {"b"})

    def test_peer_promotion_keeps_boundary_ambiguities_visible(self):
        self.stub("D01")
        spec = json.loads(self.stage.read_text())
        g = spec["context"]["goals"][0]
        g.update(terms=["reopen"])
        spec["context"]["goals"].append(
            dict(g, id="print", title="打印", terms=["reprint"], result="重新打印")
        )
        spec["context"]["claims"] = []
        spec["decision"] = {}
        d = group.inspect(
            dict(key="x", oldPath="panel.md", newPath="panel.md"),
            {("x", "before"): b"reopen\n", ("x", "after"): b"reopen\nreprint\n"},
        )
        common = group.inspect(
            dict(key="a", newPath="common.js"), {("a", "after"): b"reopen(); reprint();\n"}
        )
        docs = {"a": common, "x": d}
        goals, owners, _, qs = group.resolve(spec, docs)
        self.assertEqual(owners["x"], {g["id"], "print"})
        self.assertEqual(len(qs), 1)
        self.assertTrue(qs[0]["overlapSets"])
        for mode in ("combine", "separate", "flat"):
            spec["decision"] = dict(mode=mode)
            goals, owners, _, qs = group.resolve(spec, docs)
            self.assertFalse(qs)
            self.assertEqual(len(goals), {"combine": 1, "separate": 2, "flat": 0}[mode])

    def test_heading_list_layouts_only_promote_siblings(self):
        goals = [dict(id="a", terms=["reopen"]), dict(id="b", terms=["reprint"])]
        terms = group.vocabulary(goals)
        examples = [
            ("plain", "reopen\n", "reprint\n", 1),
            ("prepend", "reopen\n", "reprint\n", 2),
            ("dash", "- reopen\n", "- reprint\n", 1),
            ("star", "* reopen\n", "* reprint\n", 1),
            ("code marks", "+ `reopen`\n", "+ `reprint`\n", 1),
            ("dash spaces", "-   reopen\n", "-   reprint\n", 1),
            ("bullet mix", "* reopen\n", "- reprint\n", 0),
            ("code mix", "- reopen\n", "- `reprint`\n", 0),
            ("code reverse", "- `reopen`\n", "- reprint\n", 0),
            ("gap mix", "-   reopen\n", "- reprint\n", 0),
            ("gap code", "-     reopen\n", "-     reprint\n", 0),
            ("nested", "- reopen\n", "  - reprint\n", 0),
            ("paragraph", "reopen\n", "reprint and other\n", 0),
            ("call", "reopen\n", "reprint()\n", 0),
            ("code block", "    reopen\n", "    reprint\n", 0),
        ]
        headings = [
            ("single h1", "# reopen\n", "# reprint\n", 0),
            ("single h2", "## reopen\n", "## reprint\n", 0),
            ("established", "# other\n# reopen\n", "# reprint\n", 2),
            ("list beneath title", "# Actions\n- reopen\n", "- reprint\n", 2),
            ("title wording", "# reopen\n- other\n", "- reprint\n", 0),
            ("reverse", "## Actions\n# reopen\n", "# reprint\n", 0),
            ("mixed levels", "# Actions\n## reopen\n", "### reprint\n", 0),
            ("siblings code mix", "# Actions\n## `reopen`\n", "## reprint\n", 0),
            ("siblings gaps", "# Actions\n##   reopen\n", "## reprint\n", 0),
            ("H1 H2", "# Guide\n## reopen\n", "## reprint\n", 2),
            ("H1 H3", "# Guide\n### reopen\n", "### reprint\n", 2),
            ("H2 H3", "## Guide\n### reopen\n", "### reprint\n", 2),
            ("H5 H6", "##### Guide\n###### `reopen`\n", "###### `reprint`\n", 2),
        ]
        for extension in [".md", ".markdown", ".rst", ".txt"]:
            path = "index" + extension
            for label, old, addition, target in examples + headings:
                # Only Markdown formats imply Markdown heading structure.
                if extension in (".txt", ".rst") and (label, old, addition, target) in headings:
                    target = 0
                new = addition + old if label == "prepend" else old + addition
                doc = group.inspect(
                    dict(key="d", oldPath=path, newPath=path),
                    {("d", "before"): old.encode(), ("d", "after"): new.encode()},
                )
                with self.subTest(extension=extension, label=label):
                    got = group.assign({"d": doc}, goals, {}, terms)
                    self.assertEqual(got["d"], {"a", "b"} if target else {"b"})
                    if target:
                        self.assertEqual(group.locate(doc, terms["a"]), dict(side="after", line=target))
                    self.assertEqual(
                        group.locate(doc, terms["b"]),
                        dict(side="after", line=1 if label == "prepend" else len(new.splitlines())),
                    )
                    self.assertEqual(group.assign({"d": doc}, goals, {"d": ["b"]}, terms)["d"], {"b"})

    def test_parent_heading_is_stable_and_cannot_supply_a_membership(self):
        goals = [dict(id="a", terms=["reopen"]), dict(id="b", terms=["reprint"])]
        terms = group.vocabulary(goals)
        for old, new in [
            ("# Guide\n## reopen\n", "# Other\n## reopen\n## reprint\n"),
            ("# reopen\n## other\n", "# reopen\n## other\n## reprint\n"),
            ("# Guide\n## reopen\n", "# Guide\n## reopen\n# reprint\n"),
            ("## reopen\n### other\n", "## reopen\n### other\n### reprint\n"),
            ("# Guide\n## reopen\n", "# Guide\n## reprint\n## reopen()\n"),
        ]:
            with self.subTest(old=old, new=new):
                doc = group.inspect(
                    dict(key="d", oldPath="m.md", newPath="m.md"),
                    {("d", "before"): old.encode(), ("d", "after"): new.encode()},
                )
                self.assertFalse(doc.topics and "reopen" in doc.topics.retained)
                if "reopen()" not in new:
                    self.assertEqual(group.assign({"d": doc}, goals, {}, terms)["d"], {"b"})

    def test_shared_index_preserves_code_hints_within_the_usual_limit(self):
        self.stub("D01")
        spec = json.loads(self.stage.read_text())
        g = spec["context"]["goals"][0]
        g.update(terms=["reopen"])
        spec["context"]["goals"].append(
            dict(g, id="print", title="打印", terms=["reprint"], result="重新打印")
        )
        spec["context"]["claims"] = []
        spec["decision"] = {}
        files = []
        for i, fn in enumerate(["reopen"] * 4 + ["reprint"] * 4):
            name = "action" + str(i) + ".ts"
            files.append(dict(key="src" + str(i), newPath=name, after=name))
            (self.data / name).write_text(fn + "();\n")
        (self.data / "old").write_text("reopen\n")
        (self.data / "new").write_text("reopen\nreprint\n")
        for count in range(7):
            indexes = []
            for pos in range(count):
                name = "notes" + str(pos) + ".md"
                indexes.append(
                    dict(key="t" + str(pos), oldPath=name, newPath=name, before="old", after="new")
                )
            spec["files"] = indexes + files
            self.stage.write_text(json.dumps(spec))
            preview = group.run(self.stage, self.root / ("preview" + str(count)))["manifest"]
            paths = {f["id"]: f["newPath"] for f in preview["files"]}
            self.assertEqual(len(preview["plan"]["modules"]), 2)
            for i, block in enumerate(preview["plan"]["modules"]):
                with self.subTest(copies=count, group=i):
                    locations = [(paths[h["fileId"]], h["line"]) for h in block["focus"]]
                    self.assertEqual(len(locations), count + max(1, min(3, 5 - count)))
                    self.assertEqual(
                        [name for name, _ in locations if name.endswith(".ts")],
                        ["action" + str(4 * i + k) + ".ts" for k in range(max(1, min(3, 5 - count)))],
                    )
                    self.assertEqual(
                        [line for name, line in locations if name.endswith(".md")], [1 + i] * count
                    )
                    self.assertEqual(len(block.get("sharedReasons", {})), count)
                    for h in block["focus"]:
                        if paths[h["fileId"]].endswith(".md"):
                            self.assertIn("索引", h["question"])
                            self.assertIn(block["title"], h["question"])
                            self.assertIn("实现", h["question"])
                    self.assertFalse(block.get("pending"))

    def test_unstable_or_ambiguous_topic_shapes_cannot_promote(self):
        goals = [dict(id="a", terms=["reopen"]), dict(id="b", terms=["reprint"])]
        terms = group.vocabulary(goals)
        for before, after in [
            ("# Status\nreopen\n", "# Status\nreopen\nreprint\n"),
            ("# reopen\n# reopen\n", "# reopen\n# reopen\n# reprint\n"),
            ("- reopen\n- reopen\n", "- reopen\n- reopen\n- reprint\n"),
            ("# Guide\n## reopen\n## reopen\n", "# Guide\n## reopen\n## reopen\n## reprint\n"),
            ("- reopen\n- run\n", "- run\n- reopen\n- run\n- reprint\n"),
            ("- reopen\n- run\n", "- RUN\n- reopen\n- run\n- reprint\n"),
            ("- reopen\n", "- reopen\n- reprint\n- reprint\n"),
            ("   # Guide\n## reopen\n", "   # Guide\n## reopen\n## reprint\n"),
            ("# Guide\n  - reopen\n", "# Guide\n  - reopen\n  - reprint\n"),
        ]:
            doc = group.inspect(
                dict(key="x", oldPath="commands.md", newPath="commands.md"),
                {("x", "before"): before.encode(), ("x", "after"): after.encode()},
            )
            with self.subTest(before=before, after=after):
                self.assertIsNone(doc.topics)
                self.assertEqual(group.assign({"x": doc}, goals, {}, terms)["x"], {"b"})
                self.assertEqual(group.locate(doc, terms["b"])["side"], "after")

    def test_index_addition_keeps_the_original_behavior_and_rule_on_implementation(self):
        self.stub("D01")
        spec = json.loads(self.stage.read_text())
        a = spec["context"]["goals"][0]
        a.update(
            terms=["reopen"], when="重开一份关闭的记录", result="恢复最近保存状态", rule="先检查记录有效期"
        )
        b = dict(
            a,
            id="print",
            title="打印",
            terms=["reprint"],
            when="用户点击重印",
            result="重新打印一份记录",
            rule="先检查纸张设置",
        )
        spec["context"].update(goals=[a, b], claims=[])
        spec["decision"] = {}
        spec["files"] = [
            dict(key="d", oldPath="help.md", newPath="help.md", before="old", after="new"),
            dict(key="a", newPath="opening.ts", after="opening.ts"),
            dict(key="b", newPath="printing.ts", after="printing.ts"),
        ]
        for filename, content in [
            ("old", "- reopen\n"),
            ("new", "- reopen\n- reprint\n"),
            ("opening.ts", "reopen();\n"),
            ("printing.ts", "reprint();\n"),
        ]:
            (self.data / filename).write_text(content)
        self.stage.write_text(json.dumps(spec))
        result = group.run(self.stage, self.out)["manifest"]
        paths = {f["id"]: f["newPath"] for f in result["files"]}
        for i, (m, g) in enumerate(zip(result["plan"]["modules"], [a, b], strict=True)):
            with self.subTest(group=i):
                code, listing = m["focus"]
                self.assertTrue(paths[code["fileId"]].endswith(".ts"))
                for item in ("when", "result", "rule"):
                    self.assertIn(g[item], code["question"])
                self.assertEqual(paths[listing["fileId"]], "help.md")
                self.assertEqual(listing["line"], i + 1)
                self.assertNotIn(g["rule"], listing["question"])
                self.assertIn("help.md", m["sharedReasons"][listing["fileId"]])

    def test_index_direct_alignment_is_reserved_for_unique_exact_insertions(self):
        prefix = "# Commands\n"
        old = prefix + "- retry\n- reopen\n"
        new = prefix + "- refresh\n- retry\n- reprint\n- reopen\n- reset\n"

        def doc(before, after):
            return group.inspect(
                dict(key="x", oldPath="manual.md", newPath="manual.md"),
                {("x", "before"): before.encode(), ("x", "after"): after.encode()},
            )

        direct = doc(old, new)
        self.assertEqual(
            direct.topics.insertions,
            [("after", 2, {"refresh"}), ("after", 4, {"reprint"}), ("after", 6, {"reset"})],
        )
        self.assertEqual(direct.changed, direct.topics.insertions)
        self.assertEqual(direct.signals, group.words(new))
        self.assertEqual(direct.topics.retained, {"retry": 3, "reopen": 5})
        self.assertEqual(group.locate(direct, {"reopen"}), dict(side="after", line=5))
        for a, b in [
            (old, new.replace("- retry", "- retry  ")),
            (old, new.replace("\n", "\r\n")),
            (old.replace("\n", "\r\n"), new),
            (old + "\n", new),
            (old, new.replace("- reopen", "\n- reopen")),
            (old, new.replace("Commands", "Commands\t")),
        ]:
            with self.subTest(old=a, new=b):
                d = doc(a, b)
                self.assertIsNotNone(d.topics)
                self.assertIsNone(d.topics.insertions)
                self.assertEqual(d.signals, group.words(b))
        for a, b in [
            (old, new.replace("- retry", "- reopen")),
            (old, new.replace("- retry", "- Retry")),
            (old, new.replace("- reset", "- REOPEN")),
            (old, "- retry\n- reopen\n- reprint\n"),
            (old, new.replace("- reprint", "- reprint()")),
        ]:
            with self.subTest(new=b):
                self.assertIsNone(doc(a, b).topics)

    def test_index_without_separators_preserves_declarations_and_unicode_terms(self):
        before = "type\nWidget\n打开\nfaß\n"
        after = "type\nWidget\n关闭\n打开\nfaß\nÜbertragen\n"
        d = group.inspect(
            dict(key="x", oldPath="sample.txt", newPath="sample.txt"),
            {("x", "before"): before.encode(), ("x", "after"): after.encode()},
        )
        self.assertEqual(d.topics.insertions, [("after", 3, {"关闭"}), ("after", 6, {"übertragen"})])
        self.assertEqual((d.signals, d.defined, d.used), group.script_evidence(after, "sample.txt"))
        self.assertEqual(d.defined, {"Widget"})
        self.assertEqual(d.topics.retained["fass"], 5)
        self.assertTrue(group.locate(d, {"öffnen", "打开"}) == dict(side="after", line=4))

    def test_pure_index_without_term_does_not_supply_an_arbitrary_line(self):
        self.stub("D01")
        spec = json.loads(self.stage.read_text())
        a = spec["context"]["goals"][0]
        a.update(terms=["reopen"], when="选择重开", result="打开旧记录", rule="先检查记录有效期")
        b = dict(
            a,
            id="print",
            title="打印",
            terms=["notes", "md"],
            when="用户点击重印",
            result="重新打印记录",
            rule="先检查纸张",
        )
        goals = [a, b]
        lexicon = group.vocabulary(goals)
        for path, placement, expected in [
            ("notes.md", {}, {a["id"], b["id"]}),
            ("actions.md", {"d": [a["id"], b["id"]]}, {a["id"], b["id"]}),
            ("actions.md", {"d": [b["id"]]}, {b["id"]}),
        ]:
            docs = {}
            for key, filename, old, new in [
                ("d", path, b"reopen\n", b"reopen\nother\n"),
                ("a", "alpha.ts", b"", b"reopen();\n"),
                ("b", "beta.ts", b"", b"notes();\n"),
            ]:
                docs[key] = group.inspect(
                    dict(key=key, oldPath=filename, newPath=filename),
                    {(key, "before"): old, (key, "after"): new},
                )
            owners = group.assign(docs, goals, placement, lexicon)
            self.assertEqual(owners["d"], expected)
            modules = group.guide({}, goals, owners, lexicon, docs)["modules"]
            left, right = modules
            with self.subTest(path=path, placed=placement, expect="code first"):
                self.assertEqual([q["fileId"] for q in right["focus"]], ["b"])
                self.assertIn(b["rule"], right["focus"][0]["question"])
                self.assertIn(b["when"], right["focus"][0]["question"])
            if len(expected) == 2:
                with self.subTest(path=path, placed=placement, expect="pending only without evidence"):
                    self.assertTrue(right.get("pending"))
                    self.assertFalse(left.get("pending"))
                    self.assertIn("未找到", right["sharedReasons"]["d"])
                    self.assertIn(b["title"], right["sharedReasons"]["d"])
                    self.assertIn(path, right["sharedReasons"]["d"])
                    self.assertNotIn("第 2 行", right["sharedReasons"]["d"])
                    self.assertEqual([(q["fileId"], q["line"]) for q in left["focus"]], [("a", 1), ("d", 1)])
            with self.subTest(path=path, placed=placement, expect="lookup"):
                self.assertEqual(group.locate(docs["d"], lexicon[b["id"]]), {})
            lone = group.guide({}, [b], {"d": {b["id"]}}, lexicon, {"d": docs["d"]})["modules"][0]
            with self.subTest(path=path, placed=placement, expect="no invented address"):
                self.assertEqual(lone["focus"], [])
                self.assertTrue(lone["pending"])
                self.assertIn(b["rule"], lone["scope"])

    def test_unlocated_shared_indexes_do_not_consume_the_slot_for_code(self):
        self.stub("D01")
        a = json.loads(self.stage.read_text())["context"]["goals"][0]
        a.update(terms=["reopen"], rule="检查恢复期限", when="重开", result="恢复关闭的记录")
        b = dict(a, id="print", title="重印", terms=["reprint"], rule="核对纸张", result="重印记录")
        lexicon = group.vocabulary([a, b])
        for located in range(5):
            for unlocated in range(6):
                docs = {}
                owners = {}
                for idx in range(located + unlocated):
                    key = f"d{idx}"
                    old = b"reopen\n" if idx < located else b"another\n"
                    docs[key] = group.inspect(
                        dict(key=key, oldPath=key + ".md", newPath=key + ".md"),
                        {(key, "before"): old, (key, "after"): old + b"reprint\n"},
                    )
                    owners[key] = {a["id"], b["id"]}
                for idx in range(3):
                    key = f"c{idx + 1}"
                    docs[key] = group.inspect(
                        dict(key=key, newPath=key + ".ts"), {(key, "after"): b"reopen();\n"}
                    )
                    owners[key] = {a["id"]}
                (block,) = group.guide({}, [a], owners, lexicon, docs)["modules"]
                with self.subTest(located=located, missing=unlocated):
                    quota = max(1, min(3, 5 - located))
                    codes = ["c1", "c2", "c3"][:quota]
                    self.assertEqual(
                        [q["fileId"] for q in block["focus"]], codes + [f"d{i}" for i in range(located)]
                    )
                    self.assertEqual(len(block["sharedReasons"]), located + unlocated)
                    self.assertEqual(bool(block.get("pending")), unlocated > 0)
                    self.assertIn(a["rule"], block["focus"][0]["question"])
                    for i in range(located, located + unlocated):
                        self.assertIn("未找到", block["sharedReasons"][f"d{i}"])

    def test_peer_edit_ranges_have_same_changes_as_full_alignment(self):
        import difflib
        import itertools
        import random

        words = ("", "a", "A", "z")
        variants = [r for n in range(1, 5) for r in itertools.permutations(words, n)]
        variants += [("a", "a"), ("a", "z", "a"), ("", "a", ""), ("", "")]
        rng = random.Random(3317)

        def check(left, right):
            expect = [
                block[1:]
                for block in difflib.SequenceMatcher(None, left, right).get_opcodes()
                if block[0] != "equal"
            ]
            self.assertEqual(list(group.document_edits(left, right)), expect)

        for a, b in itertools.product(variants, repeat=2):
            check(a, b)
        for n in (197, 198, 199, 200, 201, 255, 1024):
            left = tuple(str(i) for i in range(n))
            for _ in range(10):
                right = list(left)
                p, q = sorted(rng.sample(range(n), 2))
                right[p:q] = reversed(right[p:q])
                right.insert(q, "insert")
                check(list(left), right)
                right.insert(n // 2, right[0])
                check(list(left), right)
            check(["repeated"] * n + ["a"], ["repeated"] * (n // 2) + ["a"] + ["repeated"] * (n // 2))

    def test_local_reader_preserves_bytes_and_rejects_invalid_components(self):
        nested = self.data / "nested folder"
        nested.mkdir()
        p = nested / "β.txt"
        p.write_bytes(b"\x00a\r\nb\n")
        self.assertEqual(pack.local(self.data, "nested folder/β.txt"), p.read_bytes())
        p.write_bytes(b"replacement")
        self.assertEqual(pack.local(self.data, "nested folder/β.txt"), b"replacement")
        (nested / "cycle").symlink_to(nested / "cycle")
        (self.data / "alias").symlink_to(nested, target_is_directory=True)
        (nested / "another").symlink_to(p)
        (nested / "dangling").symlink_to(self.root / "missing")
        os.mkfifo(nested / "pipe")
        for name in [
            "nested folder",
            "nested folder/β.txt/leaf",
            "nested folder/cycle",
            "alias/β.txt",
            "nested folder/../stage.json",
            "nested folder/another",
            "nested folder/dangling",
            "nested folder/pipe",
            "nested folder/absent",
        ]:
            with self.subTest(name=name), self.assertRaises((ValueError, OSError)):
                pack.local(self.data, name)
        external = self.root / "alias-to-root"
        external.symlink_to(self.data, target_is_directory=True)
        with self.assertRaises(ValueError):
            pack.local(external, "nested folder/β.txt")

    def test_open_checks_leaf_and_directory_even_after_preflight(self):
        from unittest.mock import patch

        original = os.open
        outside = self.root / "other"
        outside.mkdir()
        (outside / "x").write_bytes(b"unrelated")
        for swap in ("leaf", "ancestor", "different-inode"):
            with self.subTest(swap=swap):
                directory = self.data / swap
                directory.mkdir()
                leaf = directory / "x"
                leaf.write_bytes(b"ok")
                calls = []

                def change_on_open(path, flags, *args, **kwargs):
                    if Path(path).name == "x":
                        calls.append(flags)
                        if swap == "ancestor":
                            directory.rename(self.root / "moved")
                            directory.symlink_to(outside, target_is_directory=True)
                        else:
                            leaf.rename(self.root / ("old-" + swap))
                            if swap == "leaf":
                                leaf.symlink_to(outside / "x")
                            else:
                                leaf.write_bytes(b"different file")
                    return original(path, flags, *args, **kwargs)

                with patch.object(pack.os, "open", side_effect=change_on_open):
                    with self.assertRaises((ValueError, OSError)):
                        pack.local(self.data, swap + "/x")
                self.assertTrue(calls)
                self.assertTrue(calls[0] & (getattr(os, "O_NOFOLLOW_ANY", 0) | os.O_NOFOLLOW))
                self.assertEqual((outside / "x").read_bytes(), b"unrelated")

    def test_replaced_private_root_invalidates_the_batch(self):
        batch = pack.PrivateDirectory(self.data)
        (self.data / "item").write_bytes(b"before")
        self.assertEqual(batch.read("item"), b"before")
        self.data.rename(self.root / "moved-input")
        self.data.mkdir()
        (self.data / "item").write_bytes(b"other bytes")
        with self.assertRaises((ValueError, OSError)):
            batch.read("item")
        self.assertEqual(pack.local(self.data, "item"), b"other bytes")

    def test_no_descriptor_leak_when_file_identity_changes(self):
        from unittest.mock import patch

        leaf = self.data / "x"
        leaf.write_bytes(b"before")
        original = os.open
        handles = []

        def capture(*args, **kwargs):
            fd = original(*args, **kwargs)
            handles.append(fd)
            return fd

        with (
            patch.object(pack.os, "open", side_effect=capture),
            patch.object(pack.os, "fstat", side_effect=OSError("injected")),
        ):
            with self.assertRaises(OSError):
                pack.local(self.data, "x")
        self.assertTrue(handles)
        for fd in handles:
            with self.assertRaises(OSError):
                os.fstat(fd)
        self.assertEqual(pack.local(self.data, "x"), b"before")

    def test_one_batch_reads_fresh_bytes_and_rejects_a_replaced_parent(self):
        from unittest.mock import patch

        folder = self.data / "inside"
        folder.mkdir()
        leaf = folder / "p"
        leaf.write_bytes(b"original")
        held = pack.PrivateDirectory(self.data)
        self.assertEqual(held.read("inside/p"), b"original")
        leaf.write_bytes(b"edited")
        self.assertEqual(held.read("inside/p"), b"edited")
        leaf.rename(folder / "was")
        leaf.write_bytes(b"new file")
        self.assertEqual(held.read("inside/p"), b"new file")
        # Swap to a symlink that resolves to the very same file. An inode
        # equality check by itself cannot detect this substitution.
        orig = os.open

        def replace(name, *args, **kw):
            if Path(name).name == "p":
                folder.rename(self.data / "moved")
                folder.symlink_to(self.data / "moved", target_is_directory=True)
            return orig(name, *args, **kw)

        with patch.object(pack.os, "open", side_effect=replace):
            with self.assertRaises((ValueError, OSError)):
                held.read("inside/p")
        self.assertEqual(leaf.read_bytes(), b"new file")

    def test_nested_symlinks_and_invalid_batch_inputs_do_not_publish(self):
        self.stub("D03")
        spec = json.loads(self.stage.read_text())
        key = next(f["after"] for f in spec["files"] if f.get("after"))
        source = self.data / key
        saved = self.root / "held"
        source.rename(saved)
        source.symlink_to(saved)
        with self.assertRaises((ValueError, OSError)):
            group.run(self.stage, self.out)
        self.assertFalse(self.out.exists())
        source.unlink()
        saved.rename(source)
        group.run(self.stage, self.out)
        manifest = self.out / "manifest.json"
        manifest.rename(saved)
        manifest.symlink_to(saved)
        with self.assertRaises((ValueError, OSError)):
            pack.check(self.out)
        manifest.unlink()
        saved.rename(manifest)
        pack.check(self.out)

    def test_regular_root_and_system_temp_aliases(self):
        import sys

        if sys.platform != "darwin":
            self.skipTest("macOS system paths")
        for parent in [Path("/var/tmp"), Path("/tmp")]:
            with tempfile.TemporaryDirectory(dir=parent) as temp:
                base = Path(temp)
                target = base / "file"
                target.write_bytes(b"hello")
                self.assertEqual(pack.local(base, "file"), b"hello")
                (base / "loop").symlink_to(base)
                with self.assertRaises(ValueError):
                    pack.local(base / "loop", "file")

    def test_fallback_reader_pins_parents_and_releases_fds(self):
        from unittest.mock import patch

        nested = self.data / "abc" / "def"
        nested.mkdir(parents=True)
        (nested / "raw").write_bytes(b"ok\x00")
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "raw").write_bytes(b"bad")
        (nested / "alias").symlink_to(outside / "raw")
        normal = os.open
        for attack in (False, True):
            handles = []

            def tracked(name, *args, **kwargs):
                if attack and name == "def":
                    nested.rename(self.data / "relocated")
                    nested.symlink_to(outside, target_is_directory=True)
                fd = normal(name, *args, **kwargs)
                handles.append(fd)
                return fd

            with (
                patch.object(pack.os, "O_NOFOLLOW_ANY", 0, create=True),
                patch.object(pack.os, "open", side_effect=tracked),
            ):
                source = pack.PrivateDirectory(self.data)
                if attack:
                    with self.assertRaises((ValueError, OSError)):
                        source.read("abc/def/raw")
                else:
                    self.assertEqual(source.read("abc/def/raw"), b"ok\x00")
                    with self.assertRaises((ValueError, OSError)):
                        source.read("abc/def/alias")
            self.assertTrue(handles)
            for fd in handles:
                with self.assertRaises(OSError):
                    os.fstat(fd)

    def test_inflight_changes_stop_reads_and_release_descriptors(self):
        from unittest.mock import patch

        normal = os.fdopen
        for kind in ("append", "swap", "same-size"):
            src = self.data / kind
            src.write_bytes(b"one")
            seen = []

            def disrupt(fd, *args, **kwargs):
                seen.append(fd)
                if kind == "swap":
                    src.rename(self.data / "prior")
                    src.write_bytes(b"new")
                else:
                    tick = src.stat().st_mtime_ns + 1_000_000_000
                    src.write_bytes(b"two" if kind == "same-size" else b"changed")
                    os.utime(src, ns=(tick, tick))
                return normal(fd, *args, **kwargs)

            with (
                self.subTest(kind=kind),
                patch.object(pack.os, "fdopen", side_effect=disrupt),
                self.assertRaises((ValueError, OSError)),
            ):
                pack.local(self.data, kind)
            self.assertTrue(seen)
            for fd in seen:
                with self.assertRaises(OSError):
                    os.fstat(fd)

    def test_stage_and_answer_must_be_regular_files(self):
        self.stub("D03")
        original = self.root / "held"
        self.stage.rename(original)
        self.stage.symlink_to(original)
        with self.assertRaises((ValueError, OSError)):
            group.run(self.stage, self.out)
        self.assertFalse(self.out.exists())
        self.stage.unlink()
        original.rename(self.stage)
        link = self.data / "answer.json"
        link.symlink_to(self.stage)
        with self.assertRaises((ValueError, OSError)):
            pack.local(self.data, "answer.json")
        self.assertFalse(self.out.exists())

    def test_regular_files_are_unchanged_from_lstat_to_delivery(self):
        from unittest.mock import patch

        raw = self.data / "original"
        for point in ("open", "last-fstat"):
            with self.subTest(point=point):
                raw.write_bytes(b"one")
                normal_open, normal_stat = os.open, os.fstat
                seen = []

                def mutate():
                    tick = raw.stat().st_mtime_ns + 1_000_000_000
                    raw.write_bytes(b"two")
                    os.utime(raw, ns=(tick, tick))

                def enter(name, *args, **kw):
                    if Path(name).name == raw.name and point == "open":
                        mutate()
                    return normal_open(name, *args, **kw)

                def observe(fd):
                    meta = normal_stat(fd)
                    if os.path.samestat(meta, os.stat(raw)):
                        seen.append(fd)
                        if len(seen) == 2 and point == "last-fstat":
                            mutate()
                    return meta

                with (
                    patch.object(pack.os, "open", side_effect=enter),
                    patch.object(pack.os, "fstat", side_effect=observe),
                ):
                    with self.assertRaises((ValueError, OSError)):
                        pack.local(self.data, raw.name)
                self.assertEqual(raw.read_bytes(), b"two")
                for fd in set(seen):
                    with self.assertRaises(OSError):
                        os.fstat(fd)

    def test_same_inode_link_after_open_is_rejected(self):
        from unittest.mock import patch

        parent = self.data / "parent"
        parent.mkdir()
        (parent / "source").write_bytes(b"before")
        normal_fdopen = os.fdopen

        def swap(*args, **kw):
            parent.rename(self.data / "moved")
            parent.symlink_to(self.data / "moved", target_is_directory=True)
            return normal_fdopen(*args, **kw)

        with patch.object(pack.os, "fdopen", side_effect=swap), self.assertRaises((ValueError, OSError)):
            pack.local(self.data, "parent/source")
        self.assertEqual((parent / "source").read_bytes(), b"before")

    def test_publication_rejects_new_parent_at_same_path(self):
        from unittest.mock import patch

        self.stub("D03")
        parent = self.root / "publish"
        parent.mkdir()
        original = pack.verify_copy

        def relocate(*args, **kw):
            result = original(*args, **kw)
            parent.rename(self.root / "relocated")
            parent.mkdir()
            return result

        with (
            patch.object(pack, "verify_copy", side_effect=relocate),
            self.assertRaisesRegex(ValueError, "Output parent changed"),
        ):
            group.run(self.stage, parent / "output")
        self.assertFalse((parent / "output").exists())
        self.assertFalse((self.root / "relocated/output").exists())

    def test_example_verbatim_and_flat(self):
        doc = (SKILL / "references/example.md").read_text()
        code = re.findall(r"\x60{3}(?:ts|json)\n(.*?)\x60{3}", doc, re.S)
        for data, name in zip(code, ("old.txt", "new.txt", "stage.json"), strict=True):
            (self.data / name).write_text(data)
        report = self.cli("group", self.stage, self.out)
        self.assertEqual(self.cli("pack", "check", self.out)["snapshotId"], report["snapshotId"])
        plan = pack.check(self.out)["plan"]
        self.assertEqual(len(plan["modules"]), 1)
        m = plan["modules"][0]
        self.assertEqual((m["importance"], m["focus"][0]["side"], m["focus"][0]["line"]), ("low", "after", 1))
        spec = json.loads(self.stage.read_bytes())
        spec["decision"] = {"mode": "flat"}
        self.stage.write_bytes(pack.encode(spec))
        other = self.root / "flat"
        self.assertEqual(report["snapshotId"], self.cli("group", self.stage, other)["snapshotId"])
        self.assertEqual(pack.check(other)["plan"]["modules"], [])
        self.assertTrue(pack.check(other)["plan"]["preferFlat"])
        self.assertEqual(self.out.stat().st_mode & 0o077, 0)

    def test_actual_cli_pauses_then_preserves_decision(self):
        for name, reply in cohort("dev", "responses").items():
            with self.subTest(case=name):
                case = self.stub(name)
                dest = self.root / name
                result = self.cli("group", self.stage, dest, code=2)
                self.assertFalse(result["published"])
                self.assertFalse(dest.exists())
                q = result["questions"][0]
                self.assertTrue(q["files"] and q["reason"] and q["prompt"])
                self.assertEqual(set(q["options"]), {"separate", "combine", "flat"})
                spec = copy.deepcopy(case["stage"])
                spec["decision"] = dict(spec.get("decision", {}), **reply)
                self.stage.write_bytes(pack.encode(spec))
                self.cli("group", self.stage, dest)
                manifest = pack.check(dest)
                expected = cohort("dev", "truth")[name]
                score, _ = case_score(case, expected, manifest, result["questions"])
                self.assertFalse(score["errors"], score)
                again = group.run(self.stage, self.root / (name + "-again"))
                self.assertEqual(again["questions"], [])
                self.assertEqual(again["manifest"], manifest)

    def test_revision_is_only_a_candidate(self):
        self.stub("D03")
        original = group.run(self.stage, self.out)["manifest"]
        draft = self.out / "draft.json"
        draft.write_bytes(pack.encode(original))
        plan = copy.deepcopy(original["plan"])
        plan.update(parentRevision=plan["revision"], revision=plan["revision"] + 1)
        update = self.root / "new-plan.json"
        update.write_bytes(pack.encode(plan))
        candidate = self.root / "candidate"
        self.cli("pack", "revise", draft, update, candidate)
        self.assertEqual(pack.check(candidate)["plan"], plan)
        self.assertEqual(pack.check(self.out), original)
        self.assertEqual(draft.read_bytes(), pack.encode(original))
        for section, value in (
            ("title", "replacement"),
            ("importance", "wrong"),
            ("fileIds", []),
            ("focus", []),
        ):
            amended = copy.deepcopy(plan)
            amended["modules"][0][section] = value
            update.write_bytes(pack.encode(amended))
            with self.assertRaises(ValueError):
                pack.revise(draft, update, self.root / "invalid")
            self.assertFalse((self.root / "invalid").exists())

    def test_manifest_and_blob_fail_closed(self):
        self.stub("D03")
        original = group.run(self.stage, self.out)["manifest"]
        manifest = self.out / "manifest.json"
        for patch in (
            {"fileIds": ["ghost"]},
            {
                "focus": [
                    {
                        "id": "q",
                        "question": "?",
                        "line": 10**6,
                        "fileId": original["plan"]["modules"][0]["fileIds"][0],
                        "side": "after",
                    }
                ]
            },
            {"exec": "command"},
        ):
            body = copy.deepcopy(original)
            body["plan"]["modules"][0].update(patch)
            manifest.write_bytes(pack.encode(body))
            with self.assertRaises(ValueError):
                pack.check(self.out)
        manifest.write_bytes(pack.encode(original))
        blob = next((self.out / "blobs").iterdir())
        expected = blob.read_bytes()
        blob.write_bytes(expected + b"!")
        with self.assertRaisesRegex(ValueError, "hash"):
            pack.check(self.out)
        with self.assertRaises(ValueError):
            group.run(self.stage, self.out)
        self.assertEqual(blob.read_bytes(), expected + b"!")

    def test_unsafe_paths_and_symlinks(self):
        for p in ("../secret", "/tmp/hello", "a/../../b", "a//b", "a\\b", "c:\n", "\u202efoo", "~/.zshrc"):
            with self.assertRaises(ValueError):
                pack.local(self.data, p)
        original = self.root / "original"
        original.write_text("untouched")
        (self.data / "link").symlink_to(original)
        (self.data / "other").symlink_to(self.root, target_is_directory=True)
        for p in ["link", "other/original"]:
            with self.assertRaises(ValueError):
                pack.local(self.data, p)
        os.mkfifo(self.data / "fifo")
        with self.assertRaises(ValueError):
            pack.local(self.data, "fifo")
        self.stub("D03")
        group.run(self.stage, self.out)
        (self.out / "blobs").rename(self.root / "outside")
        (self.out / "blobs").symlink_to(self.root / "outside", target_is_directory=True)
        with self.assertRaises(ValueError):
            pack.check(self.out)
        self.assertEqual(original.read_text(), "untouched")

    def test_incremental_answers_keep_prior_owners(self):
        spec = self.stub("D15")["stage"]
        a, b = [g["id"] for g in spec["context"]["goals"]]
        decided = {"k1": [b]}
        spec["decision"] = {"placements": decided}
        spec["context"]["claims"] = [
            {"relation": r, "sourceId": spec["context"]["sources"][0]["id"]} for r in ("separate", "combine")
        ]
        self.stage.write_bytes(pack.encode(spec))
        paused = group.run(self.stage, self.out, respond=lambda qs: {"mode": "separate"})
        self.assertFalse(paused["published"])
        self.assertEqual(paused["decision"]["placements"], decided)
        self.assertFalse(self.out.exists())
        self.assertIn("shared/slot.ts", paused["questions"][0]["files"])
        (self.data / "partial.json").write_bytes(pack.encode({"mode": "separate"}))
        self.assertEqual(self.cli("group", self.stage, self.out, "--answer", "partial.json", code=2), paused)
        (self.data / "more.json").write_bytes(pack.encode({"mode": "separate", "placements": {"k3": [a, b]}}))
        self.cli("group", self.stage, self.root / "answered", "--answer", "more.json")
        self.assertFalse(self.out.exists())
        filled = group.run(
            self.stage, self.out, respond=lambda qs: {"mode": "separate", "placements": {"k3": [a, b]}}
        )
        m = filled["manifest"]
        self.assertEqual(m, pack.check(self.root / "answered"))
        fid = next(
            f["id"]
            for f in m["files"]
            if f["newPath"] == next(x["newPath"] for x in spec["files"] if x["key"] == "k1")
        )
        self.assertEqual([g["id"] for g in m["plan"]["modules"] if fid in g["fileIds"]], [b])
        for reply in ({"mode": "flat"}, {"mode": "combine"}, {"placements": {"k1": [a]}}):
            dest = self.root / "denied"
            result = group.run(self.stage, dest, respond=lambda qs: reply)
            self.assertFalse(result["published"])
            self.assertFalse(dest.exists())
            self.assertEqual(result["decision"]["placements"], decided)
        for mode in ("flat", "combine"):
            result = group.run(
                self.stage, self.root / mode, respond=lambda q: {"mode": mode, "replace": True}
            )
            self.assertEqual(len(result["manifest"]["plan"]["modules"]), int(mode == "combine"))

    def test_shared_nontext_and_missing_reason(self):
        spec = self.stub("D14")["stage"]
        both = [g["id"] for g in spec["context"]["goals"]]
        spec["decision"]["placements"]["k3"] = both
        self.stage.write_bytes(pack.encode(spec))
        m = group.run(self.stage, self.out)["manifest"]
        f = next(f for f in m["files"] if (f["newPath"] or "").endswith(".bin"))
        for g in m["plan"]["modules"]:
            self.assertTrue(g["pending"])
            self.assertTrue(g["sharedReasons"][f["id"]])
            self.assertFalse(any(q["fileId"] == f["id"] for q in g["focus"]))
        m["plan"]["modules"][1]["sharedReasons"] = {}
        (self.out / "manifest.json").write_bytes(pack.encode(m))
        with self.assertRaises(ValueError):
            pack.check(self.out)

    def test_mixed_binary_is_metadata_only(self):
        spec = self.stub("D03")["stage"]
        f = spec["files"][0]
        f["before"] = "formerly.txt"
        f["oldPath"] = f["newPath"]
        (self.data / "formerly.txt").write_bytes(b"\0")
        self.stage.write_bytes(pack.encode(spec))
        stage, blobs = pack.read_stage(self.stage)
        doc = group.inspect(stage["files"][0], blobs)
        self.assertTrue(doc.signals)
        self.assertFalse(doc.changed)
        m = group.run(self.stage, self.out)["manifest"]
        fid = m["files"][0]["id"]
        target = next(g for g in m["plan"]["modules"] if fid in g["fileIds"])
        target["focus"].append(dict(id="bad", question="cannot jump", fileId=fid, side="after", line=1))
        (self.out / "manifest.json").write_bytes(pack.encode(m))
        with self.assertRaises(ValueError):
            pack.check(self.out)

    def test_single_file_rule_and_no_empty_anchor(self):
        spec = self.stub("D04")["stage"]
        spec["decision"] = {"mode": "separate"}
        for g in spec["context"]["goals"]:
            g["rule"] = "one visible item"
        self.stage.write_bytes(pack.encode(spec))
        m = group.run(self.stage, self.out)["manifest"]
        for g in m["plan"]["modules"]:
            self.assertTrue(any("one visible item" in q["question"] for q in g["focus"]))
        q = m["plan"]["modules"][0]["focus"][0]
        q.pop("line")
        q.pop("side")
        (self.out / "manifest.json").write_bytes(pack.encode(m))
        with self.assertRaises(ValueError):
            pack.check(self.out)

    def test_incomplete_replacement_requires_all_prior_choices_and_no_new_questions(self):
        spec = self.stub("D15")["stage"]
        a, b = [g["id"] for g in spec["context"]["goals"]]
        spec["decision"] = {"mode": "separate", "placements": {"k1": [b]}}
        self.stage.write_bytes(pack.encode(spec))
        for change in (
            {},
            {"placements": {"k3": [a]}},
            {"mode": "separate", "placements": {"k1": [b]}},
            {"mode": "separate", "placements": {"k3": [a]}},
        ):
            reply = {"replace": True, **change}
            state = group.run(self.stage, self.out, respond=lambda q, r=reply: r)
            self.assertFalse(self.out.exists())
            self.assertFalse(state["published"])
            self.assertEqual(state["decision"], spec["decision"])
            self.assertTrue(state["questions"][0]["allowReplace"])
        valid = {"replace": True, "mode": "separate", "placements": {"k1": [a], "k3": [a, b]}}
        self.assertTrue(group.run(self.stage, self.out, respond=lambda q: valid)["published"])

    def test_unfinished_draft_cannot_acquire_more_gaps(self):
        self.stub("D03")
        m = group.run(self.stage, self.out)["manifest"]
        g, h = m["plan"]["modules"]
        fid = next(iter(h["sharedReasons"]))
        g["importance"] = ""
        h["sharedReasons"][fid] = ""
        h["pending"] = True
        draft = self.out / "draft.json"
        draft.write_bytes(pack.encode(m))
        update = self.root / "candidate.json"
        for variant in ("blank", "duplicate", "unrelated", "erase"):
            plan = copy.deepcopy(m["plan"])
            plan.update(revision=2, parentRevision=1)
            left, right = plan["modules"]
            if variant == "blank":
                left["focus"].append(dict(id="new", fileId=fid, question="no anchor"))
            elif variant == "duplicate":
                right["sharedReasons"][fid] = left["sharedReasons"][fid]
            elif variant == "unrelated":
                right["pending"] = False
                right["focus"].append({**right["focus"][0], "id": "unrelated"})
            else:
                right["pending"] = False
            update.write_bytes(pack.encode(plan))
            with self.assertRaises(ValueError):
                pack.revise(draft, update, self.root / variant)
            self.assertFalse((self.root / variant).exists())
        right["pending"] = True
        right["sharedReasons"][fid] = "核对关闭后的取消行为"
        update.write_bytes(pack.encode(plan))
        pack.revise(draft, update, self.root / "allowed")
        self.assertEqual(pack.check(self.root / "allowed", complete=False)["plan"], plan)

    def test_feature_delivery_and_workspace_isolation(self):
        spec = self.stub("D03")["stage"]
        outcome = {"title": "购物车结算", "summary": "改变数量后立即更新金额。"}
        for g in spec["context"]["goals"]:
            g["feature"] = outcome
        self.stage.write_bytes(pack.encode(spec))
        desk = self.root / "workspace"
        desk.mkdir()
        out = desk / ".prouse" / "checkout"
        manifest = group.run(self.stage, out)["manifest"]
        self.assertEqual(pack.check(out), manifest)
        self.assertGreater(len(manifest["plan"]["modules"]), 1)
        self.assertTrue(all(m["feature"] == outcome for m in manifest["plan"]["modules"]))
        self.assertEqual({p.name for p in desk.iterdir()}, {".prouse"})
        self.assertEqual((out.parent / ".gitignore").read_text(), "*\n")
        self.assertEqual(out.parent.stat().st_mode & 0o077, 0)
        with self.assertRaises(ValueError):
            group.run(self.stage, out)
        self.assertEqual(group.run(self.stage, out.parent / "again")["manifest"], manifest)
        (out / "draft.json").write_bytes(pack.encode(manifest))
        next_plan = copy.deepcopy(manifest["plan"])
        next_plan.update(parentRevision=1, revision=2)
        next_plan["modules"][0]["feature"] = dict(outcome, title="another")
        changes = self.root / "revised.json"
        changes.write_bytes(pack.encode(next_plan))
        with self.assertRaises(ValueError):
            pack.revise(out / "draft.json", changes, self.root / "overwritten")

    def test_workspace_only_uses_own_ignored_folder(self):
        self.stub("D03")
        destination = self.root / ".prouse"
        destination.mkdir(mode=0o700)
        ignore = destination / ".gitignore"
        ignore.write_text("keep\n")
        for path in (destination / "x", destination / "nested" / "x", destination / ".hidden"):
            with self.assertRaises(ValueError):
                group.run(self.stage, path)
        self.assertEqual(ignore.read_text(), "keep\n")
        ignore.unlink()
        external = self.root / "external"
        external.write_text("*\n")
        ignore.symlink_to(external)
        with self.assertRaises(ValueError):
            group.run(self.stage, destination / "unsafe")
        self.assertFalse((destination / "unsafe").exists())
        self.assertEqual(external.read_text(), "*\n")
        ignore.unlink()
        destination.chmod(0o755)
        with self.assertRaises(ValueError):
            group.run(self.stage, destination / "unsafe")

    def test_feature_evidence_and_related_files(self):
        spec = self.stub("D01")["stage"]
        goal = spec["context"]["goals"][0]
        goal.update(terms=["checkout"], feature={"title": "结算", "summary": "确认付款。"})
        spec["files"] = []
        for i in range(8):
            name = f"checkout{i}.ts"
            spec["files"].append(dict(key=f"f{i}", newPath=name, after=name))
            (self.data / name).write_text(f"checkout({i});\n")
        self.stage.write_bytes(pack.encode(spec))
        original = group.run(self.stage, self.out)["manifest"]
        mod = original["plan"]["modules"][0]
        self.assertEqual(len(mod["focus"]), 6)
        ids = mod["fileIds"]
        first = mod["focus"][0]
        others = [fid for fid in ids if fid != first["fileId"]][:2]
        first["relatedFileIds"] = others
        (self.out / "manifest.json").write_bytes(pack.encode(original))
        self.assertEqual(pack.check(self.out), original)
        for value in ([others[0], others[0]], ["other"], [first["fileId"]], "not-a-list"):
            first["relatedFileIds"] = value
            (self.out / "manifest.json").write_bytes(pack.encode(original))
            with self.assertRaises(ValueError):
                pack.check(self.out)
        for value in ("", "x" * 65, "line\nbreak", " padded "):
            goal["feature"]["title"] = value
            self.stage.write_bytes(pack.encode(spec))
            with self.assertRaises(ValueError):
                group.run(self.stage, self.root / "invalid")

    def test_feature_boundary_and_supplement(self):
        spec = self.stub("D03")["stage"]
        goals = spec["context"]["goals"]
        f = {"title": "结算", "summary": "重算优惠。"}
        for g in goals:
            g["feature"] = f.copy()
        for patch in ({"summary": "不同描述。"}, {"summary": "分段\u2028内容"}):
            goals[-1]["feature"] = {**f, **patch}
            self.stage.write_bytes(pack.encode(spec))
            with self.assertRaises(ValueError):
                group.run(self.stage, self.root / "invalid")
        goals[-1]["feature"] = f
        spec["decision"] = {"mode": "combine"}
        self.stage.write_bytes(pack.encode(spec))
        manifest = group.run(self.stage, self.out)["manifest"]
        mod, = manifest["plan"]["modules"]
        self.assertEqual(mod["feature"], f)
        base = self.out / "draft.json"
        plan = self.root / "next.json"
        for i, (pending, links, accept) in enumerate([
            (False, None, False), (False, [], False), (True, [], True), (True, None, True)
        ]):
            current = copy.deepcopy(manifest)
            block = current["plan"]["modules"][0]
            block["pending"] = pending
            q = block["focus"][0]
            if links is not None:
                q["relatedFileIds"] = links
            base.write_bytes(pack.encode(current))
            q["relatedFileIds"] = [k for k in block["fileIds"] if k != q["fileId"]][:1]
            current["plan"].update(revision=2, parentRevision=1)
            plan.write_bytes(pack.encode(current["plan"]))
            out = self.root / ".prouse" / f"revision-{i}"
            if accept:
                pack.revise(base, plan, out)
                self.assertEqual(pack.check(out)["plan"], current["plan"])
            else:
                with self.assertRaises(ValueError):
                    pack.revise(base, plan, out)

    def test_workspace_case_variants_are_not_alternate_output_routes(self):
        self.stub("D03")
        for name in (".PrOUse/test", ".PROUSE/extra/test", ".prouse/.prouse/test"):
            with self.assertRaises(ValueError):
                group.run(self.stage, self.root / name)
        self.assertFalse((self.root / ".prouse").exists())

    def test_new_feature_rejects_ambiguous_labels_and_invisible_characters(self):
        spec = self.stub("D03")["stage"]
        a, b = spec["context"]["goals"][:2]
        b["title"] = "ＰＡＹ"
        for name in ("Pay", "pay\u200b", "p\u2800ay", "p\u3000ay", "..."):
            a["feature"] = dict(title=name, summary="确认支付。")
            self.stage.write_bytes(pack.encode(spec))
            with self.assertRaises(ValueError):
                group.run(self.stage, self.out)
            self.assertFalse(self.out.exists())

    def test_linked_files_map_keys_without_leaving_invalid_workspace_output(self):
        header = dict(title="价格计算", sourceLabel="本机", beforeLabel="old", afterLabel="new")
        files = [dict(key=x, newPath=x+".ts") for x in ("a", "b")]
        data = {(k, "after"): k.encode() for k in ("a", "b")}
        hint = dict(id="q", fileId="a", relatedFileIds=["a"], question="结果是否更新？",
                    rationale="金额变更", side="after", line=1)
        mod = dict(id="sum", title="求和", importance="high", fileIds=["a", "b"], focus=[hint], pending=True)
        spec = dict(header, files=files, plan=dict(revision=1, modules=[mod]))
        dest = self.root / ".prouse" / "new"
        for links in (["a"], ["not-known"], [[]], ["b", "b"]):
            hint["relatedFileIds"] = links
            with self.assertRaises(ValueError):
                pack.build(spec, data, dest)
            self.assertFalse(dest.parent.exists())
        hint["relatedFileIds"] = ["b"]
        dest.parent.symlink_to(self.data, target_is_directory=True)
        with self.assertRaises(ValueError):
            pack.build(spec, data, dest)
        self.assertFalse((self.data / ".gitignore").exists())
        dest.parent.unlink()
        draft = pack.build(spec, data, dest)
        question = draft["plan"]["modules"][0]["focus"][0]
        self.assertEqual(question["relatedFileIds"], [draft["files"][1]["id"]])
        base = dest / "draft.json"
        base.write_bytes(pack.encode(draft))
        question["relatedFileIds"] = []
        draft["plan"].update(revision=2, parentRevision=1)
        new = self.root / "clear.json"
        new.write_bytes(pack.encode(draft["plan"]))
        with self.assertRaises(ValueError):
            pack.revise(base, new, self.root / "unexpected")

    def test_explicit_six_ordinary_plus_shared_and_combine_fallback(self):
        spec = self.stub("D01")["stage"]
        goals = spec["context"]["goals"]
        g = goals[0]
        g.update(terms=["reopen"], feature=dict(title="共享调度", summary="重新打开和打印时复用调度。"))
        goals.append(dict(g, id="print", title="打印", terms=["reprint"], result="重新打印"))
        spec["context"]["claims"] = []
        spec["decision"] = {}
        spec["files"] = []
        for i, fn in enumerate(["reopen"] * 8 + ["reprint"] * 8):
            name = f"action{i}.ts"
            spec["files"].append(dict(key=f"src{i}", newPath=name, after=name))
            (self.data / name).write_text(fn + "();\n")
        (self.data / "old").write_text("reopen\n")
        (self.data / "new").write_text("reopen\nreprint\n")
        for i in range(3):
            name = f"shared{i}.md"
            spec["files"].append(dict(key=f"s{i}", oldPath=name, newPath=name, before="old", after="new"))
        self.stage.write_bytes(pack.encode(spec))
        groups = group.run(self.stage, self.root / ".prouse" / "started")["manifest"]["plan"]["modules"]
        self.assertEqual(len(groups), 2)
        for block in groups:
            shared = set(block["sharedReasons"])
            targets = {q["fileId"] for q in block["focus"] if q.get("line")}
            self.assertEqual((len(shared),len(targets - shared)), (3,6))
            self.assertTrue(shared <= targets)
        spec["decision"] = {"mode": "combine"}
        goals[1]["feature"] = dict(g["feature"], title="打印单据")
        for i in range(2):
            self.stage.write_bytes(pack.encode(spec))
            result = group.run(self.stage, self.root / ".prouse" / f"combined{i}")["manifest"]
            combined, = result["plan"]["modules"]
            self.assertNotIn("feature", combined)
            self.assertEqual(len(combined["focus"]),3)
            goals[1].pop("feature", None)

    def test_verify_copy_checks_exact_manifest_and_blob_before_publishing(self):
        from unittest.mock import patch
        self.stub("D03")
        original = pack.verify_copy
        for attack in ("payload", "manifest"):
            def altered(package, encoded, content):
                path = (package / "blobs" / next(iter(content))) if attack == "payload" else package / "manifest.json"
                path.write_bytes(b"bad")
                original(package, encoded, content)
            with patch.object(pack, "verify_copy", side_effect=altered), self.assertRaises(ValueError):
                group.run(self.stage, self.out)
            self.assertFalse(self.out.exists())

    def test_plain_modules_use_the_same_printable_title_gate(self):
        spec = self.stub("D03")["stage"]
        a, b = spec["context"]["goals"][:2]
        b["feature"] = dict(title="Pay", summary="确认支付。")
        for suffix in ("\u200b", "\u2800", "\uffa0", "\u3164", "\u115f", "\u1160", "\n",
                       "\u034f", "\u17b4", "\u17b5", "\u180c", "\u180f", "\ufe0f", "\U000e0100"):
            for key in ("summary", "title"):
                value = dict(title="Pay", summary="确认支付。")
                value[key] += suffix
                with self.assertRaisesRegex(ValueError, "single-line feature"):
                    pack.feature(dict(title="交易", feature=value), {})
            a["title"] = "pay" + suffix
            self.stage.write_bytes(pack.encode(spec))
            with self.assertRaisesRegex(ValueError, "single-line module"):
                group.run(self.stage, self.out)
            self.assertFalse(self.out.exists())

    def test_one_shared_anchor_leaves_three_ordinary_slots_in_either_order(self):
        spec = self.stub("D13")["stage"]
        manifest = group.run(self.stage, self.out)["manifest"]
        self.assertEqual(sum(len(m.get("sharedReasons", {})) for m in manifest["plan"]["modules"]), 2)
        for module in manifest["plan"]["modules"]:
            shared = set(module.get("sharedReasons", {}))
            files = {q["fileId"] for q in module["focus"]}
            self.assertEqual(len(files - shared), 3)
            self.assertTrue(shared <= files)
        spec["files"].reverse()
        self.stage.write_bytes(pack.encode(spec))
        result = group.run(self.stage, self.root / "reversed")["manifest"]
        for module in result["plan"]["modules"]:
            shared = set(module.get("sharedReasons", {}))
            files = {q["fileId"] for q in module["focus"]}
            self.assertEqual(len(files - shared), 3)
            self.assertTrue(shared <= files)

    def test_matching_styles_do_not_replace_the_behavior_entry_on_ties(self):
        spec = self.stub("D19")["stage"]
        for folder in ("order1", "order2"):
            self.stage.write_bytes(pack.encode(spec))
            manifest = group.run(self.stage, self.root / folder)["manifest"]
            paths = {f["id"]: f["newPath"] for f in manifest["files"]}
            points = manifest["plan"]["modules"][0]["focus"]
            self.assertEqual(paths[points[0]["fileId"]], "editor/show.ts")
            self.assertIn("theme/badge.css", {paths[q["fileId"]] for q in points})
            spec["files"].reverse()

    def test_new_modules_and_explicit_features_use_consistent_titles(self):
        for name in ("...", " pay ", "x" * 65, ""):
            with self.assertRaises(ValueError):
                pack.feature(dict(title=name), {})
        self.assertIsNone(pack.feature(dict(title=""), {}, complete=False))

    def test_dedicated_entry_precedes_shared_dispatch(self):
        self.stub("D03")
        manifest = group.run(self.stage, self.out)["manifest"]
        for module in manifest["plan"]["modules"]:
            targets = [point["fileId"] for point in module["focus"]]
            self.assertTrue(module["sharedReasons"])
            self.assertNotIn(targets[0], module["sharedReasons"])
            self.assertTrue(set(module["sharedReasons"]) <= set(targets))

    def test_nonmatching_styles_never_displace_a_matching_test(self):
        spec = self.stub("D01")["stage"]
        result = group.run(self.stage, self.out)["manifest"]
        paths = {f["id"]: f["newPath"] for f in result["files"]}
        points = result["plan"]["modules"][0]["focus"]
        self.assertEqual({paths[q["fileId"]] for q in points},
                         {"qa/input.test.ts", "ui/start.ts", "telemetry/events.ts"})
        self.assertNotEqual(paths[points[0]["fileId"]], "qa/input.test.ts")
        for i in range(4):
            spec["files"].append(dict(key=f"css{i}", newPath=f"theme/{i}.css", after="no-signal"))
        (self.data / "no-signal").write_text("h1 { margin: 0; }\n")
        self.stage.write_bytes(pack.encode(spec))
        more = group.run(self.stage, self.root / "more")["manifest"]
        self.assertEqual(more["plan"]["modules"][0]["focus"], points)

    def test_combined_title_retains_all_acceptance_criteria_with_bounded_label(self):
        spec = self.stub("D03")["stage"]
        a, b = spec["context"]["goals"]
        for i, sizes in enumerate(((31, 32), (32, 32), (64, 64))):
            a.update(title="结" * sizes[0])
            b.update(title="算" * sizes[1])
            spec["decision"] = {"mode": "combine"} if i != 2 else {}
            if i == 2:
                spec["context"]["claims"] = [dict(sourceId=a["sourceIds"][0], relation="combine")]
            self.stage.write_bytes(pack.encode(spec))
            dst = self.root / f"combined-{i}"
            block, = group.run(self.stage, dst)["manifest"]["plan"]["modules"]
            self.assertLessEqual(len(block["title"]), 64)
            if i == 0:
                self.assertEqual(block["title"], a["title"] + "与" + b["title"])
            self.assertIn(a["title"], block["scope"])
            self.assertIn(b["title"], block["scope"])
            self.assertEqual(pack.check(dst)["plan"]["modules"], [block])

    def test_repair_cannot_clear_an_invalid_title_while_peers_stay_pending(self):
        self.stub("D03")
        draft = group.run(self.stage, self.out)["manifest"]
        a, b = draft["plan"]["modules"]
        a.update(pending=True, reason="", title=" long ")
        b.update(pending=True)
        base, update = self.out / "draft.json", self.root / "repair.json"
        base.write_bytes(pack.encode(draft))
        plan = copy.deepcopy(draft["plan"])
        plan.update(revision=2, parentRevision=1)
        plan["modules"][0].update(reason="避免漏算费用", pending=False)
        update.write_bytes(pack.encode(plan))
        with self.assertRaisesRegex(ValueError, "short module title"):
            pack.revise(base, update, self.root / "invalid")

    def test_forbid_system_roots_before_creating_a_workspace(self):
        from unittest.mock import patch
        system = Path(Path.home().anchor)
        for path in (system, Path.home(), Path(tempfile.gettempdir()), system / "tmp",
                     system / "var", system / "var" / "tmp"):
            with patch.object(Path, "mkdir", side_effect=AssertionError("unauthorized write")):
                with self.assertRaisesRegex(ValueError, "absolute"):
                    pack.workspace_output(path / ".prouse" / "ignore")

    def test_changed_call_precedes_an_unchanged_definition(self):
        spec = self.stub("D01")["stage"]
        g = spec["context"]["goals"][0]
        g["terms"] = ["validateInput"]
        spec["files"] = [
            dict(key="a", oldPath="a.ts", newPath="a.ts", before="old", after="updated"),
            dict(key="z", newPath="z.ts", after="call"),
        ]
        spec["decision"] = dict(mode="separate", placements={"a":[g["id"]], "z":[g["id"]]})
        definition = "function validateInput() { return true; }\n"
        (self.data / "old").write_text(definition)
        (self.data / "updated").write_text(definition + "const debug = true;\n")
        (self.data / "call").write_text("validateInput(x);\n")
        self.stage.write_bytes(pack.encode(spec))
        m = group.run(self.stage, self.out)["manifest"]
        paths = {f["id"]: f["newPath"] for f in m["files"]}
        self.assertEqual(paths[m["plan"]["modules"][0]["focus"][0]["fileId"]], "z.ts")

    def test_change_beats_weak_path_hints_even_for_telemetry_or_a_test(self):
        spec = self.stub("D01")["stage"]
        goal = spec["context"]["goals"][0]
        goal["terms"] = ["checkout"]
        spec["files"] = [
            dict(key=f"path{i}", newPath=f"src/checkout-{i}.ts", after="empty") for i in range(4)
        ]
        spec["files"].append(dict(key="hit", newPath="events.ts", after="changed"))
        spec["decision"] = dict(mode="separate", placements={f["key"]:[goal["id"]] for f in spec["files"]})
        (self.data / "changed").write_text("checkout(order);\n")
        (self.data / "empty").write_text("const debug = 1;\n")
        for i, path in enumerate(("telemetry/events.ts", "qa/order.test.ts", "src/analytics/handler.ts")):
            spec["files"][-1]["newPath"] = path
            self.stage.write_bytes(pack.encode(spec))
            m = group.run(self.stage, self.root / f"block{i}")["manifest"]
            files = {f["id"]: f["newPath"] for f in m["files"]}
            first = m["plan"]["modules"][0]["focus"][0]
            self.assertEqual((files[first["fileId"]],first["line"]), (path,1))

    def test_nested_behavior_titles_are_scoped_below_a_visible_feature(self):
        # Top-level collisions are rejected. A behavior under a different
        # heading is not a top-level title and need not be renamed.
        x = dict(title="Pay", feature=dict(title="Checkout", summary="Review order."))
        y = dict(title="Receipt", feature=dict(title="Pay", summary="Confirm payment."))
        for a, b in ((x, y),(y, x)):
            visible = {}
            pack.feature(a, visible)
            pack.feature(b, visible)
            self.assertEqual(set(visible), {"pay", "checkout"})
            with self.assertRaises(ValueError):
                pack.feature(dict(title="Pay"), visible)

    def test_output_parent_links(self):
        self.stub("D03")
        outside = self.root / "outside"
        outside.mkdir()
        link = self.root / "link"
        link.symlink_to(outside, target_is_directory=True)
        with self.assertRaises(ValueError):
            group.run(self.stage, link / "nested" / "test")
        self.assertFalse(list(outside.iterdir()))
        stage_dir = outside / "input"
        stage_dir.mkdir()
        nested = stage_dir / "nested"
        nested.mkdir()
        (nested / "stage.json").write_bytes(self.stage.read_bytes())
        with self.assertRaises(ValueError):
            pack.read_stage(link / "input" / "nested" / "stage.json")

    def test_null_decision_and_claims(self):
        spec = self.stub("D03")["stage"]
        spec["decision"] = None
        spec["context"]["claims"] = None
        self.stage.write_bytes(pack.encode(spec))
        self.assertTrue(group.run(self.stage, self.out)["published"])

        for malformed in ({}, "", False):
            spec["context"]["claims"] = malformed
            self.stage.write_bytes(pack.encode(spec))
            with self.assertRaises(ValueError):
                group.run(self.stage, self.root / "malformed")

    def test_explicit_combination_keeps_its_two_outcomes(self):
        spec = self.stub("D05")["stage"]
        g = group.run(self.stage, self.out, respond=lambda q: {"mode": "combine"})["manifest"]["plan"][
            "modules"
        ][0]
        for goal in spec["context"]["goals"]:
            self.assertIn(goal["when"], g["purpose"])
            self.assertIn(goal["result"], g["purpose"])
            self.assertNotIn("不含" + goal["excludes"], g["scope"])

    def test_pending_requires_real_repair(self):
        self.stub("D03")
        base = group.run(self.stage, self.out)["manifest"]
        draft = self.out / "draft.json"
        plan_path = self.root / "revision.json"
        for key in (
            "empty-symbol",
            "same-question",
            "wrong-shared",
            "punctuation-reason",
            "empty-title",
            "importance",
            "add-pending",
            "whitespace",
        ):
            with self.subTest(key=key):
                src = copy.deepcopy(base)
                g, h = src["plan"]["modules"]
                g["pending"] = key != "add-pending"
                fid = next(iter(g["sharedReasons"]))
                if key == "wrong-shared":
                    h["sharedReasons"][fid] = g["sharedReasons"][fid]
                if key == "empty-title":
                    g["title"] = ""
                if key == "importance":
                    g["importance"] = ""
                if key in ("importance", "empty-title", "wrong-shared", "whitespace"):
                    g["reason"] = "  " if key == "whitespace" else ""
                if key == "whitespace":
                    g["sharedReasons"][fid] = " "
                if key == "punctuation-reason":
                    g["reason"] = "…"
                if key == "empty-symbol":
                    g["focus"][0].pop("symbol", None)
                draft.write_bytes(pack.encode(src))
                plan = copy.deepcopy(src["plan"])
                plan.update(revision=2, parentRevision=1)
                new = plan["modules"][0]
                new["pending"] = not g["pending"]
                if not new["reason"].strip():
                    new["reason"] = "任务应按预期终止"
                if key == "empty-symbol":
                    new["focus"][0]["symbol"] = ""
                if key == "punctuation-reason":
                    new["reason"] += "增加重试间隔会影响中止时间"
                if key == "same-question":
                    new["focus"].append({**new["focus"][0], "id": "new"})
                if key == "whitespace":
                    new["sharedReasons"][fid] = "核对计时器的新触发条件。"
                plan_path.write_bytes(pack.encode(plan))
                dest = self.root / key
                if key in ("whitespace", "punctuation-reason"):
                    self.assertEqual(pack.revise(draft, plan_path, dest)["plan"], plan)
                else:
                    with self.assertRaises(ValueError):
                        pack.revise(draft, plan_path, dest)
                    self.assertFalse(dest.exists())

    def test_conflicting_boundary_needs_explicit_mode_even_after_full_placements(self):
        spec = self.stub("D04")["stage"]
        a, b = [g["id"] for g in spec["context"]["goals"]]
        keys = [f["key"] for f in spec["files"]]
        spec["decision"] = {"placements": {keys[0]: [a]}}
        self.stage.write_bytes(pack.encode(spec))
        add = {"placements": {k: [b] for k in keys[1:]}}
        pending = group.run(self.stage, self.out, respond=lambda q: add)
        self.assertFalse(pending["published"])
        self.assertFalse(self.out.exists())
        self.assertEqual(set(pending["decision"]["placements"]), set(keys))
        spec["decision"] = pending["decision"]
        for claims in (
            spec["context"]["claims"],
            [c for c in spec["context"]["claims"] if c["relation"] == "combine"],
        ):
            spec["context"]["claims"] = claims
            self.stage.write_bytes(pack.encode(spec))
            self.assertFalse(group.run(self.stage, self.out)["published"])
            self.assertFalse(self.out.exists())
        answer = group.run(self.stage, self.out, respond=lambda q: {"mode": "separate"})
        self.assertTrue(answer["published"])
        self.assertEqual(len(answer["manifest"]["plan"]["modules"]), 2)

    def test_unsolicited_cli_answer_fails_closed(self):
        self.stub("D03")
        (self.data / "answer.json").write_text('{"mode":"flat"}')
        self.cli("group", self.stage, self.out, "--answer", "answer.json", code=1)
        self.assertFalse(self.out.exists())

    def test_score_is_not_coverage(self):
        gold = [dict(intent="check", files=["a", "timer"]), dict(intent="retry", files=["b", "timer"])]
        first = dict(purpose="check", files=["timer", "a"])
        second = dict(purpose="retry", files=["b"])
        score, _, _ = matching(gold, [second, first])
        self.assertAlmostEqual(score["memberships"]["f1"], 6 / 7)
        self.assertAlmostEqual(score["shared"]["f1"], 2 / 3)
        self.assertEqual(score["missedShared"], ["timer"])
        score, _, _ = matching(gold, [dict(purpose=p, files=["a", "b", "timer"]) for p in ("retry", "check")])
        self.assertEqual(score["memberships"]["fp"], 2)
        self.assertEqual(score["falseShared"], ["a", "b"])
        self.assertEqual(score["sharedUnion"]["fp"], 2)
        self.assertEqual(score["sharedPenalized"]["tp"], 2)
        self.assertEqual(score["sharedPenalized"]["fp"], 2)
        self.assertAlmostEqual(score["detectedShared"]["f1"], 0.5)
        self.assertLess(score["sharedUnion"]["f1"], 1)
        self.assertEqual(matching(gold, [])[0]["memberships"]["f1"], 0)
        score, _, _ = matching(gold, [first, first, second])
        self.assertEqual(score["memberships"]["fp"], 2)
        self.assertEqual(score["memberships"]["fn"], 1)


if __name__ == "__main__":
    unittest.main()
