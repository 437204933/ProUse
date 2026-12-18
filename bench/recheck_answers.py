"""Supplementary launches for every dev sample requiring an answer. No effect on scores."""

import gzip
import json
from pathlib import Path
import shutil
import sys
import tempfile
from cold import sample
from run import frozen_skill, cohort, fingerprint, paired, stage, stats


def recheck(trial, baseline):
    sources = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    meta = json.loads((trial / "conditions.json").read_bytes())
    assert meta["split"] == "dev" and meta["hashes"] == {k: fingerprint(p) for k, p in sources.items()}
    responses = cohort("dev", "responses")
    cases = {k: v for k, v in cohort("dev", "inputs").items() if k in responses and responses[k]}
    assert len(cases) == 5
    expected = {
        k: json.loads(gzip.decompress((trial / f"outputs-{k}.json.gz").read_bytes())) for k in sources
    }
    records = {k: [] for k in sources}
    with tempfile.TemporaryDirectory(prefix="cli-feedback-") as tmp:
        for k, source in sources.items():
            folder = Path(tmp) / k
            shutil.copytree(source, folder / "skill")
            stage(cases, folder / "input")
        for rep in range(12):
            for i, name in enumerate(sorted(cases)):
                for position, k in enumerate(("AB", "BA")[(i + rep) % 2]):
                    folder = Path(tmp) / k
                    result = sample(folder, name, rep, responses[name], expected[k][name])
                    assert result["type"] == "published" and result["processCodes"] == [2, 0]
                    records[k].append(dict(case=name, batch=0, rep=rep, position=position, arm=k, **result))
                    (folder / "input" / name / "answer.json").unlink()
    report = dict(versions=meta["hashes"], observations=records, paired=paired(records, cases))
    for k, j in ("AB", "BA"):
        report[k] = dict(
            ms=stats([r["elapsedMs"] for r in records[k]]),
            first=stats([r["processMs"][0] for r in records[k]]),
            second=stats([r["processMs"][1] for r in records[k]]),
            pairedRatios=stats(
                [r["elapsedMs"] / s["elapsedMs"] for r, s in zip(records[k], records[j], strict=True)]
            ),
        )
        print(k, report[k]["ms"], report[k]["pairedRatios"])
    with (trial / "cli/feedback-extra.json").open("x") as f:
        json.dump(report, f, indent=2)


if __name__ == "__main__":
    recheck(*map(Path, sys.argv[1:]))
