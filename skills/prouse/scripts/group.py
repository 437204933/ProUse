"""Recommend behavior-based reading scopes from local evidence, without a network."""

import argparse
import difflib
import json
import re
from collections import Counter, defaultdict
from dataclasses import dataclass
from functools import cache
from pathlib import Path
from time import perf_counter

import pack
from pack import require

# Whole identifiers avoid equating different operations with the same prefix.
WORD = re.compile(r"[^\W\d]\w*", re.UNICODE)
DECL = re.compile(r"\b(?:function|def|fn|class|struct|interface|type|const|let|var|enum)\s+([^\W\d]\w*)")
CALL = re.compile(r"\b([^\W\d]\w*)\s*\(")
IMPACT = {"data": "high", "critical": "high", "behavior": "medium", "visual": "low"}
RANK = {"low": 1, "medium": 2, "high": 3}
BATCH = 32


def words(text):
    return {s.casefold() for s in WORD.findall(text)}


TEXT_INDEX = (".txt", ".md", ".markdown", ".rst")


@dataclass
class TopicIndex:
    retained: dict
    added: set
    # Only a strict extension with all former rows byte-identical and no
    # blank lines can supply the complete edit list.
    insertions: list | None


ENTRY = re.compile(r"( {0,3})(?:(#{1,6}|[-*+])( {1,4}))?(\x60?)([^\W\d]\w*)\4")


def topic_evidence(item, before, after, body, unique_right):
    """Match only strict growth of a uniform list with all previous entries in order."""
    if before == after:
        return None
    # Any identical, non-blank copy invalidates the list. A list that did
    # not grow can only qualify by dropping old blank rows.
    if (not unique_right and all(s.strip() for s in after)) or (
        len(before) >= len(after) and all(s.strip() for s in before)
    ):
        return None

    def nonempty(rows):
        for line, raw in enumerate(rows, 1):
            row = raw.removesuffix("\r").rstrip(" \t")
            if row:
                yield line, row

    head = nonempty(after)
    first_line, initial = next(head, (0, ""))
    first = ENTRY.fullmatch(initial)
    second = ENTRY.fullmatch(next(head, (0, ""))[1])
    if not first or not second:
        return None
    caption = None
    lead = first[2] or ""
    heading = False
    if lead.startswith("#"):
        if not all(item[field].casefold().endswith((".md", ".markdown")) for field in ("oldPath", "newPath")):
            return None
        marker = second[2]
        if not marker or first[1] != second[1]:
            return None
        if not marker.startswith("#") or len(marker) > len(lead):
            heading = True
            caption = first[5].casefold()

    # Each match must cover one complete physical line, including padding.
    # Blank lines preserve their original numbering. A skipped row is invalid.
    sample = second if heading else first
    prefix = re.escape(sample.string[: sample.start(5)])
    pattern = re.compile(r"^(?:" + prefix + r"([^\W\d]\w*)" + sample[4] + r")?[ \t]*\r?$", re.MULTILINE)
    skip = first_line if heading else 0
    rows = pattern.findall("\n".join(after[skip:]) if skip else body)
    if len(rows) != len(after) - skip:
        return None
    entries = list(map(str.casefold, rows))
    signals = set(entries)
    signals.discard("")
    topics = None
    if len(signals) == len(entries) - entries.count(""):
        # A caption is part of the text but never an indexed subject.
        topics = retained_topics(before, after, entries, skip, lead.startswith("#"))
    if caption is not None:
        signals.add(caption)
    return signals, topics


def retained_topics(before, after, entries, skip, has_title):
    cursor = 0
    previous = [cleaned for raw in before if (cleaned := raw.removesuffix("\r").rstrip(" \t"))]
    if not previous or (has_title and len(previous) < 2):
        return None
    exact = len(before) == len(previous)
    if skip:
        if previous[0] != after[skip - 1].removesuffix("\r").rstrip(" \t"):
            return None
        exact = exact and skip == 1 and before[0] == after[0]
        cursor = 1
    retained = {}
    added = set()
    insertions = []
    for line, word in enumerate(entries, skip + 1):
        if not word:
            exact = False
            continue
        raw = after[line - 1]
        if cursor < len(previous) and previous[cursor] == raw.removesuffix("\r").rstrip(" \t"):
            retained[word] = line
            if exact and before[cursor] != raw:
                exact = False
            cursor += 1
        else:
            added.add(word)
            insertions.append(("after", line, {word}))
    if cursor != len(previous) or not added:
        return None
    return TopicIndex(retained, added, insertions if exact else None)


@dataclass
class Evidence:
    key: str
    path: str
    signals: set
    changed: list
    defined: set
    used: set
    path_terms: set
    topics: TopicIndex | None = None


SCRIPT_SUFFIXES = (".ts", ".js", ".mts", ".cts", ".mjs", ".cjs")


@cache
def syntax():
    """Load a local, source-matched extension only for files that need it."""
    try:
        import _reader_syntax as native
    except ImportError:
        raise ValueError(
            "Build the local scripts/syntax extension or provide a checked plan to pack.py"
        ) from None
    folder = Path(__file__).with_name("syntax")
    inputs = ("Cargo.toml", "Cargo.lock", "build.rs", "src/lib.rs")
    require(
        hasattr(native, "sources")
        and native.sources() == tuple((folder / p).read_text(encoding="utf-8") for p in inputs),
        "Rebuild the local scripts/syntax extension for this Skill version",
    )
    return native


def comment_ranges(text, language="js"):
    """Expose exact offsets for independent offline parser checks."""
    return syntax().comment_ranges(text, language) or []


def marked(text, filename):
    if not filename.casefold().endswith(SCRIPT_SUFFIXES):
        return False
    # A multiline literal can change on an otherwise empty physical line.
    if "\x60" in text or ("\\" in text and ("\\\n" in text or "\\\r\n" in text)):
        return True
    # Classic scripts can also have legacy HTML line comments.
    return ("/" in text and ("//" in text or "/*" in text)) or (
        "-" in text and ("<!--" in text or "-->" in text)
    )


def script_view(text, filename, annotated):
    if annotated and text and filename.casefold().endswith(SCRIPT_SUFFIXES):
        view = syntax().analyze(text, filename.rsplit(".", 1)[1].casefold())
        if view is not None:
            return view
    return text, ("" if annotated and not text else None), ()


def code_evidence(text, filename):
    """Unsupported or incomplete programs are left intact, never reinterpreted."""
    return script_view(text, filename, marked(text, filename))[0]


def script_evidence(text, filename):
    defined = set(DECL.findall(text))
    return words(text), defined, set(CALL.findall(text)) - defined


@dataclass
class SourceLines:
    rows: list
    keys: list
    locations: list | range
    origins: dict | None = None


def compare_lines(texts, paths):
    # Always compare the same representation on both sides. A mixed pair
    # keeps original comparison keys, even when one side can be masked.
    annotated = any(marked(s, p) for s, p in zip(texts, paths))
    views = [script_view(s, p, annotated) for s, p in zip(texts, paths)]
    use_tokens = all(key is not None for _, key, _ in views)
    result = []
    for original, (evidence, signature, continued) in zip(texts, views):
        rows = evidence.split("\n")
        if not original or original.endswith("\n"):
            rows.pop()
        if use_tokens:
            keys = signature.split("\n")
            origins = dict(continued)
            if len(keys) > len(rows):
                keys.pop()
            require(len(keys) == len(rows), "Parser and source line counts differ")
            if "" in keys or "\r" in signature or "\u2028" in signature or "\u2029" in signature:
                locations = [i for i, key in enumerate(keys) if "\0" in key or i in origins]
                result.append(SourceLines(rows, [keys[i] for i in locations], locations, origins))
            else:
                # Every row has a token. Avoid copying the two parallel arrays.
                result.append(SourceLines(rows, keys, range(len(rows)), origins))
        else:
            keys = rows if original is evidence else original.split("\n")[: len(rows)]
            result.append(SourceLines(rows, keys, range(len(rows))))
    return result


def lcs_steps(left, right):
    """Bits indicating which right-hand prefixes increase the LCS length."""
    positions = {}
    for j, (_, key) in enumerate(right):
        positions[key] = positions.get(key, 0) | (1 << j)
    bits = 0
    for _, key in left:
        candidates = bits | positions.get(key, 0)
        bits = candidates & ~(candidates - ((bits << 1) | 1))
    return format(bits, f"0{len(right)}b")


def align_rows(left, right):
    """Hirschberg alignment of indexed rows. Equal text stays in source order."""
    first, end_l, end_r = 0, len(left), len(right)
    while first < min(end_l, end_r) and left[first][1] == right[first][1]:
        yield left[first][0], right[first][0]
        first += 1
    while first < min(end_l, end_r) and left[end_l - 1][1] == right[end_r - 1][1]:
        end_l -= 1
        end_r -= 1
    a, b = left[first:end_l], right[first:end_r]
    if len(a) == 1:
        for j, key in b:
            if key == a[0][1]:
                yield a[0][0], j
                break
    elif a and b:
        mid = len(a) // 2
        # A split gains the next prefix step and loses the next suffix step.
        fwd = lcs_steps(a[:mid], b)[::-1]
        rev = lcs_steps(a[mid:][::-1], b[::-1])
        value = best = split = 0
        for j, (gain, loss) in enumerate(zip(fwd, rev), 1):
            value += (gain == "1") - (loss == "1")
            if value > best:
                best = value
                split = j
        yield from align_rows(a[:mid], b[:split])
        yield from align_rows(a[mid:], b[split:])
    for (i, _), (j, _) in zip(left[end_l:], right[end_r:], strict=True):
        yield i, j


def repeated_changes(left, right, common):
    """Ignore rows absent on the opposite side when finding anchors, not when reporting edits."""
    a = [(i, key) for i, key in enumerate(left) if key in common]
    b = [(j, key) for j, key in enumerate(right) if key in common]
    x = y = 0
    for i, j in align_rows(a, b):
        if x < i or y < j:
            yield x, i, y, j
        x, y = i + 1, j + 1
    if x < len(left) or y < len(right):
        yield x, len(left), y, len(right)


def edit_ranges(left, right, script):
    matcher = difflib.SequenceMatcher(None, left, right)
    if script and matcher.bpopular:
        common = set(left).intersection(right)
        # Each distinct key needs a bit per right row. For large, diverse
        # programs keep ordinary anchors and recover just the dropped runs.
        if len(common) * len(right) <= 32_000_000:
            yield from repeated_changes(left, right, common)
            return
    for kind, a, b, c, d in matcher.get_opcodes():
        if kind == "equal":
            continue
        if script and matcher.bpopular and kind == "replace":
            # A replacement has no common non-popular anchor left.
            relevant = matcher.bpopular.intersection(left[a:b])
            if relevant:
                for i, j, k, l in repeated_changes(left[a:b], right[c:d], relevant):
                    yield a + i, a + j, c + k, c + l
                continue
        yield a, b, c, d


def document_edits(left, right, right_rows=None):
    """Follow unique anchors in order. Defer repeats or crossed anchors to the full matcher."""
    if right_rows is None:
        right_rows = set(right)
    n, m = len(left), len(right)
    if len(right_rows) != m or len(left_rows := set(left)) != n:
        yield from edit_ranges(left, right, False)
        return
    # The first remaining shared row on each side is forced if identical:
    # it cannot match later and all preceding rows lack a counterpart.
    # Dropping unique keys cannot activate the popular-row heuristic.
    i = j = 0
    while i < n or j < m:
        if i < n and j < m and left[i] == right[j]:
            i += 1
            j += 1
            continue
        a, b = i, j
        while i < n and left[i] not in right_rows:
            i += 1
        while j < m and right[j] not in left_rows:
            j += 1
        if (i == n) != (j == m) or (i < n and left[i] != right[j]):
            for p, q, u, v in edit_ranges(left[a:], right[b:], False):
                yield a + p, a + q, b + u, b + v
            return
        yield a, i, b, j


def changed_ranges(previous, current, paths, right_rows=None):
    left, right = previous.keys, current.keys
    if right_rows is not None:
        for a, b, c, d in document_edits(left, right, right_rows):
            yield "after", current, c, d
            yield "before", previous, a, b
        return
    start, end_left, end_right = 0, len(left), len(right)
    tokenized = previous.origins is not None and current.origins is not None
    script = tokenized or (
        max(end_left, end_right) >= 200 and all(p.casefold().endswith(SCRIPT_SUFFIXES) for p in paths)
    )
    if script:
        while start < end_left and start < end_right and left[start] == right[start]:
            start += 1
        while end_left > start and end_right > start and left[end_left - 1] == right[end_right - 1]:
            end_left -= 1
            end_right -= 1
        if start == end_left and start == end_right:
            return
        left, right = left[start:end_left], right[start:end_right]
    for a, b, c, d in edit_ranges(left, right, script):
        yield "after", current, start + c, start + d
        yield "before", previous, start + a, start + b


def changed_words(view, i):
    result = words(view.rows[i])
    if not result and view.origins and i in view.origins:
        # Attribute an otherwise blank literal continuation only if the
        # opening line unambiguously starts with a binding or direct call.
        first = view.rows[view.origins[i]]
        match = re.match(
            r"^\s*(?:(?:export\s+)?(?:const|let|var)\s+([^\W\d]\w*)(?:\s*:[^=;\n]+)?\s*=|(?:await\s+)?([^\W\d]\w*)\s*\()\s*[\x60'\x22]",
            first,
        )
        if match:
            result.add((match[1] or match[2]).casefold())
    return result


def inspect(item, data):
    key = item["key"]
    path = item.get("newPath") or item.get("oldPath")
    texts = []
    paths = []
    metadata_only = False
    for side, field in (("before", "oldPath"), ("after", "newPath")):
        blob = data.get((key, side), b"")
        paths.append(item.get(field) or path)
        if pack.line_count(blob) is None:
            metadata_only = True
            texts.append("")
        else:
            texts.append(blob.decode("utf-8"))
    if metadata_only:
        # The reader presents the whole file as metadata if either side is binary.
        side = 1 if texts[1] else 0
        text = code_evidence(texts[side], paths[side])
        signals, defined, used = script_evidence(text, path)
        return Evidence(key, path, signals, [], defined, used, words(path))
    previous, current = compare_lines(texts, paths)
    before, after = previous.rows, current.rows
    body = "\n".join(after if after else before)
    topics = None
    right_rows = None
    parsed = None
    if (
        before
        and after
        and all((item.get(f) or "").casefold().endswith(TEXT_INDEX) for f in ("oldPath", "newPath"))
    ):
        right_rows = set(after)
        parsed = topic_evidence(item, before, after, body, len(right_rows) == len(after))
        if parsed:
            signals, topics = parsed
    if topics and topics.insertions is not None:
        changes = topics.insertions
    else:
        changes = []
        for side, view, lo, hi in changed_ranges(previous, current, paths, right_rows):
            rows, locations = view.rows, view.locations
            changes.extend(
                (side, i + 1, changed_words(view, i))
                for i in locations[lo:hi]
                if view.origins is not None or rows[i].strip()
            )
    if parsed:
        # Every non-blank member has exactly one word. A declaration can
        # cross lines, but the grammar cannot contain a call.
        defined, used = set(DECL.findall(body)), set()
    else:
        signals, defined, used = script_evidence(body, path)
    return Evidence(key, path, signals, changes, defined, used, words(path), topics)


def prepare(spec, data):
    """Process staged bytes in batches, resolving dependencies globally. Both full sides are resident."""
    ctx = spec["context"]
    goals = ctx["goals"]
    claims = ctx.get("claims")
    require(claims is None or isinstance(claims, list), "Expected a list of boundary statements")
    require(isinstance(goals, list), "Expected a list of goals")
    require(goals or spec.get("decision", {}).get("mode") == "flat", "Describe at least one behavior")
    sources = set()
    require(isinstance(ctx.get("sources", []), list), "Expected evidence sources")
    for source in ctx.get("sources", []):
        pack.unique_id(source, sources)
    for claim in claims or []:
        pack.check_fields(claim, "sourceId relation", "sourceId relation")
        require(
            claim["sourceId"] in sources and claim["relation"] in ("combine", "separate"),
            "Unknown source or unsupported boundary statement",
        )
    ids = set()
    labels = set()
    outcomes = {}
    for g in goals:
        pack.unique_id(g, ids)
        require(
            isinstance(g.get("sourceIds"), list) and g["sourceIds"] and set(g["sourceIds"]) <= sources,
            "Link behavior evidence to a source",
        )
        require(
            g["impact"] in IMPACT
            and isinstance(g["terms"], list)
            and g["terms"]
            and all(isinstance(t, str) and t.strip() for t in g["terms"]),
            "Missing impact or terms",
        )
        for field in ("title", "when", "result", "excludes", "risk"):
            require(isinstance(g[field], str) and g[field].strip(), "Missing behavior evidence")
        pack.feature(g, outcomes)
        label = pack.display_name(g["title"])
        require(label not in labels, "Distinguish the named behaviors")
        labels.add(label)
    if spec.get("decision", {}).get("mode") == "flat":
        validate_decision(spec["decision"], {f["key"] for f in spec["files"]}, ids)
        return {}
    docs = {}
    for i in range(0, len(spec["files"]), BATCH):
        for f in spec["files"][i : i + BATCH]:
            require(f["key"] not in docs, "Duplicate file key")
            docs[f["key"]] = inspect(f, data)
    validate_decision(spec.get("decision", {}), docs, ids)
    return docs


def validate_decision(decision, docs, ids):
    pack.check_fields(decision, "mode placements")
    require(decision.get("mode") in (None, "flat", "separate", "combine"), "Unknown decision")
    require(isinstance(decision.get("placements", {}), dict), "Expected per-file placements")
    for key, placed in decision.get("placements", {}).items():
        require(
            key in docs
            and isinstance(placed, list)
            and placed
            and len(placed) == len(set(placed))
            and set(placed) <= ids,
            "Unknown or repeated manual assignment",
        )
    require(
        not (decision.get("mode") in ("flat", "combine") and decision.get("placements")),
        "Confirm whether to replace the existing placements before changing reading mode",
    )


def apply_reply(previous, reply, docs, ids):
    """Extend answers by file. Never discard a previous decision without explicit replacement."""
    pack.check_fields(reply, "mode placements replace")
    require(type(reply.get("replace", False)) is bool, "Invalid replacement flag")
    change = {k: v for k, v in reply.items() if k != "replace"}
    validate_decision(change, docs, ids)
    old, new = previous.get("placements", {}), change.get("placements", {})
    if reply.get("replace"):
        mode = change.get("mode")
        if mode in ("combine", "flat") or (mode == "separate" and old.keys() <= new.keys()):
            return change
        return None
    mode = change.get("mode") or previous.get("mode")
    if (
        previous.get("mode")
        and mode != previous["mode"]
        or mode in ("flat", "combine")
        and old
        or any(set(new[k]) != set(old[k]) for k in new.keys() & old.keys())
    ):
        return None
    merged = {**previous, **change, "placements": {**old, **new}}
    if mode:
        merged["mode"] = mode
    validate_decision(merged, docs, ids)
    return merged


def vocabulary(goals):
    lexicon = {g["id"]: words(" ".join(g["terms"])) for g in goals}
    freq = Counter(term for terms in lexicon.values() for term in terms)
    return {gid: {t for t in terms if freq[t] == 1} for gid, terms in lexicon.items()}


def score(doc, terms):
    changed = set().union(*(row[2] for row in doc.changed))
    return 4 * len(changed & terms) + 2 * len(doc.signals & terms) + len(doc.path_terms & terms)


def connected(docs):
    declarations = defaultdict(list)
    for doc in docs.values():
        for symbol in doc.defined:
            declarations[symbol].append(doc.key)
    neighbors = defaultdict(set)
    for doc in docs.values():
        for name in doc.used:
            found = declarations.get(name, [])
            if len(found) == 1:
                neighbors[doc.key].add(found[0])
                neighbors[found[0]].add(doc.key)
    return neighbors


def assign(docs, goals, placed, lexicon, *, primary=None):
    owners = {}
    additions = {}
    for key, doc in docs.items():
        if key in placed:
            owners[key] = set(placed[key])
            continue
        scores = {gid: score(doc, terms) for gid, terms in lexicon.items()}
        best = max(scores.values())
        if best:
            owners[key] = {g for g, value in scores.items() if value >= 0.65 * best}
            # Respect the existing strong match. Add peers only if it
            # actually names one of the newly inserted index entries.
            if doc.topics and any(lexicon[g] & doc.topics.added for g in owners[key]):
                extra = {g for g, terms in lexicon.items() if terms & doc.topics.retained.keys()} - owners[
                    key
                ]
                if extra:
                    additions[key] = extra
        elif len(goals) == 1:
            owners[key] = {goals[0]["id"]}
    neighbors = connected(docs)
    while True:
        more = {}
        for key in docs.keys() - owners.keys():
            candidates = set().union(*(owners[n] for n in neighbors[key] if n in owners))
            if candidates:
                more[key] = candidates
        if not more:
            break
        owners.update(more)
    # Retained entries are local reading evidence, never call-graph edges.
    if additions:
        if primary is not None:
            primary.update(owners)
        for key, extra in additions.items():
            owners[key] = owners[key] | extra
    return owners


def question(docs, goals, keys, why):
    related = [docs[k].path for k in docs if k in keys]
    names = "、".join(g["title"] for g in goals)
    return dict(
        reason=why,
        files=related,
        goals=[g["id"] for g in goals],
        prompt=f"{why}。涉及 {names} 和 {len(related)} 个文件（{'、'.join(related[:4])}"
        + ("等，完整清单见 files" if len(related) > 4 else "")
        + "）。建议独立验收的结果分开，共用实现保留多个归属。"
        "合并后只读一份概览，也可以暂不拆分。你希望如何安排？",
        options=["separate", "combine", "flat"],
        allowPlacements=True,
    )


def clarify(questions, previous, docs):
    for item in questions:
        if previous:
            prior = previous.get("placements", {})
            item.update(
                allowReplace=True,
                previous=previous,
                protectedFiles=[d.path for k, d in docs.items() if k in prior],
            )
            item["prompt"] += " 已确定的归属会保留。若要改用全新方案，请明确替换原选择，并写全新方案。"
        if item.get("unresolved") or item.get("absentGoals"):
            item["prompt"] += " 保留分组时，请补充未决文件或尚无归属的目标。"
    return questions


def resolve(spec, docs):
    ctx, choice = spec["context"], spec.get("decision", {})
    goals, mode = ctx["goals"], choice.get("mode")
    if mode == "flat":
        return [], {}, {}, []
    lexicon = vocabulary(goals)
    placed = choice.get("placements", {})
    primary = {}
    owners = assign(docs, goals, placed, lexicon, primary=primary)
    if primary:
        # An unchanged topic cannot establish a missing goal or resolve a
        # pre-existing overlap. Check both sides of the proposed expansion.
        original = boundaries(ctx, choice, docs, lexicon, primary)
        if original[3]:
            return original
    return boundaries(ctx, choice, docs, lexicon, owners)


def boundaries(ctx, choice, docs, lexicon, owners):
    goals, mode = ctx["goals"], choice.get("mode")
    placed = choice.get("placements", {})
    claims = {c["relation"] for c in (ctx.get("claims") or [])}
    unassigned = docs.keys() - owners.keys()
    if mode is None:
        if len(claims) > 1 or (claims == {"combine"} and placed):
            conflict = (
                "两份依据对是否一起验收有冲突"
                if len(claims) > 1
                else "合并验收的依据与用户指定的分组归属有冲突"
            )
            return (
                goals,
                owners,
                lexicon,
                [
                    question(
                        docs,
                        goals,
                        docs.keys(),
                        conflict + "，请明确选择验收方式" + ("，另有文件待指定归属" if unassigned else ""),
                    )
                    | {
                        "requiresMode": True,
                        "unresolved": [d.path for k, d in docs.items() if k in unassigned],
                    }
                ],
            )
        if len(goals) > 1 and not claims and not placed and not unassigned:
            same = defaultdict(list)
            for g in goals:
                owned = tuple(k for k in docs if g["id"] in owners[k])
                if owned:
                    same[owned].append(g)
            overlap = [(keys, items) for keys, items in same.items() if len(items) > 1]
            if overlap:
                affected = {g["id"] for _, items in overlap for g in items}
                keys = {k for members, _ in overlap for k in members}
                q = question(
                    docs, [g for g in goals if g["id"] in affected], keys, "多个结果的阅读范围完全重合"
                )
                q["overlapSets"] = [[g["id"] for g in items] for _, items in overlap]
                if len(affected) != len(goals) or len(overlap) > 1:
                    q["partial"] = True
                    q["prompt"] += " 合并模式适用于全部目标。若只合并其中一部分，请由宿主按指定边界另做方案。"
                return goals, owners, lexicon, [q]
    if mode == "combine" or (not mode and claims == {"combine"} and not placed):
        titles = [g["title"] for g in goals]
        label = "与".join(titles)
        outcome = goals[0].get("feature")
        same_feature = outcome and all(g.get("feature") == outcome for g in goals)
        # The scope retains every criterion verbatim, even on a compact label.
        if len(label) > 64:
            label = outcome["title"] if same_feature else f"{titles[0][:36].rstrip()}等 {len(goals)} 项"
        combined = dict(
            id="combined",
            title=label,
            when="或".join(g["when"] for g in goals),
            result="；".join(g["result"] for g in goals),
            excludes="上述验收行为以外的流程",
            combinedScope="分别核对"
            + "、".join(g["title"] for g in goals)
            + "的触发与结果。只含本次约定的这些行为。",
            impact=max(goals, key=lambda g: RANK[IMPACT[g["impact"]]])["impact"],
            risk="；".join(g["risk"] for g in goals),
            rule="、".join(dict.fromkeys(g["rule"] for g in goals if g.get("rule"))),
            sourceIds=list(dict.fromkeys(s for g in goals for s in g.get("sourceIds", []))),
        )
        if same_feature:
            combined["feature"] = outcome
        return (
            [combined],
            {k: {"combined"} for k in docs},
            {"combined": words(" ".join(t for goal in goals for t in goal["terms"]))},
            [],
        )
    if unassigned:
        return (
            goals,
            owners,
            lexicon,
            [
                question(docs, goals, unassigned, "改动和调用关系不足以确定这些文件的归属")
                | {"unresolved": [d.path for k, d in docs.items() if k in unassigned]}
            ],
        )
    absent = {g["id"] for g in goals} - set().union(*owners.values())
    if absent:
        return (
            goals,
            owners,
            lexicon,
            [
                question(
                    docs,
                    goals,
                    docs.keys(),
                    "缺少独立变更证据的目标为"
                    + "、".join(g["title"] for g in goals if g["id"] in absent)
                    + "，请核对范围",
                )
                | {"absentGoals": sorted(absent)}
            ],
        )
    return goals, owners, lexicon, []


def locate(doc, terms):
    hits = [
        (len(tokens & terms), side == "after", -line, side)
        for side, line, tokens in doc.changed
        if tokens & terms
    ]
    if hits:
        _, _, negative_line, side = max(hits)
        return dict(line=-negative_line, side=side)
    if doc.topics:
        retained = terms & doc.topics.retained.keys()
        if retained:
            return dict(line=min(doc.topics.retained[w] for w in retained), side="after")
        # A path or an explicit placement may select an index with no entry
        # for this behavior. Keep membership, not an arbitrary line.
        return {}
    if doc.changed:
        side, number, _ = doc.changed[0]
        return dict(line=number, side=side)
    return {}


AUXILIARY = re.compile(
    r"(?:^|/)(?:__tests__|tests?|specs?|docs?)/|(?:^|[./_-])(?:spec|test|snap)\.|\.(?:mdx?|rst|txt|snap)$",
    re.I,
)


SUPPORT = re.compile(
    r"(?:^|/)(?:analytics|telemetry|metrics)/|\.(?:css|less|scss|sass|styl)$", re.I
)


def guide(context, goals, owners, lexicon, docs):
    groups = []
    for g in goals:
        gid = g["id"]
        keys = [k for k in docs if gid in owners[k]]
        terms = lexicon[gid]
        purpose = f"{g['when']}时，{g['result']}。"
        group = dict(
            id=gid,
            title=g["title"],
            purpose=purpose,
            scope=g.get("combinedScope")
            if gid == "combined" and "combinedScope" in g
            else f"核对{g['title']}的触发与结果，不含{g['excludes']}。",
            importance=IMPACT[g["impact"]],
            reason=g["risk"],
            fileIds=keys,
            sourceIds=g.get("sourceIds", []),
            focus=[],
            sharedReasons={},
        )
        if "feature" in g:
            group["feature"] = g["feature"]
        indexes = {k: locate(docs[k], terms) for k in keys if docs[k].topics}

        def priority(k):
            doc = docs[k]
            changed = set().union(*(row[2] for row in doc.changed)) & terms
            content = doc.signals & terms
            path = doc.path_terms & terms
            # A path-only hint must never displace an actual changed line.
            # Prefer a dedicated implementation within each evidence tier.
            tier = 3 if changed else 2 if content else 1 if path else 0
            hits = 4 * len(changed) + 2 * len(content) + len(path)
            return (tier, k not in indexes, not AUXILIARY.search(doc.path),
                    not SUPPORT.search(doc.path), len(owners[k]) == 1, hits, bool(doc.defined & terms))

        # Equal evidence should not reshuffle when a file list is reversed.
        order = sorted(sorted(keys, key=lambda k: (docs[k].path, k)), key=priority, reverse=True)
        # A named outcome can cover a broader behavior. Leave room for more anchors.
        # Determine the quota before sorting can put a shared file at either
        # end. Retain at least one ordinary anchor even with many shared files.
        shared_anchors = {k: (indexes[k] if k in indexes else locate(docs[k], terms))
                          for k in keys if len(owners[k]) > 1}
        located = sum(bool(point) for point in shared_anchors.values())
        limit = 6 if "feature" in g else max(1, min(3, 5 - located))
        ordinary = 0
        for key in order:
            doc = docs[key]
            shared = len(owners[key]) > 1
            if not shared and ordinary >= limit:
                continue
            index = key in indexes
            if shared:
                loc = shared_anchors[key]
            else:
                loc = indexes[key] if index else locate(doc, terms)
            if shared:
                where = (
                    ("新" if loc.get("side") == "after" else "旧") + "侧第 " + str(loc.get("line")) + " 行"
                    if loc
                    else "文件变化摘要"
                )
                if index and not loc:
                    group["sharedReasons"][key] = (
                        f"索引 {doc.path} 中未找到「{g['title']}」对应的条目，需核对与「{g['result']}」的关系。{g['risk']}"
                    )
                elif index:
                    group["sharedReasons"][key] = (
                        f"索引 {doc.path} 中「{g['title']}」的条目在{where}，需与实现对照。{g['risk']}"
                    )
                else:
                    group["sharedReasons"][key] = (
                        f"看 {doc.path} 的{where}，核对「{g['title']}」能否{g['result']}。{g['risk']}"
                    )
            if not loc:
                if shared:
                    group["pending"] = True
                continue
            if not shared:
                ordinary += 1
            if index:
                ask = f"看 {doc.path}，索引中「{g['title']}」的条目与「{g['result']}」对应的实现是否一致？"
            elif shared or not group["focus"]:
                ask = f"看 {doc.path}，{g['when']}时，能否保证{g['result']}？"
            else:
                ask = f"{doc.path} 中的改动能否覆盖「{g['title']}」的边界条件？"
            if g.get("rule") and not group["focus"]:
                ask += f" 是否符合约定「{g['rule']}」？"
            group["focus"].append(
                dict(
                    id="q" + str(len(group["focus"]) + 1),
                    fileId=key,
                    question=ask,
                    rationale=g["risk"],
                    **loc,
                )
            )
        if not group["focus"]:
            if g.get("rule"):
                group["scope"] += f" 核对约定「{g['rule']}」。"
            group["pending"] = True
        groups.append(group)
    return dict(
        revision=1,
        sources=context.get("sources", []),
        modules=groups,
        openQuestions=[],
        preferFlat=not groups,
    )


def run(stage, destination, respond=None, *, supplied_answer=False, prepared=None, portable=False):
    """Time through validation and publication. Pause without writing if uncertain."""
    start = perf_counter()
    spec, data = pack.read_stage(stage) if prepared is None else prepared
    if spec.get("decision") is None:
        spec["decision"] = {}
    require(isinstance(spec["decision"], dict), "Expected a decision object")
    docs = prepare(spec, data)
    loaded = perf_counter()
    goals, owners, lexicon, questions = resolve(spec, docs)
    require(
        not supplied_answer or (questions and respond is not None),
        "Unexpected --answer. Check the staged decision before using this reply.",
    )
    clarify(questions, spec["decision"], docs)
    if questions and respond is None:
        return {"questions": questions, "decision": spec.get("decision", {}), "published": False}
    asked = questions
    if questions:
        reply = respond(questions)
        previous = spec.get("decision", {})
        if reply is None:
            require(not supplied_answer, "A supplied answer must be a decision object")
            return dict(published=False, questions=questions, decision=previous)
        ids = {g["id"] for g in goals}
        new_choice = apply_reply(previous, reply, docs, ids)
        unresolved = docs.keys() - owners.keys()
        required = previous.get("placements", {}).keys() | unresolved
        if (
            new_choice is not None
            and reply.get("replace")
            and new_choice.get("mode") == "separate"
            and not required <= new_choice.get("placements", {}).keys()
        ):
            new_choice = None
        if new_choice is not None:
            attempt = {**spec, "decision": new_choice}
            proposed, assigned_owners, dictionary, more = resolve(attempt, docs)
            if not more:
                goals, owners, lexicon = proposed, assigned_owners, dictionary
            elif not reply.get("replace"):
                return dict(published=False, questions=clarify(more, new_choice, docs), decision=new_choice)
            else:
                new_choice = None
        if new_choice is None:
            pending = question(
                docs,
                goals,
                docs.keys(),
                "回答会改动原选择或缺少替换信息。若要替换，请指定模式，按组时列出所有原手工文件和待决文件的新归属",
            )
            pending.update(allowReplace=True, requested=reply, requiredKeys=sorted(required))
            return dict(published=False, questions=clarify([pending], previous, docs), decision=previous)
    assigned = perf_counter()
    spec["plan"] = guide(spec["context"], goals, owners, lexicon, docs)
    guided = perf_counter()
    manifest = pack.build(spec, data, destination, portable=portable)
    done = perf_counter()
    return dict(
        published=True,
        questions=asked,
        manifest=manifest,
        stagesMs=dict(
            context=(loaded - start) * 1000,
            assignment=(assigned - loaded) * 1000,
            guidance=(guided - assigned) * 1000,
            packageCheck=(done - guided) * 1000,
            total=(done - start) * 1000,
        ),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--answer", help="A relative reply JSON file inside the staging directory")
    args = parser.parse_args()

    def respond(_):
        return json.loads(pack.local(args.stage.parent, args.answer))

    result = run(
        args.stage,
        args.output,
        respond=respond if args.answer is not None else None,
        supplied_answer=args.answer is not None,
    )
    if not result["published"]:
        print(json.dumps(result, ensure_ascii=False))
        return 2
    manifest = result["manifest"]
    print(
        json.dumps(
            dict(
                snapshotId=manifest["snapshotId"],
                files=len(manifest["files"]),
                groups=len(manifest["plan"]["modules"]),
                pendingGroups=pack.pending_count(manifest),
                transport="portable" if (args.output / "blobs").is_dir() else "workspace",
                manifest=str(args.output / "manifest.json"),
                stagesMs=result["stagesMs"],
            ),
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (KeyError, TypeError, ValueError, AttributeError, OSError) as err:
        raise SystemExit(
            "Check the local evidence and package: "
            + (str(err) if type(err) is ValueError else type(err).__name__)
        ) from None
