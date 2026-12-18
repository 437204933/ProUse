"""Paired synthetic difference checks independent of the frozen accuracy corpus."""

import itertools
import json
from pathlib import Path
from random import Random
import subprocess
import sys
from time import perf_counter
from run import fingerprint, stats

AST = r"""
const babel=require('@babel/parser');
const pairs=JSON.parse(require('fs').readFileSync(0,'utf8'));
function tree(src,suffix) {
  let program=babel.parse(src,{
    sourceType:['cjs','cts'].includes(suffix)?'script':'module',
    plugins:suffix.endsWith('ts')?['typescript']:[],
    attachComment:false
  }).program;
  return JSON.stringify(program,(k,v)=>['loc','start','end','extra','range','comments'].includes(k)?undefined:v);
}
process.stdout.write(JSON.stringify({
  version:require('@babel/parser/package.json').version,
  diff:pairs.map(([suffix,a,b])=>tree(a,suffix)!==tree(b,suffix))
}));
"""


def paired_examples():
    for suffix in ("js", "mjs", "cjs", "ts", "mts", "cts"):
        for eol in ("\r", "\u2028", "\u2029", "\r\u2028\u2029"):
            note = "/* hidden()" + eol + " andIgnored */"
            for category, template in [
                ("after", "tick(); @"),
                ("before", "@ tick();"),
                ("within", "tick(@);"),
                ("members", "obj.return @(x);"),
                ("members", "obj?.yield @(x);"),
                ("call", "async @(arg);"),
                ("property", "const obj={return @ (x) {}};"),
                ("property", "class Example {return @ (x) {}}"),
                ("property", "const obj={return @ : 1};"),
                ("statement", "function fn(){return @ (x);}"),
                ("peer", "first(); @ second();"),
                ("return", "function fn(){return @ value;}"),
                ("yield", "function* fn(){yield @ value;}"),
                ("label", "loop: while(true){break @ loop;}"),
                ("label", "loop: while(true){continue @ loop;}"),
                ("async", "async @ function fn(){}"),
                ("noop", "function fn(){return @;}"),
            ]:
                yield suffix, template.replace("@", ""), template.replace("@", note), category, 1
        for note in ("", " // hidden()"):
            for old, new in [("", "\n"), ("\t\n", "    \n"), ("  \n", "\n"), ("", "\n\n"), ("", "\u2028\n")]:
                for context in (
                    "const msg = \x60a\n@b\x60;",
                    "msg(\x60a\n@b\x60);",
                    "const msg = \x60a $" + "{value}\n@b\x60;",
                ):
                    yield (
                        suffix,
                        context.replace("@", old) + note,
                        context.replace("@", new) + note,
                        "template",
                        2,
                    )
            for eol in ("\n", "\r\n"):
                yield (
                    suffix,
                    ("const msg='a\\" + eol + " \\" + eol + "b';" + note),
                    ("const msg='a\\" + eol + "   \\" + eol + "b';" + note),
                    "string",
                    2,
                )


def ast_check(group):
    pairs = list(paired_examples())
    out = json.loads(
        subprocess.run(
            ["node", "-e", AST],
            input=json.dumps(pairs),
            capture_output=True,
            text=True,
            check=True,
            timeout=30,
        ).stdout
    )
    missed = []
    counts = {}
    for i, ((ext, a, b, key, line), changed) in enumerate(zip(pairs, out["diff"], strict=True)):
        counts.setdefault(key, [0, 0])[int(changed)] += 1
        file = "s." + ext
        doc = group.inspect(
            dict(key="x", oldPath=file, newPath=file),
            {("x", "before"): a.encode(), ("x", "after"): b.encode()},
        )
        ok = bool(doc.changed) == changed and not doc.signals.intersection({"hidden", "andignored"})
        if key in ("template", "string"):
            ok &= group.locate(doc, {"msg"}) == dict(side="after", line=line) and any(
                "msg" in t for _, _, t in doc.changed
            )
        if not ok:
            missed.append(
                dict(index=i, ext=ext, case=key, expected=changed, editedLines=[n for _, n, _ in doc.changed])
            )
    return dict(
        babel=out["version"],
        count=len(pairs),
        unchanged=out["diff"].count(False),
        changed=out["diff"].count(True),
        byKind=counts,
        issues=missed,
    )


def reference(a, b):
    # Conventional dynamic programming, independent of the bit-vector implementation.
    row = [0] * (len(b) + 1)
    for x in a:
        r = [0]
        for j, y in enumerate(b):
            r.append(row[j] + 1 if x == y else max(row[j + 1], r[j]))
        row = r
    return row[-1]


def verify(group, a, b):
    x = y = length = 0
    for i, j, k, l in group.repeated_changes(a, b, set(a).intersection(b)):
        assert x <= i <= j <= len(a) and y <= k <= l <= len(b)
        assert a[x:i] == b[y:k] and (i != j or k != l)
        length += i - x
        x, y = j, l
    assert a[x:] == b[y:]
    assert length + len(a) - x == reference(a, b)


def difference_check(group):
    words = ["".join(t) for n in range(6) for t in itertools.product("ax", repeat=n)]
    for a, b in itertools.product(words, repeat=2):
        verify(group, a, b)
    r = Random(1209)
    for _ in range(500):

        def sequence():
            return "".join(r.choices("abxyz", k=r.randrange(80)))

        verify(group, sequence(), sequence())
    for _ in range(20):
        a = "".join(r.choices("xzdef", k=r.randrange(200, 270)))
        b = "".join(r.choices("xzefg", k=r.randrange(200, 270)))
        verify(group, a, b)
    return len(words) ** 2 + 520


def pressure(group):
    rows = {}
    for size in (200, 4000, 10000):
        for key, unit in [("identical", "stamp();\n"), ("alternating", "stamp();\nidle();\n")]:
            block = unit * (size // unit.count("\n"))
            previous = "old();\n" + block + "past();\n"
            next_text = "newCall();\nextra();\n" + block.replace("stamp();", "stamp(); // note") + "now();\n"
            times = []
            for _ in range(10):
                start = perf_counter()
                doc = group.inspect(
                    dict(key="x", oldPath="f.ts", newPath="f.ts"),
                    {("x", "before"): previous.encode(), ("x", "after"): next_text.encode()},
                )
                times.append(1000 * (perf_counter() - start))
                assert [(s, n) for s, n, _ in doc.changed] == [
                    ("after", 1),
                    ("after", 2),
                    ("before", 1),
                    ("after", size + 3),
                    ("before", size + 2),
                ]
                assert not any(w & {"stamp", "idle", "note"} for _, _, w in doc.changed)
            rows[key + str(size)] = dict(raw=times, summary=stats(times))
    # Large enough to cross the mask budget. Rare rows become the initial anchors.
    lines = [f"unique{i}();\n" for i in range(6600)]
    block = ["hit();\n"] * 300
    a = lines + ["p();\n"] + block + ["q();\n"]
    b = lines + ["x();\n", "y();\n"] + block + ["z();\n"]
    edits = list(group.edit_ranges(a, b, True))
    assert edits == [(6600, 6601, 6600, 6602), (6901, 6902, 6902, 6903)], edits
    return rows


if __name__ == "__main__":
    src, destination = map(Path, sys.argv[1:])
    version = fingerprint(src)
    sys.path.insert(0, str(src / "scripts"))
    import group

    result = dict(
        version=version, ast=ast_check(group), alignmentPairs=difference_check(group), stress=pressure(group)
    )
    assert fingerprint(src) == version
    with destination.open("x") as f:
        json.dump(result, f, indent=2)
    a = result["ast"]
    print(
        "AST",
        a["count"],
        a["unchanged"],
        a["changed"],
        len(a["issues"]),
        a["issues"][:1],
        "alignment",
        result["alignmentPairs"],
    )
    print({k: round(v["summary"]["median"], 3) for k, v in result["stress"].items()})
    assert not a["issues"]
