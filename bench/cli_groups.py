"""Stratify the saved, paired CLI observations by number of process invocations."""

import json
from run import stats


def process_groups(folder):
    groups = {}
    for row in map(json.loads, (folder / "runs.jsonl").read_text().splitlines()):
        assert row["type"] == "published" and row["processCodes"] in ([0], [2, 0])
        key = (row["case"], row["batch"], row["rep"])
        found = groups.setdefault(len(row["processCodes"]), {}).setdefault(key, {})
        assert row["arm"] not in found
        found[row["arm"]] = row["elapsedMs"]
    return {
        arm: {
            str(count): {
                "elapsedMs": stats([pair[arm] for pair in pairs.values()]),
                "pairedRatioToOther": stats([pair[arm] / pair[other] for pair in pairs.values()]),
            }
            for count, pairs in sorted(groups.items())
        }
        for arm, other in ("AB", "BA")
    }


def tails(root):
    """List individual CLI pairs outside 10% in either direction. Ratios always use B/A."""
    out = {}
    for tag in ("cli", "cli-repeat/cli", "cli-third/cli"):
        folder = root / tag
        if not (folder / "summary.json").is_file():
            continue
        pairs = {}
        for rec in map(json.loads, (folder / "runs.jsonl").read_text().splitlines()):
            key = rec["case"], rec["rep"], len(rec["processCodes"])
            pair = pairs.setdefault(key, {})
            assert rec["batch"] == 0 and rec["arm"] not in pair
            pair[rec["arm"]] = rec
        for count in (1, 2):
            rows = [
                dict(
                    case=key[0],
                    rep=key[1],
                    pos=r["B"]["position"],
                    A=r["A"]["elapsedMs"],
                    B=r["B"]["elapsedMs"],
                    ratio=r["B"]["elapsedMs"] / r["A"]["elapsedMs"],
                )
                for key, r in pairs.items()
                if key[-1] == count
            ]
            if rows:
                out.setdefault(tag, {})[str(count)] = dict(
                    pairs=len(rows),
                    ratio=stats([v["ratio"] for v in rows]),
                    over10=[v for v in rows if v["ratio"] > 1.1],
                    under10=[v for v in rows if 1 / v["ratio"] > 1.1],
                )
    return out


if __name__ == "__main__":
    import argparse
    from pathlib import Path

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trial", type=Path)
    folder = parser.parse_args().trial
    report = tails(folder)
    with (folder / "cli-tail.json").open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    for tag, groups in report.items():
        for key, v in groups.items():
            print(
                tag,
                key,
                v["pairs"],
                round(v["ratio"]["median"], 4),
                round(v["ratio"]["p95"], 4),
                "over 10%",
                len(v["over10"]),
                "under 1/1.10",
                len(v["under10"]),
            )
