"""Offline synthetic-only cross-check using an independent JS parser. Never execute the examples."""

import argparse
import json
from pathlib import Path
import subprocess
import sys

from run import CURRENT, fingerprint

PARSER = r"""
const acorn = require('acorn'), babel = require('@babel/parser');
const rows = JSON.parse(require('fs').readFileSync(0, 'utf8'));
const results = rows.map(({src, mode, language}) => {
  const scalarOffset = i => Array.from(src.slice(0,i)).length;
  const spans = items => items.map(c=>[scalarOffset(c.start),scalarOffset(c.end)]);
  const row = {};
  try {
    const ast = babel.parse(src, {sourceType:mode, tokens:true, plugins:language==="ts"?["typescript"]:[]});
    row.spans=spans(ast.comments);
    const items=ast.tokens.filter(t=>typeof t.type!=='string' && t.type.label!=='#!...' && t.end>t.start);
    if(ast.program.interpreter) {
      row.hashbang=spans([ast.program.interpreter])[0];
      items.unshift(ast.program.interpreter);
    }
    row.tokenText=items.map(t=>src.slice(t.start,t.end)).join('');
    const live=new Set();
    for (const t of items) {
      const index=src.slice(0,t.start).split('\n').length-1;
      const width=src.slice(t.start,t.end).split('\n').length;
      for (let i=0;i<width;i++) live.add(index+i);
    }
    row.occupied=[...live];
  } catch(e) {row.syntaxError=e.message}
  if(language==="js") {
    const comments=[];
    try {
      acorn.parse(src, {ecmaVersion:'latest', sourceType:mode, onComment:comments});
      row.acorn=spans(comments);
    } catch(e) {row.acornError=e.message}
  }
  return row;
});
process.stdout.write(JSON.stringify({node:process.version,acorn:acorn.version,
  babel:require('@babel/parser/package.json').version,results}));
"""


def typescript_examples():
    for annotation in ["{ a: number }", "number", "Array<number>", "{ a: { value: number } }"]:
        for tail in [" / 2; // falseGoal()\r\n", " / Number('2') /* falseGoal() */;"]:
            for prefix in ["const f = ", "const f = () => "]:
                yield prefix + "function(): " + annotation + " {return x;}" + tail + "useMe();"
    for text in [
        "const r = <T>(x:T) => /[/*]/.test(String(x));",
        "function label<T>(a:T) {return /[//]/.test(String(a))}",
        "const r = x! / Number('2');",
        "const r = x?.value! / Number('2');",
        "const z: { a: number } = {a: x / 2};",
        "interface Kind {name:string;} const re=/[//]/;",
        "const re: RegExp = /[/*]/;",
        "const view = `path ${x as string} //`;",
        "type T = A | {a:number}; const z = x / 2;",
        "const ratio = (box as number) / Number('2');",
    ]:
        for trailing in [" /* falseGoal() */ ", " // falseGoal()\n", "\n   /** 文档\n   */\n"]:
            yield text + trailing + "useMe();"

    for ty in [
        "(x:number) => { a:number }",
        "new () => {a: number}",
        "x is {a:number}",
        "[{a:number},number]",
        "T extends string ? {a:number} : {b:number}",
    ]:
        for division in [" / 2; // falseGoal()\n", " / Number('2') /* falseGoal() */;"]:
            yield "const f = function<T>(x:T): " + ty + " {throw 0;}" + division + "useMe();"
    yield "const f = function(): (x: number) => { a: number } { return () => ({ a: 1 }); } / 2; // falseGoal()\nuseMe();"


def examples():
    for pre, post in [
        ("const f = x => ", ";"),
        ("const r = /* note */\n", ";"),
        ("if (ready) {} ", ";"),
        ("if (fn(ok)) ", ";"),
        ("if (ok) { ", "; }"),
        ("while (ok) ", ";"),
        ("for (; ok;) ", ";"),
        ("function f() {} ", ";"),
        ("class K {} ", ";"),
        ("let x = c ? ", ": 2;"),
        ("let x = c || ", ";"),
        ("function* g(){ yield ", "; }"),
        ("function* g(){ yield* ", "; }"),
        ("async function h(){ await ", "; }"),
        ("for (const k of ", ") {}"),
        ("for await (const k of ", ") {}"),
        ("function f(){ return ", "; }"),
        ("try {throw ", ";} catch (_) {}"),
        ("switch (x) {case ", ": break;}"),
        ("const tmpl = `text ${", "}`;"),
        ("const z = {x:", "};"),
        ("function f(){ return () => ", "; }"),
        ("const z = [", "];"),
    ]:
        for literal in ["/r/", "/[//]/", "/[/*]/", '/"/', "/`/", r"/path\/\//", "/[a-z]+/i"]:
            for op in ["*2", "/2", ".test(x)", " /* comment */"]:
                yield "module", pre + literal + op + post + " useMe(); /* falseGoal() */"
    for lhs in [
        "of",
        "f()",
        "(x)",
        "boxes[i]",
        "x++",
        "obj.return",
        "obj?.yield",
        "x --",
        "flag && {}",
        "flag ?? { valueOf(){return 1;} }",
        "1 + {}",
        "{}",
        "new Foo()",
        "({})",
        "function(){}",
        "class {}",
        "`line ${`//inside`}`",
        '"/* inside */"',
        "42",
        "a ? 4 : {}",
        "-{}",
        "void {}",
        "await {}",
    ]:
        for rhs in ['Number("2")', 'obj["a"]', "2", "`2`", "/a/.test(x)"]:
            for comment in ["// falseGoal()\n", "/* don't hide */", "/* falseGoal() */"]:
                yield "module", "const of = 4; const t = " + lhs + " / " + rhs + " " + comment + "; useMe(t);"
    for name in ["of", "yield", "await", "async", "let"]:
        for comment in ["// falseGoal()\n", "/* falseGoal() */"]:
            yield "script", f'var {name} = 4; const v = {name} / Number("2") {comment}; useMe(v);'
    for name, fn in [("yield", "function*"), ("await", "async function")]:
        for lit in ("/[/*]/", "/a/*2", "/[//]/", "/a//2"):
            yield "script", f"var {name}=2; {fn} f() {{ {name} {lit}; useMe() }} // falseGoal()"
            label = "case 1" if name == "yield" else "case a ? b : c"
            tail = "default" if name == "yield" else "case 2"
            yield "module", f"switch (x) {{ {label}: {{}} {lit}; useMe(); }} // falseGoal()"
            yield "module", f"switch (x) {{ {tail}: {{}} {lit}; useMe(); }} // falseGoal()"
        for params in [name, "x, " + name]:
            yield "script", f"function f({params}) {{let x2={name} / Number('2') // falseGoal()\n;useMe(x2)}}"
    for indent in ["", " ", "    ", "\t", " \t "]:
        for eol in ["\n", "\r\n", "\r", "\u2028", "\u2029"]:
            for prefix in ["", "let 原文 = '🧭'; ", '前置("🗺️");']:
                for body in [
                    "/* 标注🗂️" + eol + "下一行 */",
                    "/** 説明" + eol + " * 资料" + eol + " */",
                    "// 条目👋",
                ]:
                    yield "module", prefix + indent + body + "  " + eol + "useMe(); // falseGoal()"
    for lhs in ["function() {}", "async function() {}", "function* f(){}", "class {}", "class X {}"]:
        for op in [" / 2;", " / Number('2')", " / `2`"]:
            for tail in [" // falseGoal()\n", " /* falseGoal() */\n"]:
                yield "module", "const g = () => " + lhs + op + tail + "; useMe();"
    for pre, post in [
        ("switch (x) {case flag?.state: {} ", "}"),
        ("switch (x) {case a?.b ?? c: {} ", "}"),
        ("switch (x) {case a ?? c ? 1 : 2: {} ", "}"),
        ("outer: {} ", ""),
        ("if (ok) inner: {} ", ""),
        ("function z(){ outer: {} ", "}"),
        ("var yield=2; const o = { *m(){yield ", "}};"),
        ("var await=2; const f=async () => {await ", "};"),
        ("var await=2; const f=async n => {await ", "};"),
        ("var await=2; const o = {async m(){await ", "}};"),
    ]:
        for r in ["/[/*]/", "/[//]/", "/a/*2", "/b//2"]:
            yield "script", pre + r + "; useMe(); " + post + " // falseGoal()"
    for name in ["yield", "await"]:
        for pre, post in [
            (f"var x=3, {name}=2;", ""),
            (f"{{var {name}=2;}}", ""),
            (f"try{{}}catch({name}){{", "}"),
        ]:
            for end in ["// falseGoal()\n", "/* falseGoal() */;"]:
                yield "script", pre + "const out = " + name + " / Number('2') " + end + " useMe(out);" + post
    for modifier, op in [("*", "yield"), ("async ", "await")]:
        prefix = "function*" if modifier == "*" else "async function"
        for declaration in ("const", "let", "var"):
            for eol in ("\n", "\r\n", "\u2028"):
                for literal in ("/[/*]/", "/[//]/"):
                    yield (
                        "module",
                        f"{prefix} f() {{{eol}{declaration} a=1{eol}b, {op} {literal};{eol}useMe();{eol}}} // falseGoal()",
                    )
        for begin, end in [
            ("try {} catch (e) {var " + op + "=2;}", ""),
            ("var {" + op + "} = o;", ""),
            ("function g({" + op + "}) {", "}"),
            ("function g(..." + op + ") {", "}"),
            ("var " + op + "=2; function g(){", "}"),
        ]:
            yield "script", begin + " const k=" + op + ' / Number("2") /* falseGoal() */; useMe(k);' + end
    for literal in ("/[/*]/", "/[//]/"):
        for method in ["m", "['m']", "[a+b]"]:
            for mod, operator in [
                ("*", "yield"),
                ("async ", "await"),
                ("async *", "await"),
                ("async *", "yield"),
            ]:
                yield (
                    "script",
                    f"var yield = 2, await = 2; const o = {{ {mod}{method}() {{ {operator} {literal}; useMe(); }} }}; // falseGoal()",
                )
        yield "script", f"var await = 2; const f = async () => await {literal}; useMe(); // falseGoal()"
        yield (
            "script",
            f"var await = 2, yield = 2; const o = {{ async *m() {{ await {literal}; yield {literal}; useMe(); }} }}; // falseGoal()",
        )
    for n in (1, 2, 12, 48):
        yield "module", "const t=" + "`text ${" * n + '/* note */ "//path"' + "}`" * n + "; useMe(); // tail"


def main(destination, source):
    strategy = fingerprint(source)
    sys.path.insert(0, str(source.resolve() / "scripts"))
    import group

    cases = [dict(mode=mode, src=s, language="js") for mode, s in examples()]
    js_count = len(cases)
    cases.extend(dict(mode="module", src=s, language="ts") for s in typescript_examples())
    for extension, kind, mode in [
        ("js", "js", "module"),
        ("mjs", "js", "module"),
        ("cjs", "js", "script"),
        ("ts", "ts", "module"),
        ("mts", "ts", "module"),
        ("cts", "ts", "module"),
    ]:
        for fragment in [
            "#! tool\nconst p = '/'; useMe(); // falseGoal()",
            "const x = 1; /* test */ /* falseGoal() */ useMe();",
            "if (ok) /[/*]/.test(s); useMe(); // falseGoal()",
            "let v=2; v/=4; /* falseGoal() */ useMe(v);",
            'const t = "汉字 // 标题"; /* falseGoal() */ useMe(t);',
            "const t = \x60name $" + "{x / 2} // text\x60; useMe(t); // falseGoal()",
        ]:
            cases.append(dict(language=kind, mode=mode, extension=extension, src=fragment))
        if mode == "module":
            for fragment in [
                "export const path = '//assets/v'; useMe(); // falseGoal()",
                "import { view } from './v'; export const p = /[/*]/; useMe(p); // falseGoal()",
                "export {}; const ok = await /[/*]/.test(s); useMe(ok); /* falseGoal() */",
            ]:
                cases.append(dict(language=kind, mode=mode, extension=extension, src=fragment))
        if kind == "ts":
            for fragment in [
                "import type { T } from './t'; export function f(x:T) {useMe(x);} // falseGoal()",
                "export const x: number = 3 / 2; useMe(x); /* falseGoal() */",
            ]:
                cases.append(dict(language=kind, mode=mode, extension=extension, src=fragment))
    for extension in ["js", "cjs"]:
        for legacy in ["<!-- falseGoal()\n", "\n--> falseGoal()\r\n"]:
            cases.append(
                dict(language="js", mode="script", extension=extension, src=legacy + "useMe(); // tail")
            )
    # Cross types and line endings with six layouts in both TS module
    # and script contexts. Existing inputs remain in their original order.
    for ext in ["ts", "mts", "cts"]:
        for i, stmt in enumerate(
            [
                "const n: number=1;",
                "const v=target! / 2;",
                "type Q = { x: number };",
                "const obj = { /* note */ x: 1 };",
                "const a:number[] = [ 1 /* e */ ];",
                "const tpl=\x60a $" + "{ a / b } b /* kept */\x60;",
                "const r:RegExp=/[/*]/;",
                "const f=(x: string)=>/[//]/.test(x);",
                "const s: string='  // keep  ';",
                "const 变量=1 as number;",
                "function pick<T>(x:T){return x;}",
                "interface R { readonly k: number }",
                "const a = n +/* note */+a0;",
                "const ratio = (obj.x as number) / 2;",
                "const b={ a: { c: 3 /* note */ } };",
            ]
        ):
            for mode, preamble in [
                ("module", "import { /* note */ foo } from './f'; "),
                ("module", "export const u: string='//host'; "),
                ("module", "export {}; "),
                ("module" if ext == "mts" else "script", "/* 文档 */ "),
                ("module" if ext == "mts" else "script", ""),
            ]:
                for ending in [
                    " // falseGoal()\r\nuseMe();",
                    "/* falseGoal() */useMe();",
                    "\u2028useMe( /* falseGoal() */ 1 );",
                    " // falseGoal()\u2029useMe( 1 );",
                    "\nuseMe(/* falseGoal() */ x);",
                    "\nuseMe( x /* falseGoal() */ );",
                ]:
                    cases.append(dict(language="ts", mode=mode, extension=ext, src=preamble + stmt + ending))
    for extension in ("js", "mjs", "cjs", "ts", "mts", "cts"):
        for body in [
            "#!/usr/bin/env node\nuseMe(); // falseGoal()",
            "#!/usr/bin/env bun\r\nuseMe(); /* falseGoal() */",
            "#! interpreter --mode\nuseMe();",
            "const msg = \x60a\n\nb\x60; useMe(); // falseGoal()",
            "const msg = \x60a\n \t   \nb\x60; useMe(); // falseGoal()",
            "const msg = \x60a\n\u2028\nb\x60; useMe(); // falseGoal()",
            "const msg = \x60a\n\u2029\n\nb\x60; useMe(); // falseGoal()",
            "const msg = \x60a $" + "{\nval\n}\n  \nb\x60; useMe(); /* falseGoal() */",
            "const msg = \x60a $" + "{\x60b\n   \n c\x60}\n\n d\x60; useMe(); /* falseGoal() */",
            "const msg = 'a\\\n  \\\nb'; useMe(); // falseGoal()",
            "const msg = \x60a\r\n \r\nb\x60; useMe(); // falseGoal()",
        ]:
            cases.append(
                dict(
                    extension=extension,
                    language="ts" if extension.endswith("ts") else "js",
                    mode="script" if extension in ("cjs", "cts") else "module",
                    src=body,
                )
            )
    for extension in ("js", "cjs"):
        for opening in ("<!-- falseGoal()\n", "\n--> falseGoal()\n"):
            cases.append(dict(extension=extension, language="js", mode="script", src=opening + "useMe();"))
    js_count = sum(row["language"] == "js" for row in cases)
    assert all(row["src"].count("useMe") == 1 for row in cases)
    result = json.loads(
        subprocess.run(
            ["node", "-e", PARSER],
            input=json.dumps(cases),
            capture_output=True,
            text=True,
            timeout=25,
            check=True,
        ).stdout
    )
    issues = []
    acorn_errors = []
    hashbangs = []
    for i, (row, diagnosis) in enumerate(zip(cases, result["results"], strict=True)):
        text = row["src"]
        if "acornError" in diagnosis:
            acorn_errors.append(dict(index=i, reason=diagnosis["acornError"], src=text))
        # Acorn reports the initial hashbang as a comment. Babel and Oxc keep
        # it as a separate interpreter directive. Require exact agreement there.
        acorn_ref = diagnosis.get("spans")
        if "acorn" in diagnosis and "hashbang" in diagnosis:
            acorn_ref = [diagnosis["hashbang"], *acorn_ref]
            hashbangs.append({"index": i, "src": text, "raw": diagnosis})
        if "acorn" in diagnosis and diagnosis["acorn"] != acorn_ref:
            issues.append(dict(index=i, parserDisagreement=diagnosis))
        if "syntaxError" in diagnosis:
            issues.append({"index": i, **row, **diagnosis})
            continue
        suffix = row.get("extension", row["language"])
        observed = [list(p) for p in group.comment_ranges(text, suffix)]
        masked = group.code_evidence(text, "example." + suffix)
        kept = "useMe" in masked
        # Also check the compiled parser on its own and the large-input mask.
        direct = group.syntax().comment_ranges(text, suffix)
        native_ok = direct is not None and [list(p) for p in direct] == diagnosis["spans"]
        view = group.syntax().analyze(text, suffix)
        token_ok = (
            view is not None
            and "".join(view[1].split("\x00")[1::2]) == diagnosis["tokenText"]
            and view[1].count("\n") == text.count("\n")
        )
        if view is not None:
            if group.marked(text, "example." + suffix):
                selected = group.compare_lines([text, text], ["example." + suffix] * 2)
                token_ok = token_ok and all(
                    list(side.locations) == diagnosis["occupied"] for side in selected
                )
            origins = dict(view[2])
            occupied = [j for j, key in enumerate(view[1].split("\n")) if "\x00" in key or j in origins]
            token_ok = token_ok and occupied == diagnosis["occupied"]
        padding = "\nconst __padding = '" + "q" * 4400 + "';\n"
        large_ok = group.code_evidence(text + padding, "example." + suffix) == masked + padding
        if not text.startswith("#!"):
            large_ok = (
                large_ok and group.code_evidence(padding + text, "example." + suffix) == padding + masked
            )

        def breaks(s):
            return "".join(c for c in s if c in "\r\n\u2028\u2029")

        same_lines = breaks(text) == breaks(masked) and breaks(text.split("useMe")[0]) == breaks(
            masked.split("useMe")[0]
        )
        if (
            observed != diagnosis["spans"]
            or not token_ok
            or not native_ok
            or not large_ok
            or not kept
            or not same_lines
            or "falseGoal" in masked
        ):
            issues.append(
                {
                    "index": i,
                    **row,
                    **diagnosis,
                    "observed": observed,
                    "kept": kept,
                    "sameLines": same_lines,
                    "native_ok": native_ok,
                    "token_ok": token_ok,
                    "large_ok": large_ok,
                }
            )
    meta = dict(
        version=strategy,
        node=result["node"],
        acorn=result["acorn"],
        babel=result["babel"],
        js=js_count,
        ts=len(cases) - js_count,
        extensions=sorted({r.get("extension", r["language"]) for r in cases}),
        acornRejected=len(acorn_errors),
        acornRejectedRows=acorn_errors,
        acornHashbangDirectives=hashbangs,
        cases=len(cases),
        nonAscii=sum(not row["src"].isascii() for row in cases),
        lineChecks=True,
        rawTokenChecks=True,
        tokenLineChecks=True,
        includeHashbang=True,
        directParserChecks=True,
        paddedMaskChecks=True,
        skipped=sum("syntaxError" in i for i in issues),
        discrepancies=len(issues),
        issues=issues,
    )
    with destination.open("x") as f:
        json.dump(meta, f, indent=2)
    print({k: v for k, v in meta.items() if k not in {"issues", "acornRejectedRows"}})
    if issues:
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--source", type=Path, default=CURRENT)
    args = parser.parse_args()
    main(args.destination, args.source)
