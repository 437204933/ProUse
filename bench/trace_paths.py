"""Profile the fixed development cases. This extra pass never contributes timing observations."""

import argparse
import cProfile
from pathlib import Path
from pstats import Stats
import sys
from tempfile import TemporaryDirectory

from run import cohort, stage, fingerprint


def trace(strategy):
    before = fingerprint(strategy)
    sys.path.insert(0, str(strategy.resolve() / "scripts"))
    import group

    inputs = cohort("dev", "inputs")
    replies = cohort("dev", "responses")
    print("strategy", before, "dev cases", len(inputs))
    print("Diagnostic cProfile run with supplied replies. Excludes preparation. Cumulative times overlap.")
    with TemporaryDirectory(prefix="reader-profile-") as work:
        root = Path(work)
        stage(inputs, root / "input")
        profiler = cProfile.Profile()
        profiler.enable()
        for name in sorted(inputs):
            result = group.run(
                root / "input" / name / "stage.json",
                root / "preview" / name,
                lambda _: replies[name],
            )
            assert result["published"]
        profiler.disable()
    table = Stats(profiler).strip_dirs()
    print("seconds", round(table.total_tt, 6))
    print("calls  self-ms  cum-ms  function")
    for (file, line, func), (_, calls, own, inclusive, _) in sorted(
        table.stats.items(), key=lambda pair: -pair[1][3]
    ):
        if file in {"group.py", "pack.py", "pathlib.py", "posixpath.py"} and func in {
            "run",
            "read_stage",
            "local",
            "resolve",
            "realpath",
            "prepare",
            "inspect",
            "assign",
            "guide",
            "publish",
            "read",
            "read_bytes",
            "check",
            "validate",
            "boundary",
            "sha",
            "line_count",
            "read_local",
            "open_relative",
            "version",
        }:
            print(calls, round(own * 1000, 3), round(inclusive * 1000, 3), f"{file}:{line}:{func}")
    assert before == fingerprint(strategy)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("strategy", type=Path)
    trace(cli.parse_args().strategy)
