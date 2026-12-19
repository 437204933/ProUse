"""Compare transport costs alone. All commits and artifacts live inside a disposable synthetic repository."""

import argparse
import importlib.util
import json
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "tools"))
import samples
import pack

# bench/workspace.py is a separate, historical baseline probe.
def module(name, file):
    spec = importlib.util.spec_from_file_location(name, file)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    return result


local = module("path_draft", ROOT / "skills/prouse/scripts/workspace.py")


def git(repo, *args):
    env = {"PATH": "/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
           "GIT_AUTHOR_NAME": "ProUse", "GIT_COMMITTER_NAME": "ProUse",
           "GIT_AUTHOR_EMAIL": "fixture@invalid.invalid", "GIT_COMMITTER_EMAIL": "fixture@invalid.invalid"}
    return subprocess.check_output(
        ["/usr/bin/git", "-C", str(repo), "-c", "core.hooksPath=/dev/null", *args], env=env,
        stderr=subprocess.DEVNULL).decode().strip()


def setup(base):
    spec, data = samples.sample("large")
    project, previous = base / "project", base / "previous"
    project.mkdir()
    previous.mkdir()
    git(project, "init", "-q")
    hashes = []
    for side in ("before", "after"):
        for item in spec["files"]:
            k = item["key"]
            data[k, side] += f"// {k}\n".encode()  # 600 distinct blobs, both transports
            for tree in ([previous, project] if side == "before" else [project]):
                path = tree / item["newPath"]
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data[k, side])
            item[side] = k + "_" + side
        git(project, "add", "--", "area-*")
        git(project, "commit", "-qm", side)
        hashes.append(git(project, "rev-parse", "HEAD"))
    keys = {f["key"]: f["newPath"] for f in spec["files"]}
    minimal = dict(spec, plan=pack.remap(spec["plan"], keys))
    del minimal["files"]
    (base / "commits.json").write_bytes(pack.encode(minimal))
    (base / "paths.json").write_bytes(pack.encode(dict(minimal, files=list(keys.values()))))
    return project, previous, hashes, spec, data


def stage(base, name, old, spec, payload):
    """Use the 0.4 documented stage regardless of how the host acquired the bytes."""
    folder = base / name
    folder.mkdir(mode=0o700)
    for item in spec["files"]:
        for side in ("before", "after"):
            (folder / item[side]).write_bytes(payload[item["key"], side])
    path = folder / "stage.json"
    path.write_bytes(old.encode(spec))
    return path


def cli(script, *args):
    raw = subprocess.run([sys.executable, "-B", "-s", str(script), *args],
                         check=True, capture_output=True, timeout=60)
    return json.loads(raw.stdout)


def percentiles(values):
    q = statistics.quantiles(values, n=100, method="inclusive")
    return dict(q1=round(q[24], 3), median=round(statistics.median(values), 3),
                q3=round(q[74], 3), p95=round(q[94], 3), maximum=round(max(values), 3))


def test_case(base, baseline, repetitions):
    project, previous, commits, spec, data = setup(base)
    payload = {pack.sha(v): v for v in data.values()}
    assert len(payload) == 600 and repetitions >= 2
    # The first pair isolates staging. gitFull and commits start with exactly the
    # same optimized bulk export. The real 0.4 host might be slower or faster.
    # cliFull uses that export in-process then launches the original 0.4 CLI.
    # cliPaths launches the new workspace CLI including export. Both launch check.
    runs = {k: [] for k in ("full", "directories", "gitFull", "commits", "cliFull", "cliPaths")}
    expected = None
    for i in range(repetitions):
        order = list(runs)
        shift = (i // 2) % len(order)
        order = order[shift:] + order[:shift]
        for name in (order if i % 2 == 0 else reversed(order)):
            output = project / ".prouse" / f"{name}-{i}"
            portable = name in ("full", "gitFull", "cliFull")
            writer = baseline if portable else pack
            cold = name.startswith("cli")
            start = perf_counter_ns()
            if portable:
                if name == "full":
                    # Optimistic for the old transport. Both versions are already in memory.
                    buf = data
                else:
                    _, exported = local.prepare(base / "commits.json", output, commits=commits)
                    buf = {(f["key"], side): exported[f["newPath"], side]
                           for f in spec["files"] for side in ("before", "after")}
                staged = stage(base, f"staged-{name}-{i}", writer, spec, buf)
                if not cold:
                    source = writer.read_stage(staged)
            elif name == "directories":
                source = local.prepare(base / "paths.json", output, before_dir=previous)
            elif not cold:
                source = local.prepare(base / "commits.json", output, commits=commits)
            ready = perf_counter_ns()
            if cold:
                if portable:
                    info = cli(writer.__file__, "build", staged, output)
                else:
                    info = cli(local.__file__, base / "commits.json", output, "--commits", *commits)
            else:
                manifest = writer.build(*source, output)
            published = perf_counter_ns()
            if cold:
                receipt = cli(writer.__file__, "check", output)
            else:
                receipt = writer.check(output)
            end = perf_counter_ns()
            recovered, byte_map = pack.unpack(output)
            if cold:
                assert info["snapshotId"] == receipt["snapshotId"] == recovered["snapshotId"]
            else:
                assert receipt == manifest == recovered
            if expected is None:
                expected = recovered
            assert recovered == expected and byte_map == payload
            files = [p for p in output.rglob("*") if p.is_file()]
            entry = dict(throughPublishMs=(published-start)/1e6, checkMs=(end-published)/1e6,
                         totalMs=(end-start)/1e6,
                         jsonBytes=(output / "manifest.json").stat().st_size,
                         files=len(files), bytes=sum(f.stat().st_size for f in files))
            if not cold:
                entry.update(prepareMs=(ready-start)/1e6, publishMs=(published-ready)/1e6)
            runs[name].append(entry)
    assert not git(project, "status", "--porcelain")
    summary = {name: {k: round(statistics.median(d[k] for d in rows), 3) for k in rows[0]}
               for name, rows in runs.items()}
    comparisons = {}
    for a, b in (("full", "directories"), ("gitFull", "commits"), ("cliFull", "cliPaths")):
        comparisons[a + "/" + b] = {
            metric: {a: percentiles([d[metric] for d in runs[a]]),
                     b: percentiles([d[metric] for d in runs[b]]),
                     "savedPercent": round(100 * (1 - summary[b][metric] / summary[a][metric]), 2)}
            for metric in ("throughPublishMs", "totalMs")}
    return dict(summary=summary, comparisons=comparisons, samples=runs, revisions=len(commits), files=300,
                distinctBlobs=len(payload), sourceBytes=sum(map(len, payload.values())),
                identicalContent=True, gitClean=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--baseline", type=Path, required=True, help="Trusted 0.4.0 skills/prouse folder")
    p.add_argument("--repetitions", default=11, type=int)
    p.add_argument("--output", type=Path)
    args = p.parse_args()
    old = module("portable", args.baseline / "scripts/pack.py")
    with tempfile.TemporaryDirectory(prefix="prouse-delivery-") as d:
        result = test_case(Path(d).resolve(), old, args.repetitions)
    if args.output:
        with args.output.open("x", encoding="utf-8") as f:
            json.dump(result, f, indent=2)
    print(json.dumps(result["summary"], indent=2))
