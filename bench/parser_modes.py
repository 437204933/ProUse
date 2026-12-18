"""Test-only copy of the archived parser, counting entries to its parse function."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from run import fingerprint

COUNTER = "std::thread_local!{static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; static RECHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };}"
RUST = r"""
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measure() {
        for language in ["js","mjs","cjs","ts","cts","mts"] {
            let common=language=="cjs";
            let header=if common { "module.exports.value = 1;" } else { "export const value=1;" };
            let import=if common { "const f = require('./f');" } else { "import { f } from './f';" };
            for (label,source) in [
                ("export",format!("{header} // note")),
                ("import",format!("{import} f(); // note")),
                ("both",format!("{import} {header} /* note */ f();")),
                ("large", (0..4000).map(|i|format!("{}const u{i} = \"//assets/v\"; // note\n",if common {""} else {"export "})).collect()),
                ("await",format!("{header} async function run(){{ const ok=await /[/*]/.test(s); }} // note")),
                ("plain","const ok=true; useMe(); // note".to_owned()),
                ("literal","const x = '//assets'; const r=/[/*]/; useMe();".to_owned()),
            ] {
                PARSES.set(0);
                let result=analyze(&source,language).expect("must parse");
                let masked=render(&source,&result.comments);
                assert!(!masked.contains("note") && !result.lines.contains("note"));
                assert_eq!(result.comments.len(),if label=="large"{4000}else if label=="literal"{0}else{1});
                println!("MODE {language} {label} {} {}",PARSES.get(),result.comments.len());
            }
            for (label,source,expected) in [
                ("tail","useMe(); /* x\u{2028} note */\n".to_owned(),0),
                ("return","function test(){return /* x\u{2028} note */ input;}".to_owned(),1),
                ("member","obj.return /* x\u{2028} note */(arg);".to_owned(),1),
                ("eight","obj.send /* x\u{2028} note */(v);\n".repeat(8),8),
                ("nine","obj.send /* x\u{2028} note */(v);\n".repeat(9),1),
                ("template","const x = \x60a\n  \nb\x60;".to_owned(),0)
            ] {
                PARSES.set(0);
                RECHECKS.set(0);
                let _ = analyze(&source,language).expect("must parse");
                assert_eq!(PARSES.get(),1);
                assert_eq!(RECHECKS.get(),expected);
                println!("GAP {language} {label} {} {}",PARSES.get(),RECHECKS.get());
            }
            for (label,source) in [
                ("invalid","const = ; // note"),
                ("truncated","/* incomplete\nuseMe();"),
                ("unclosed","const t = `unclosed\nuseMe(); // note"),
            ] {
                PARSES.set(0);
                assert!(analyze(source,language).is_none());
                println!("MODE {language} {label} {} rejected",PARSES.get());
            }
        }
    }
}"""


def measure(source, output):
    folder = source / "scripts/syntax"
    before = fingerprint(source)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "probe"
        shutil.copytree(folder, root)
        p = root / "src/lib.rs"
        code = p.read_text()
        point = "    let alloc = Allocator::default();"
        nested = "let scratch = Allocator::default();"
        assert code.count(point) == code.count(nested) == 1
        code = code.replace(nested, "RECHECKS.set(RECHECKS.get()+1); " + nested)
        p.write_text(
            code.replace("fn parse(", COUNTER + "\nfn parse(", 1).replace(
                point, "    PARSES.set(PARSES.get()+1);\n" + point, 1
            )
            + RUST
        )
        cmd = [
            "cargo",
            "test",
            "--quiet",
            "--locked",
            "--offline",
            "--release",
            "--manifest-path",
            str(root / "Cargo.toml"),
            "--",
            "--nocapture",
        ]
        result = subprocess.run(cmd, capture_output=True, text=True, timeout=180)
        if result.returncode:
            print(result.stdout[-350:], result.stderr[-450:])
            raise SystemExit(result.returncode)
        counts = {}
        gaps = {}
        for line in result.stdout.splitlines():
            if line.startswith("GAP "):
                _, lang, label, main, extra = line.split()
                assert int(main) == 1
                gaps.setdefault(lang, {})[label] = int(extra)
            if line.startswith("MODE "):
                _, lang, label, calls, items = line.split()
                counts.setdefault(lang, {})[label] = dict(
                    parses=int(calls), comments=int(items) if items != "rejected" else None
                )
    assert fingerprint(source) == before and sum(len(x) for x in counts.values()) == 60
    assert len(gaps) == 6 and sum(map(len, gaps.values())) == 36
    with output.open("x") as f:
        json.dump(dict(version=before, results=counts, gapRechecks=gaps), f, indent=2)
    print({lang: {k: x["parses"] for k, x in counts[lang].items()} for lang in counts})


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("source", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    measure(args.source, args.output)
