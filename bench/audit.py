"""Reconcile frozen strategy, all successful paired observations, Helium input and evaluator reports."""

import argparse
import gzip
import hashlib
from statistics import median
import json
from pathlib import Path

from cli_groups import process_groups, tails
from rate import approved_verdict, digest, read
from run import frozen_skill, CURRENT, ROOT, canonical, cohort, fingerprint, paired, save, stats
from score import case_score, summarize


def verify_order(folder, cases):
    # Check actual journal adjacency, the predeclared alternation, and unique pair keys.
    rows = list(map(json.loads, (folder / "runs.jsonl").read_text().splitlines()))
    rank = {name: i for i, name in enumerate(sorted(cases))}
    used = set()
    assert len(rows) % 2 == 0
    for left, right in zip(rows[::2], rows[1::2], strict=True):
        key = (left["case"], left["batch"], left["rep"])
        assert key not in used and key == (right["case"], right["batch"], right["rep"])
        used.add(key)
        assert left["position"] == 0 and right["position"] == 1 and left.get("order") == right.get("order")
        assert left["arm"] + right["arm"] == ("AB", "BA")[(rank[key[0]] + key[1] + key[2]) % 2]


def thresholds(summary, paired_stats):
    """Record the predeclared comparisons. Immutable scores still come from score.py."""
    old, new = (summary[k]["accuracy"] for k in "AB")
    a, b = (summary[k]["speed"] for k in "AB")
    metrics = (
        "macro",
        "micro",
        "sharedMacro",
        "sharedMicro",
        "sharedUnionMicro",
        "sharedPenalizedMicro",
        "detectedSharedMicro",
        "autoSharedMicro",
    )
    deltas = {key: new[key]["f1"] - old[key]["f1"] for key in metrics}

    def gain(left, right):
        return 1 - right["median"] / left["median"]

    improvement = gain(a["overall"], b["overall"])
    batches = [gain(l, r) for l, r in zip(a["batches"], b["batches"], strict=True)]
    targets = {
        "inputToPreview15Percent": improvement >= 0.15,
        "accuracy3PointsOrAtLeast95": deltas["macro"] >= 0.03
        or (deltas["macro"] >= 0 and new["macro"]["f1"] >= 0.95),
        "sharedNonDecreasing": all(deltas[k] >= 0 for k in metrics[2:])
        and new["sharedExact"] >= old["sharedExact"],
        "sharedLocationsNonDecreasing": new["evidence"]["sharedAnchors"][0]
        >= old["evidence"]["sharedAnchors"][0],
    }
    diagnostics = {
        "geometric": b["geoMedianMs"] / a["geoMedianMs"],
        "p95": b["overall"]["p95"] / a["overall"]["p95"],
    }
    # Same minimum as run.stats. For small cohorts inspect the worst case
    # against the same threshold and preserve the actual range, without
    # presenting a sample maximum as a percentile.
    ratios = paired_stats["ratioToOther"]
    assert ratios["n"] == len(paired_stats["caseRatios"]) == new["samples"]
    if ratios["n"] >= 20:
        diagnostics["perCasePairedP95"] = ratios["p95"]
    else:
        assert "p95" not in ratios and ratios["n"] > 0
        diagnostics["perCasePairedMax"] = ratios["max"]
    assert a["largeMediansMs"].keys() == b["largeMediansMs"].keys()
    diagnostics.update({k: b["largeMediansMs"][k] / ms for k, ms in a["largeMediansMs"].items()})
    return dict(
        f1Change=deltas,
        speedup=improvement,
        speedupByBatch=batches,
        accuracyWithTiming=deltas["macro"] > 0 and improvement >= -0.05,
        speedWithAccuracy=improvement >= 0.05
        and all(v > 0 for v in batches)
        and all(v >= 0 for v in deltas.values()),
        ratios=diagnostics,
        needsInvestigation=[k for k, r in diagnostics.items() if r > (1.05 if k == "geometric" else 1.10)],
        comparisonToTargets=targets,
    )


def inspect_measurement(d, a, b):
    conditions = read(d / "conditions.json")
    assert conditions["hashes"] == {"A": a, "B": b}
    assert not conditions["inconsistent"] and conditions["protocol"] == "v4"
    assert not conditions["rustImport"]["code"]
    assert all(digest(ROOT / "bench" / name) == value for name, value in conditions["harness"].items())
    assert conditions["modelCalls"] == conditions["tokens"] == conditions["retries"] == 0
    for filename in ("index-stress.json", "index-limits.json"):
        if not (d / filename).exists():
            continue
        from index_stress import scenarios
        from index_limits import variants

        limits = filename == "index-limits.json"
        data = read(d / filename)
        generated = list(variants() if limits else scenarios())
        inputs = {n: c for n, c, _ in generated}
        expectations = {n: ans for n, _, ans in generated}
        assert data["versions"] == conditions["hashes"] and len(data["startupMs"]) == 2
        assert data["inputHash"] == hashlib.sha256(canonical(inputs)).hexdigest()
        assert data["rustChecks"] == len(inputs) * 40 and len(inputs) == (24 if limits else 16)
        for k, other in ("AB", "BA"):
            assert set(data["arms"][k]) == set(inputs)
            for name, row in data["arms"][k].items():
                times = row["raw"]
                ref = data["arms"][other][name]["raw"]
                assert len(times) == 20 and min(times) > 0 and stats(times) == row["ms"]
                assert row["paired"] == stats([x / y for x, y in zip(times, ref, strict=True)])
                assert (
                    row["first"] == [times[0], times[10]] and stats(times[1:10] + times[11:]) == row["next"]
                )
                q = row["check"]
                if limits:
                    assert q["wanted"] == expectations[name]["where"]
                    assert q["matches"] == (
                        q["owners"] == q["wanted"]
                        and all(q["code"])
                        and all(q["reasons"])
                        and not any(q["pending"])
                    )
                else:
                    expected = expectations[name]
                    assert q["expectedOwners"] == (["a", "b"] if expected["shared"] else ["b"])
                    assert q["expectedHints"] == (
                        [["after", expected["priorRow"]]] if expected["shared"] else []
                    ) + [["after", expected["currentRow"]]]
                    assert q["matches"] == (
                        q["owners"] == q["expectedOwners"]
                        and q["hints"] == q["expectedHints"]
                        and all(q["mainQuestions"])
                        and all(q.get("validReasons", [True]))
                        and not any(q.get("pending", []))
                    )
                if "stageSamples" in row:
                    samples = row["stageSamples"]
                    assert (
                        len(samples) == 20
                        and len(q["reasons" if limits else "validReasons"]) == len(q["pending"]) == 2
                    )
                    assert all(
                        abs(t["total"] - sum(v for k, v in t.items() if k != "total")) < 1e-5 for t in samples
                    )
                    assert row["stagesMs"] == {p: stats([s[p] for s in samples]) for p in samples[0]}
                    assert all(0 < s["total"] <= t for t, s in zip(times, samples, strict=True))
                if k == "B":
                    assert q["matches"]
    if (d / "index-edges.json").is_file():
        from index_edges import layouts

        edges = read(d / "index-edges.json")
        assert edges["versions"] == [fingerprint(frozen_skill(d.parent / "trial-03")), a, b]
        h = hashlib.sha256()
        count = 0
        for sample in layouts():
            count += 1
            h.update(canonical(sample))
            edge = edges["results"][sample[0]]
            assert edge["eligible"] == sample[-1]
            assert edge["ms"] == {k: stats(v) for k, v in edge["rawMs"].items()}
            x, y = edge["rawMs"]["A"], edge["rawMs"]["B"]
            assert (
                len(x) == len(y) == 10 and stats([r / l for l, r in zip(x, y, strict=True)]) == edge["ratio"]
            )
        assert h.hexdigest() == edges["inputHash"] and count == len(edges["results"])
    if (d / "index-oracle.json").is_file():
        from index_oracle import generate

        data = read(d / "index-oracle.json")
        reference = d.parent / "trial-03"
        assert data["versions"] == [fingerprint(frozen_skill(reference)), b]
        assert data["mismatches"] == 0
        digest_inputs = hashlib.sha256()
        cases_by_suffix = {}
        for sample in generate():
            digest_inputs.update(canonical(sample))
            cases_by_suffix[sample[0]] = cases_by_suffix.get(sample[0], 0) + 1
        assert data["inputHash"] == digest_inputs.hexdigest()
        summary = data["summary"]
        assert summary["bySuffix"] == cases_by_suffix
        assert summary["total"] == sum(cases_by_suffix.values()) == summary["eligible"] + summary["rejected"]
        assert summary["eligible"] == summary["direct"] + summary["normalized"]
        assert min(summary["normalized"], summary["direct"], summary["rejected"]) > 0
        assert gzip.decompress((reference / "outputs-B.json.gz").read_bytes()) == gzip.decompress(
            (d / "outputs-B.json.gz").read_bytes()
        )
        prior = read(reference / "index-stress.json")["arms"]["B"]
        fresh = read(d / "index-stress.json")["arms"]["B"]
        assert set(prior) == set(fresh)
        for name, row in prior.items():
            assert all(fresh[name]["check"][k] == v for k, v in row["check"].items())
    if (d / "path-probe.json").is_file():
        probe = read(d / "path-probe.json")
        assert probe["versions"] == conditions["hashes"]
        checks = probe["results"]
        assert gzip.decompress((d / "outputs-A.json.gz").read_bytes()) == gzip.decompress(
            (d / "outputs-B.json.gz").read_bytes()
        )
        for folder in (d, d / "cli"):
            reads = read(folder / "read-audit.json")
            assert reads["A"] == reads["B"]
        assert checks["A"] == checks["B"] == checks["fallback"]
        assert checks["B"]["reads"] == checks["B"]["fileOpens"] == 300 and checks["B"]["rejected"] == 19
        assert checks["B"]["bytes"] > 0 and len(checks["B"]["digest"]) == 64
        explicit = read(d / "plan-check.json")
        assert explicit["versions"] == conditions["hashes"]
        plans = json.loads(gzip.decompress((d / "outputs-A.json.gz").read_bytes()))
        manifests = [plans[k]["manifest"] for k in sorted(plans)]
        h = hashlib.sha256()
        for k, manifest in zip(sorted(plans), manifests, strict=True):
            h.update(canonical([k, manifest]))
        assert explicit["previewHash"] == h.hexdigest()
        assert len(explicit["inputHash"]) == 64
        modules = [g for manifest in manifests for g in manifest["plan"]["modules"]]
        assert explicit["totals"] == dict(
            inputs=len(plans),
            files=sum(len(m["files"]) for m in manifests),
            perPackageBlobs=sum(
                len({r[f] for r in m["files"] for f in ("beforeRef", "afterRef") if r[f]}) for m in manifests
            ),
            references=sum(len(g["fileIds"]) for g in modules),
            locations=sum("line" in q for g in modules for q in g.get("focus", [])),
            rustImports=len(plans) * 2,
        )

    if (d / "lexical-crosscheck.json").is_file():
        lexical = read(d / "lexical-crosscheck.json")
        assert lexical["version"] == b and lexical["cases"] > 0
        assert not lexical["issues"] and not lexical["skipped"] and not lexical["discrepancies"]
    if (d / "comment-stress.json").is_file():
        probe = read(d / "comment-stress.json")
        assert probe["versions"] == conditions["hashes"]
        assert not probe["result"]["B"]["spuriousCalls"]
        required = {"dense", "literalsOnly", "noMarkers"}
        if any("parserSides" in row for row in probe["preview"].values()):
            required.update(
                {
                    "earlyDivision",
                    "lateDivision",
                    "earlyRegex",
                    "lateRegex",
                    "mixedTemplates",
                    "inlineDivision",
                }
            )
            assert all(
                row["statefulSides"] == 0 and row["parserSides"] == (0 if name == "noMarkers" else 2)
                for name, row in probe["preview"].items()
            )
            assert lexical["paddedMaskChecks"] and lexical["directParserChecks"] and lexical["cases"] >= 1469
            assert (d / "syntax-stress.json").exists()
        elif any("statefulSides" in row for row in probe["preview"].values()):
            slow = {"earlyRegex", "lateRegex", "mixedTemplates"}
            required.update({"earlyDivision", "lateDivision"}, slow)
            assert all(
                row["statefulSides"] == (2 if name in slow else 0) for name, row in probe["preview"].items()
            )
        if any("literalSides" in row for row in probe["preview"].values()):
            required.update({"esmTS", "esmCTS", "exportLiterals"})
            assert all(
                r["literalSides"] == (2 if n in {"exportLiterals", "literalsOnly"} else 0)
                for n, r in probe["preview"].items()
            )
            assert (
                lexical["extensions"] == ["cjs", "cts", "js", "mjs", "mts", "ts"] and lexical["cases"] >= 1530
            )
            assert (d / "syntax-load.json").exists() and (d / "mode-counts.json").exists()
        if any("tokenSides" in row for row in probe["preview"].values()):
            required.update({"esmTS", "esmCTS", "exportLiterals"})
            assert all(
                row["tokenSides"] == row["parserSides"] and not row["asciiWordCalls"]
                for row in probe["preview"].values()
            )
            assert (
                lexical["extensions"] == ["cjs", "cts", "js", "mjs", "mts", "ts"] and lexical["cases"] >= 1530
            )
            assert (d / "syntax-load.json").exists() and (d / "mode-counts.json").exists()
        if lexical.get("tokenLineChecks"):
            elapsed = probe["preview"]["noMarkers"]["markerDetectionMs"]
            assert min(elapsed) > 0 and len(elapsed) == 30
        assert set(probe["preview"]) == required
        for sample in [probe, *probe["preview"].values()]:
            for arm, values in sample["timingsMs"].items():
                assert len(values) == 10 and min(values) > 0 and sample["medianMs"][arm] == median(values)
        assert all(row["line"] == 3995 for row in probe["preview"].values())
    extra_tests = sorted(d.glob("syntax-repeat*"))
    if extra_tests:
        assert (d / "syntax-stress.json").is_file()
        for rep in extra_tests:
            assert (rep / "syntax-stress.json").is_file()
            assert fingerprint(frozen_skill(rep)) == b
            assert read(rep / "conditions.json") == conditions
    for profile in [d / "syntax-stress.json", *(rep / "syntax-stress.json" for rep in extra_tests)]:
        if not profile.exists():
            continue
        from syntax_stress import make_case

        stress = read(profile)
        if extra_tests:
            assert read(d / "syntax-stress.json")["packageHash"] == stress["packageHash"]
        cases = {"mixed": make_case("suffixes" in stress)}
        if "suffixes" in stress:
            assert stress["suffixes"] == ["cjs", "cts", "js", "mjs", "mts", "ts"]
        assert stress["versions"] == conditions["hashes"]
        assert stress["inputHash"] == hashlib.sha256(canonical(cases)).hexdigest()
        assert stress["rustChecks"] == 40 and stress["anchor"] == 367 and stress["files"] == 12
        assert paired(stress["observations"], cases) == stress["pairs"]
        for k, other in ("AB", "BA"):
            observations = stress["observations"][k]
            report = stress["arms"][k]
            assert all(
                r["type"] == "published" and not r["questions"] and r["arm"] == k for r in observations
            )
            assert [(r["batch"], r["rep"]) for r in observations] == [
                (b, i) for b in range(2) for i in range(10)
            ]
            assert all(
                r["position"] == ("AB", "BA")[(r["batch"] + r["rep"]) % 2].index(k)
                and r["elapsedMs"] > 0
                and min(r["phases"].values()) >= 0
                for r in observations
            )
            durations = [r["elapsedMs"] for r in observations]
            assert report["timingsMs"] == durations and stats(durations) == report["ms"]
            assert report["byBatch"] == [stats(durations[:10]), stats(durations[10:])]
            assert report["paired"] == stats(
                [t / r["elapsedMs"] for t, r in zip(durations, stress["observations"][other], strict=True)]
            )
    if (d / "mode-counts.json").exists():
        modes = read(d / "mode-counts.json")
        assert modes["version"] == b
        expanded = "js" in modes["results"]
        assert len(modes["results"]) == (6 if expanded else 3)
        for lang, seen in modes["results"].items():
            valid = {label: m for label, m in seen.items() if m["comments"] is not None}
            assert len(valid) == (7 if expanded else 5)
            assert all(m["parses"] == 1 for m in valid.values())
            if expanded:
                assert all(
                    m["comments"] == {"large": 4000, "literal": 0}.get(label, 1) for label, m in valid.items()
                )
                assert lexical["rawTokenChecks"] and lexical["ts"] >= 1440
            if lexical.get("tokenLineChecks"):
                assert lexical["includeHashbang"] and lexical["cases"] >= 2950
                rejected = {label: m["parses"] for label, m in seen.items() if label not in valid}
                assert rejected == dict.fromkeys(
                    ("invalid", "truncated", "unclosed"), 2 if lang in ("js", "ts", "cts") else 1
                )
    if (d / "diff-probe.json").is_file():
        diff = read(d / "diff-probe.json")
        assert diff["version"] == b and diff["alignmentPairs"] >= 4489
        checks = diff["ast"]
        assert not checks["issues"] and checks["count"] == checks["changed"] + checks["unchanged"] >= 612
        assert [sum(v[i] for v in checks["byKind"].values()) for i in (0, 1)] == [
            checks["unchanged"],
            checks["changed"],
        ]
        assert set(diff["stress"]) == {
            kind + str(n) for kind in ["alternating", "identical"] for n in [200, 4000, 10000]
        }
        for row in diff["stress"].values():
            assert len(row["raw"]) == 10 and min(row["raw"]) > 0 and stats(row["raw"]) == row["summary"]
        gaps = read(d / "mode-counts.json")["gapRechecks"]
        assert set(gaps) == {"js", "mjs", "cjs", "ts", "mts", "cts"}
        assert all(
            row == {"tail": 0, "return": 1, "member": 1, "eight": 8, "nine": 1, "template": 0}
            for row in gaps.values()
        )
    if (d / "syntax-load.json").exists():
        from extension_probe import SOURCES

        cold = read(d / "syntax-load.json")
        assert cold["versions"] == conditions["hashes"]
        assert [r["linesPerSide"] for r in cold["results"].values()] == [10, 4000]
        for r in cold["results"].values():
            for k, arm in r["arms"].items():
                for phase in ("startup", "first", "second", "cli"):
                    raw = arm[phase]["raw"]
                    assert len(raw) == 10 and min(raw) > 0 and stats(raw) == arm[phase]["ms"]
                opens = arm["opens"]
                assert not opens["second"] and sorted(opens["first"]) == sorted(opens["cli"])
                assert (
                    sorted(opens["first"]) == SOURCES if k == "B" else sorted(opens["first"]) in ([], SOURCES)
                )
    if (d / "cli/stress-comments.json").is_file():
        for name in ["stress", "stress-comments"]:
            data = read(d / ("cli/" + name + ".json"))
            for arm, items in data["results"].items():
                assert len(items["times"]) == 4 and all(len(ms) == 2 for ms in items["times"])
                sample = items["audit"]
                assert sample["answerReads"] == 1 and len(sample["calls"]) == 2
                assert sample["syntaxReads"] == len(sample["syntaxSources"]) and sample[
                    "syntaxRereads"
                ] == sample["syntaxReads"] - len(set(sample["syntaxSources"]))
                expect = 0 if name == "stress" else 8 if arm == "B" else None
                if expect is None:
                    assert sample["syntaxReads"] in (0, 8)
                else:
                    assert sample["syntaxReads"] == expect
                if sample["syntaxReads"]:
                    from extension_probe import SOURCES

                    assert (
                        sorted(sample["syntaxSources"][:4]) == sorted(sample["syntaxSources"][4:]) == SOURCES
                    )
                assert sample["stageReads"] == 2 * sample["rereads"]
                assert sample["calls"] == [
                    sample["rereads"],
                    sample["rereads"] + sample["verificationReads"] + 1,
                ]
                assert stats([sum(t) for t in items["times"]]) == items["elapsedMs"]
    summary = read(d / "summary.json")
    assert conditions["rustImport"]["checks"] == 2 * summary["B"]["accuracy"]["samples"]
    cli = read(d / "cli/summary.json")
    assert cli["hashes"] == conditions["hashes"]
    cases = cohort(conditions["split"], "inputs")
    gold = cohort(conditions["split"], "truth")
    verify_order(d, cases)
    verify_order(d / "cli", cases)
    traces = [read(sub / "read-audit.json") for sub in (d, d / "cli")]
    for arm, per_case in traces[1].items():
        if "syntaxReads" in cli["results"][arm]["readAudit"]:
            for field in ("syntaxReads", "syntaxRereads"):
                assert sum(t[field] for t in per_case.values()) == cli["results"][arm]["readAudit"][field]
            for trace in per_case.values():
                sources = trace["syntaxSources"]
                assert trace["syntaxReads"] == len(sources) and trace["syntaxRereads"] == len(sources) - len(
                    set(sources)
                )
    if (d / "cli-tail.json").is_file():
        assert tails(d) == read(d / "cli-tail.json")
    measured_runs, cli_runs = {}, {}
    for k in "AB":
        x = summary[k]["accuracy"]
        assert (
            not x["errors"]
            and x["coverage"] == x["files"]
            and not any(x[f] for f in ("invalid", "duplicates", "missing", "phantoms", "extraQuestions"))
        )
        assert (
            x["askHit"] == x["askNeeded"]
            and x["flat"][0] == x["flat"][1]
            and x["decisions"][0] == x["decisions"][1]
        )
        e = x["evidence"]
        assert all(
            e["focus"][i]
            == sum(e[name][i] for name in ("focusWithLocation", "focusWithoutLocation", "focusMisassigned"))
            for i in (0, 1)
        )
        outputs = json.loads(gzip.decompress((d / ("outputs-" + k + ".json.gz")).read_bytes()))
        assert set(outputs) == set(cases) == set(gold) and len(outputs) == x["samples"]
        rescored = {}
        hashes = {
            key: hashlib.sha256(canonical(value["manifest"])).hexdigest() for key, value in outputs.items()
        }
        for name, case in cases.items():
            out = outputs[name]
            rescored[name], _ = case_score(case, gold[name], out["manifest"], out["asked"])
            expected = 1 + len(case["content"])
            blobs = {
                f[side] for f in out["manifest"]["files"] for side in ("beforeRef", "afterRef") if f[side]
            }
            for trace, starts in zip(traces, (1, 1 + int(bool(out["asked"])))):
                check = trace[k][name]
                assert check["stageReads"] == expected * starts, (k, name, "incomplete side reads")
                assert check["verificationReads"] == 1 + len(blobs), (k, name, "incomplete verification")
                assert check["rereads"] == expected * (starts - 1), (k, name, "duplicate input reads")
                if "processCodes" in check:
                    assert check["processCodes"] == ([2, 0] if out["asked"] else [0])
                    assert check["answerReads"] == starts - 1
        assert canonical(summarize(rescored)) == canonical(x)

        for sub, detail, amount in [
            (d, summary[k]["speed"], conditions["repetitions"] * conditions["batches"]),
            (d / "cli", cli["results"][k], 4),
        ]:
            assert not detail["failures"] and not detail["timeouts"]
            assert read(sub / "paired.json")[k]["pairs"] == detail["overall"]["n"] == amount * x["samples"]
            runs = [
                r for r in map(json.loads, (sub / "runs.jsonl").read_text().splitlines()) if r["arm"] == k
            ]
            assert len(runs) == amount * x["samples"] and all(
                r["type"] == "published" and r["elapsedMs"] > 0 for r in runs
            )
            assert len({(r["batch"], r["rep"], r["case"]) for r in runs}) == len(runs)
            assert detail["overall"] == stats([r["elapsedMs"] for r in runs])
            assert {r["case"] for r in runs} == set(cases)
            field = "hash" if sub == d else "manifest"
            assert all(r[field] == hashes[r["case"]] for r in runs)
            if sub == d:
                assert all(r["questions"] == outputs[r["case"]]["asked"] for r in runs)
                measured_runs[k] = runs
                assert all(v >= 0 for row in runs for v in row["phases"].values())
            else:
                cli_runs[k] = runs
                assert all(
                    r["processCodes"] == ([2, 0] if outputs[r["case"]]["asked"] else [0]) for r in runs
                )
    for repeat in sorted(d.glob("cli-*/cli")):
        assert (repeat / "summary.json").exists()
        verify_order(repeat, cases)
        detail = read(repeat / "summary.json")
        assert fingerprint(frozen_skill(repeat.parent)) == b
        assert detail["hashes"] == conditions["hashes"]
        assert read(repeat.parent / "conditions.json") == conditions
        for k in "AB":
            fname = f"outputs-{k}.json.gz"
            assert digest(repeat.parent / fname) == digest(d / fname)
        second = {arm: [] for arm in "AB"}
        for obs in map(json.loads, (repeat / "runs.jsonl").read_text().splitlines()):
            second[obs["arm"]].append(obs)
        for arm, rows in second.items():

            def identities(data):
                return {
                    (r["case"], r["batch"], r["rep"], tuple(r["processCodes"]), r["type"], r["manifest"])
                    for r in data
                }

            assert identities(rows) == identities(cli_runs[arm]) and len(rows) == len(cli_runs[arm])
            assert stats([x["elapsedMs"] for x in rows]) == detail["results"][arm]["overall"]
            assert not detail["results"][arm]["failures"] and not detail["results"][arm]["timeouts"]
        assert paired(second, cases) == read(repeat / "paired.json")
        for folder, data in ((d / "cli", cli), (repeat, detail)):
            for arm, splits in process_groups(folder).items():
                for n, stats_by_group in splits.items():
                    name = {"1": "oneProcess", "2": "twoProcesses"}[n]
                    assert data["results"][arm][name] == stats_by_group["elapsedMs"]
    assert paired(cli_runs, cases) == read(d / "cli/paired.json")
    assert paired(measured_runs, cases) == read(d / "paired.json")
    batches = []
    for i in range(conditions["batches"]):
        batch = {k: [r for r in rows if r["batch"] == i] for k, rows in measured_runs.items()}
        a_to_b = paired(batch, cases)["B"]
        assert a_to_b["pairs"] == conditions["repetitions"] * len(cases)
        batches.append(a_to_b["ratioToOther"])
    return dict(
        comparisons=thresholds(summary, read(d / "paired.json")["B"]),
        pairedMedianByBatchBOverA=batches,
        minimumPhaseMs={
            arm: {phase: min(r["phases"][phase] for r in rows) for phase in rows[0]["phases"]}
            for arm, rows in measured_runs.items()
        },
        directory=str(d.relative_to(ROOT)),
        split=conditions["split"],
        hashes=conditions["hashes"],
        summary=digest(d / "summary.json"),
        measured=2 * summary["A"]["speed"]["overall"]["n"],
        fresh=2 * cli["results"]["B"]["overall"]["n"],
        extraSyntaxPairs=20 * len(extra_tests),
        additionalCLI=sum(
            2 * read(folder / "summary.json")["results"]["B"]["overall"]["n"]
            for folder in d.glob("cli-*/cli")
        ),
    )


def inspect_gate(d, h):
    rating = read(d / "quality/rating.json")
    review = d / rating["review"]
    packet = read(review / "packet.json")
    call = read(review / "invocation.json")
    assert call["exitCode"] == 0 and call["fileCount"] == 1 and call["unchanged"]
    assert call["model"] == rating["reviewModel"] == "gemini-helium-xhigh"
    assert call["command"][1:3] == ["--model", call["model"]] and "--sandbox" in call["command"]
    assert call["packet"] == packet and packet["fingerprint"] == h
    assert digest(review / "review-input.md") == packet["inputSha"]
    assert digest(review / "agy-review.txt") == rating["reviewSha"]
    for file in ("disposition.md", "agy-review.txt"):
        assert packet["material"] in (review / file).read_text()
    assert "通过" in (review / "disposition.md").read_text()
    # Preserve a positive verdict from the independent output as well as the host's disposition.
    assert approved_verdict((review / "agy-review.txt").read_text())
    assert rating["exitCode"] == 0 and rating["versionExit"] == 0
    for which in ("quality", "tier1"):
        filename = "rating.json" if which == "quality" else "invocation.json"
        record = read(d / which / filename)
        assert record["reviewedHash"] == record["checkedHash"] == h and record["reports"]
        assert all(digest(d / which / n) == v for n, v in record["reports"].items())
        if which == "tier1":
            assert (
                record["qualityRecordSha"] == digest(d / "quality/rating.json")
                and "--no-llm" in record["command"]
            )
    static = read(d / "tier1/skillevaluator-tier1.json")
    quality = read(d / "quality/skillevaluator-quality.json")
    score, secondary = quality["quality_summary"][0], static["quality_summary"][0]
    assert score["skill_name"] == frozen_skill(d).name and score["overall_score"] == secondary["overall_score"]
    assert score["grade"] == secondary["grade"] and quality["overall_passed"]
    assert bool(static["overall_passed"]) == (record["exitCode"] == 0)
    return dict(
        material=rating["material"],
        score=score["overall_score"],
        grade=score["grade"],
        tier1Pass=static["overall_passed"],
        tier1Validators=static["total_validators"],
        quality=digest(d / "quality/rating.json"),
        tier1=digest(d / "tier1/invocation.json"),
        tier1Exit=record["exitCode"],
    )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("accepted", type=Path, nargs="+")
    p.add_argument("--final", nargs="*", type=Path, default=[])
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    summary = []
    hashes = [fingerprint(frozen_skill(d)) for d in args.accepted]
    for i, folder in enumerate(args.accepted):
        trial = folder.resolve()
        summary.append(
            inspect_measurement(trial, hashes[max(0, i - 1)], hashes[i]) | inspect_gate(trial, hashes[i])
        )
    assert hashes[-1] == fingerprint(CURRENT)
    for folder in args.final:
        summary.append(inspect_measurement(folder.resolve(), hashes[0], hashes[-1]))
    print(
        "Verified",
        len(args.accepted),
        "accepted gates and",
        len(summary),
        "paired studies, current tree",
        hashes[-1],
    )
    if args.out:
        assert not args.out.exists()
        save(args.out, summary)


if __name__ == "__main__":
    main()
