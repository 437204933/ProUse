"""Additional deterministic edit and word comparison on synthetic mixed-format documents."""

from pathlib import Path
from random import Random
import sys
import hashlib
import json
from index_oracle import implementation
from run import fingerprint, canonical


def generate():
    rng = Random(50112)
    actions = ["- ", "+ ", "* ", "", "  ", " # ", "## ", "### ", "-    "]
    terms = [
        "é",
        "e\u0301",
        "ß",
        "SS",
        "不同",
        "type",
        "reopen",
        "reprint",
        "_1",
        "_",
        "3",
        "π",
        "ｏｐｅｎ",
        "ɪ",
        "One",
        "ǽ",
    ]
    for i in range(12000):
        prefix = rng.choice(actions)
        ext = rng.choice(["txt", "md", "md", "rst", "Markdown"])
        tick = rng.choice(["", "`"])
        word = lambda s: prefix + tick + s + tick
        old = [word(t) for t in rng.sample(terms, rng.randint(1, 7))]
        if i % 5 == 0:
            old.insert(0, rng.choice(["# Guide", " ## Guide", "## type", ""]))
        if i % 7 == 0:
            old.insert(0, "")
        current = old[:]
        current.insert(rng.randrange(len(old) + 1), word(rng.choice(terms + ["refresh"])))
        for _ in range(rng.randrange(5)):
            k = rng.randrange(len(current))
            op = rng.randrange(5)
            if op == 0:
                current[k] += rng.choice(["\t", " ", "\r", "  \r", "   ", "\r  ", "\r\r", "?", "()", "\r\n"])
            elif op == 1:
                current.insert(k, rng.choice(["", "\t", " ", current[k], "## Section", "### Footer"]))
            elif op == 2:
                current[k] = current[k].swapcase()
            elif op == 3:
                rng.shuffle(current)
            else:
                current[k] = rng.choice(actions) + rng.choice(terms)
        yield ext, "\n".join(old), "\n".join(current)


def check(first, second, out):
    versions = list(map(fingerprint, (first, second)))
    src, dst = map(implementation, (first, second))
    h = hashlib.sha256()
    active = count = 0
    for i, (suffix, a, b) in enumerate(generate()):
        h.update(canonical([suffix, a, b]))
        item = dict(key="d", oldPath="old." + suffix, newPath="new." + suffix)
        data = {("d", "before"): a.encode(), ("d", "after"): b.encode()}
        s, t = (module.inspect(item, data) for module in (src, dst))
        count += 1
        for key in ("signals", "changed", "path_terms", "defined", "used"):
            assert getattr(s, key) == getattr(t, key), (i, key, a, b)
        assert bool(s.topics) == bool(t.topics), (i, "topics", a, b)
        if s.topics:
            active += 1
            assert s.topics.added == t.topics.added and s.topics.retained == t.topics.retained, (i, a, b)
    assert versions == list(map(fingerprint, (first, second)))
    result = dict(count=count, eligible=active, versions=versions, inputHash=h.hexdigest(), discrepancies=0)
    with out.open("x") as f:
        json.dump(result, f, indent=2)
    print(count, active, "consistent")


if __name__ == "__main__":
    check(*map(Path, sys.argv[1:]))
