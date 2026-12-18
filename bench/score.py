"""Independent scoring on declared behavior slots, never by generated module titles."""

import base64
import hashlib
import itertools
import json
import unicodedata
from collections import Counter
from statistics import mean


def key(obj):
    return hashlib.sha256(json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode()).hexdigest()


def expected_files(fixed):
    by_id, blobs = {}, {}
    for f in fixed["stage"]["files"]:
        old, new = f.get("oldPath"), f.get("newPath")
        kind = (
            "added" if old is None else "deleted" if new is None else "modified" if old == new else "renamed"
        )
        refs = []
        for side in ("before", "after"):
            if side in f:
                b = base64.b64decode(fixed["content"][f[side]])
                h = hashlib.sha256(b).hexdigest()
                blobs[h] = b
                refs.append(h)
            else:
                refs.append(None)
        fid = "f-" + key([old, new, kind, *refs])
        by_id[fid] = (f["key"], refs)
    return by_id, blobs


def ratios(tp, fp, fn):
    return dict(
        tp=tp,
        fp=fp,
        fn=fn,
        precision=tp / (tp + fp) if tp + fp else 0,
        recall=tp / (tp + fn) if tp + fn else 0,
        f1=2 * tp / (2 * tp + fp + fn) if 2 * tp + fp + fn else None,
    )


def compare(expected, actual):
    return ratios(len(expected & actual), len(actual - expected), len(expected - actual))


def align(registered, groups):
    # At most three semantic slots in these fixtures. A generated module can fill
    # exactly one slot. File overlap only breaks ties between eligible slots.
    candidates = []
    for want in registered:
        candidates.append([None] + [i for i, m in enumerate(groups) if want["intent"] in m["purpose"]])

    def merit(selection):
        indices = [i for i in selection if i is not None]
        if len(set(indices)) != len(indices):
            return (-1, -1)
        return (
            len(indices),
            sum(
                len(set(w["files"]) & set(groups[i]["files"]))
                for w, i in zip(registered, selection, strict=True)
                if i is not None
            ),
        )

    selection = max(itertools.product(*candidates), key=merit)
    return {index: i for i, index in enumerate(selection) if index is not None}


def matching(registered, groups):
    mapping = align(registered, groups)
    predicted = {(mapping.get(i, -1 - i), f) for i, m in enumerate(groups) for f in m["files"]}
    truth = {(i, f) for i, g in enumerate(registered) for f in g["files"]}
    shared = {k for k, n in Counter(f for _, f in truth).items() if n > 1}
    ps = {k for k, n in Counter(f for _, f in predicted).items() if n > 1}
    result = compare(truth, predicted)
    if truth and not predicted:
        result["f1"] = 0
    report = dict(
        memberships=result,
        shared=compare({p for p in truth if p[1] in shared}, {p for p in predicted if p[1] in shared}),
        sharedPenalized=compare(
            {p for p in truth if p[1] in shared},
            {p for p in predicted if p[1] in shared or (p[1] in ps and p not in truth)},
        ),
        detectedShared=compare(shared, ps),
        sharedUnion=compare(
            {p for p in truth if p[1] in shared | ps}, {p for p in predicted if p[1] in shared | ps}
        ),
        missed=sorted(truth - predicted),
        extra=sorted(predicted - truth),
        falseShared=sorted(ps - shared),
        missedShared=sorted(shared - ps),
    )
    return report, mapping, predicted


def directed_question(stage, answer, q):
    """One bundled clarification for these fixtures. Incremental turns have separate CLI tests."""
    if not isinstance(q, dict) or not all(
        isinstance(q.get(k), str) and q[k].strip() for k in ("prompt", "reason")
    ):
        return False
    paths = {f["key"]: f.get("newPath") or f.get("oldPath") for f in stage["files"]}
    ctx = stage["context"]
    goals = {g["id"]: g["title"] for g in ctx["goals"]}
    claims = {c["relation"] for c in ctx.get("claims") or []}
    decision = stage.get("decision") or {}
    manual = set(answer["manual"]) - set(decision.get("placements", {}))
    required_mode = not decision.get("mode") and (
        len(claims) > 1 or claims == {"combine"} and bool(decision.get("placements"))
    )

    def subset(field, possible):
        values = q.get(field)
        return (
            isinstance(values, list)
            and bool(values)
            and all(isinstance(v, str) for v in values)
            and len(values) == len(set(values))
            and set(values) <= set(possible)
        )

    if not (
        subset("files", paths.values())
        and subset("goals", goals)
        and subset("options", ("separate", "combine", "flat"))
        and len(q["options"]) == 3
    ):
        return False
    if not all(goals[g] in q["prompt"] for g in q["goals"]) or q["reason"] not in q["prompt"]:
        return False
    if not any(f in q["prompt"] for f in q["files"]):
        return False
    if required_mode:
        return (
            q.get("requiresMode") is True
            and set(q["goals"]) == set(goals)
            and set(q["files"]) == set(paths.values())
        )
    if answer.get("partialBoundary"):
        boundary = answer["partialBoundary"]
        return (
            q.get("partial") is True
            and set(q["goals"]) == set(boundary["goals"])
            and set(q["files"]) == {paths[k] for k in boundary["keys"]}
        )
    if manual:
        return q.get("allowPlacements") is True and {paths[k] for k in manual} == set(q["files"])
    return set(q["goals"]) == set(goals) and set(q["files"]) == set(paths.values())


def case_score(fixed, answer, package, asked):
    expected, blobs = expected_files(fixed)
    stage = fixed["stage"]
    all_keys = {f["key"] for f in stage["files"]}
    nfiles = len(all_keys)
    errors = []
    phantoms = duplicates = invalid = 0
    plan = package["plan"]
    seen = {f["id"] for f in package["files"]}
    if seen != set(expected) or len(seen) != len(package["files"]):
        errors.append("inventory")
    sid = "s-" + key([stage["beforeLabel"], stage["afterLabel"], sorted(expected)])
    if package["snapshotId"] != sid:
        errors.append("snapshot")

    def lookup(fid):
        return expected[fid][0] if fid in expected else "?" + fid

    groups = []
    coverage = set()
    for g in plan["modules"]:
        files = [lookup(fid) for fid in g["fileIds"]]
        phantoms += sum(f not in all_keys for f in files)
        duplicates += len(files) - len(set(files))
        coverage.update(files)
        focus = []
        for q in g.get("focus", []):
            fid = q["fileId"]
            item = dict(
                file=lookup(fid),
                side=q.get("side"),
                line=q.get("line"),
                question=q["question"],
                rationale=q.get("rationale", ""),
            )
            focus.append(item)
            if fid not in g["fileIds"] or fid not in expected:
                invalid += 1
                continue
            side, line = q.get("side"), q.get("line")
            if side is None and line is None:
                if not g.get("pending"):
                    invalid += 1
                continue
            if side not in ("before", "after") or type(line) is not int:
                invalid += 1
                continue
            h = expected[fid][1][int(side == "after")]
            if h is None:
                invalid += 1
                continue
            b = blobs[h]
            for ref in expected[fid][1]:
                if ref is not None:
                    try:
                        if b"\0" in blobs[ref]:
                            invalid += 1
                            break
                        blobs[ref].decode("utf8")
                    except UnicodeDecodeError:
                        invalid += 1
                        break
            else:
                if not 1 <= line <= b.count(b"\n") + int(bool(b) and not b.endswith(b"\n")):
                    invalid += 1
        groups.append(
            dict(
                purpose=g["purpose"],
                title=g["title"],
                degree=g["importance"],
                scope=g["scope"],
                risk=g["reason"],
                sources=g.get("sourceIds", []),
                files=files,
                focus=focus,
                shared={lookup(k): v for k, v in g.get("sharedReasons", {}).items()},
            )
        )
    choices = [matching(option, groups) for option in answer["choices"]]
    choice = max(range(len(choices)), key=lambda i: choices[i][0]["memberships"]["f1"] or 0)
    measures, mapping, predicted = choices[choice]
    gold = answer["choices"][choice]
    flat = answer["mode"] == "flat"
    flat_ok = bool(plan.get("preferFlat")) and not groups and seen == set(expected)
    if flat:
        coverage = {lookup(fid) for fid in seen}
        if not flat_ok:
            errors.append("flat")
    elif plan.get("preferFlat") or not groups:
        errors.append("unauthorized-flat")
        measures["memberships"]["f1"] = 0
    missing = sorted(all_keys - coverage)
    if missing or duplicates or phantoms or invalid:
        errors.append("structural")
    expected_ask = answer["asked"]
    hit = int(expected_ask and any(directed_question(stage, answer, q) for q in asked))
    if hit != int(expected_ask) or len(asked) != hit:
        errors.append("clarification")
    manual_ok = True
    for k, expected_owners in answer["manual"].items():
        owners = sorted(a for a, f in predicted if f == k)
        manual_ok &= owners == sorted(expected_owners)
    required = bool(stage.get("decision") or expected_ask)
    kept = manual_ok and (
        flat_ok if flat else (len(mapping) == len(gold) == len(groups) and not plan.get("preferFlat"))
    )
    if required and not kept:
        errors.append("decision")
    known_sources = {s["id"] for s in stage["context"]["sources"]}
    risks = anchors = semantic = good_risks = grounded = correct_anchors = 0
    reasons = {}
    truth = {(i, f) for i, t in enumerate(gold) for f in t["files"]}
    automatic = compare(
        {p for p in truth if p[1] not in answer["manual"]},
        {p for p in predicted if p[1] not in answer["manual"]},
    )
    multiple = {k for k, n in Counter(f for _, f in truth).items() if n > 1}
    claimed = {k for k, n in Counter(f for _, f in predicted).items() if n > 1}
    manual = set(answer["manual"])
    measures["autoShared"] = compare(multiple - manual, claimed - manual)
    anchor_results = {}
    judged = grounded_by_location = wrong_owner = 0
    targets = {(i, k, side, line) for i, t in enumerate(gold) for k, (side, line) in t["locations"].items()}
    found_targets = set()
    for idx, g in enumerate(groups):
        for file in g["files"]:
            if file in claimed:
                raw = g["shared"].get(file, "")
                # Independent of the candidate implementation, per the format's equivalence rule.
                normalized = unicodedata.normalize("NFKC", raw).casefold()
                reasons.setdefault(file, []).append("".join(filter(str.isalnum, normalized)))
        if idx not in mapping:
            semantic += len(g["focus"])
            wrong_owner += len(g["focus"])
            risks += 1
            for q in g["focus"]:
                anchor_results[(idx, q["file"])] = False
            continue
        target = gold[mapping[idx]]
        risks += 1
        good_risks += int(
            g["degree"] == target["level"]
            and target["risk"] in g["risk"]
            and bool(g["sources"])
            and set(g["sources"]) <= known_sources
        )
        for q in g["focus"]:
            semantic += 1
            legit = q["file"] in target["files"] and (
                target["intent"] in q["question"] or target["title"] in q["question"]
            )
            target_loc = target["locations"].get(q["file"])
            if q["file"] not in target["files"]:
                anchor_results[(idx, q["file"])] = False
                wrong_owner += 1
                continue
            if target_loc:
                found = [q["side"], q["line"]] == target_loc
                anchor_results[(idx, q["file"])] = anchor_results.get((idx, q["file"]), True) and found
                legit &= found
            ok = legit and target["risk"] in q["rationale"]
            grounded += int(ok)
            if target_loc:
                judged += 1
                grounded_by_location += int(ok)
    # A membership gets location credit only if every supplied anchor for it is correct.
    for (idx, file), correct in anchor_results.items():
        if correct:
            slot = mapping[idx]
            found_targets.add((slot, file, *gold[slot]["locations"][file]))
    anchors = len(anchor_results)
    correct_anchors = sum(anchor_results.values())
    repeated = [k for k, rs in reasons.items() if "" in rs or len(set(rs)) != len(rs)]
    if repeated:
        errors.append("shared-reason")
    evidence = dict(
        importance=[good_risks, risks],
        focus=[grounded, semantic],
        focusWithLocation=[grounded_by_location, judged],
        focusWithoutLocation=[grounded - grounded_by_location, semantic - judged - wrong_owner],
        focusMisassigned=[0, wrong_owner],
        anchors=[correct_anchors, anchors],
        requiredAnchors=[len(targets & found_targets), len(targets)],
        sharedAnchors=[
            sum(t[1] in multiple for t in targets & found_targets),
            sum(t[1] in multiple for t in targets),
        ],
        missingAnchors=sorted(targets - found_targets),
        sharedReasonErrors=repeated,
    )
    return dict(
        inputFiles=nfiles,
        covered=len(all_keys & coverage),
        missing=missing,
        phantoms=phantoms,
        duplicates=duplicates,
        invalid=invalid,
        errors=errors,
        flat=flat,
        flatOK=flat_ok if flat else None,
        askNeeded=expected_ask,
        askHit=hit,
        extraQuestions=len(asked) - hit,
        decision=kept if required else None,
        registeredOption=choice,
        automatic=automatic,
        evidence=evidence,
        **measures,
    ), groups


def summarize(rows):
    counted = list(rows.values())
    groups = [r for r in counted if not r["flat"]]
    shared = [r for r in groups if r["shared"]["f1"] is not None]

    def macro(value, subset):
        return (
            {metric: mean(r[value][metric] or 0 for r in subset) for metric in ("precision", "recall", "f1")}
            if subset
            else {}
        )

    def pooled(value, subset):
        return ratios(*(sum(r[value][name] for r in subset) for name in ("tp", "fp", "fn")))

    return dict(
        samples=len(counted),
        scored=len(groups),
        sharedSamples=len(shared),
        files=sum(r["inputFiles"] for r in counted),
        coverage=sum(r["covered"] for r in counted),
        missing=sum(len(r["missing"]) for r in counted),
        **{
            k: sum(r[k] for r in counted)
            for k in ("phantoms", "duplicates", "invalid", "askHit", "askNeeded", "extraQuestions")
        },
        macro=macro("memberships", groups),
        micro=pooled("memberships", groups),
        through50Micro=pooled("memberships", [g for g in groups if g["inputFiles"] <= 50]),
        sharedMacro=macro("shared", shared),
        sharedMicro=pooled("shared", shared),
        sharedUnionMicro=pooled("sharedUnion", groups),
        sharedPenalizedMicro=pooled("sharedPenalized", groups),
        detectedSharedMicro=pooled("detectedShared", groups),
        autoSharedMicro=pooled("autoShared", groups),
        exactCases=sum(not r["missed"] and not r["extra"] and not r["errors"] for r in groups),
        automaticMicro=pooled("automatic", groups),
        sharedExact=sum(
            not r["missedShared"] and not r["falseShared"] and not r["shared"]["fp"] and not r["shared"]["fn"]
            for r in groups
        ),
        falseShared=sum(len(r["falseShared"]) for r in groups),
        lostShared=sum(len(r["missedShared"]) for r in groups),
        evidence={
            k: [sum(r["evidence"][k][j] for r in groups) for j in (0, 1)]
            for k in (
                "importance",
                "focus",
                "focusWithLocation",
                "focusWithoutLocation",
                "focusMisassigned",
                "anchors",
                "requiredAnchors",
                "sharedAnchors",
            )
        },
        flat=[sum(bool(r["flatOK"]) for r in counted), sum(r["flat"] for r in counted)],
        decisions=[
            sum(r["decision"] is True for r in counted),
            sum(r["decision"] is not None for r in counted),
        ],
        errors={k: r["errors"] for k, r in rows.items() if r["errors"]},
        mismatches=[k for k, r in rows.items() if r["missed"] or r["extra"]],
    )
