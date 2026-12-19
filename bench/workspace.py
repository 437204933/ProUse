"""Additional local scenarios. No changes to the frozen F1 corpus or its scorer."""
import copy
import gzip
import importlib.util
import json
import sys
import tempfile
from pathlib import Path
from time import perf_counter

from run import canonical, cohort, fingerprint, frozen_skill, stage, stats


def pack_at(name, path):
    spec = importlib.util.spec_from_file_location(name, path / "scripts" / "pack.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def exercise(trial, baseline):
    versions = {"A": frozen_skill(baseline), "B": frozen_skill(trial)}
    assert json.loads((trial / "conditions.json").read_bytes())["hashes"] == {
        k: fingerprint(p) for k, p in versions.items()
    }
    old, new = (pack_at(k, p) for k, p in versions.items())
    sys.path.insert(0, str(versions["B"] / "scripts"))
    import group

    truth = json.loads(gzip.decompress((trial / "outputs-B.json.gz").read_bytes()))
    cases = cohort("dev", "inputs")
    study = {}
    with tempfile.TemporaryDirectory(prefix="prouse-outcomes-") as temp:
        base = Path(temp)
        for name in ["D03", "D09"]:
            root = base / name
            root.mkdir()
            stage({name: cases[name]}, root / "input")
            source = root / "input" / name / "stage.json"
            spec = json.loads(source.read_bytes())
            direct = {"title": "输入和重试", "summary": "输入校验和重试会取消旧任务。"}
            for g in spec["context"]["goals"]:
                g["feature"] = direct if name == "D03" else dict(title=g["title"], summary=g["result"])
            source.write_bytes(canonical(spec))
            dest = root / ".prouse"
            annotated = group.run(source, dest / "annotations")["manifest"]
            reference = truth[name]["manifest"]
            assert annotated["files"] == reference["files"]
            modules = annotated["plan"]["modules"]
            assert [m["fileIds"] for m in modules] == [m["fileIds"] for m in reference["plan"]["modules"]]
            assert len({m["feature"]["title"] for m in modules}) == (1 if name == "D03" else 3)
            for m in modules:
                q = m["focus"][0]
                q["relatedFileIds"] = [x for x in m["fileIds"] if x != q["fileId"]][:2]
                assert q["relatedFileIds"] and q.get("line")
                if name == "D09":
                    assert len(m["focus"]) >= 6
            files = reference["files"]
            content = (new.unpack(dest / "annotations")[1] if hasattr(new, "unpack") else
                       {p.name: p.read_bytes() for p in (dest / "annotations" / "blobs").iterdir()})
            arms = dict(A=(old, reference, root), B=(new, reference, root),
                        workspace=(new, reference, dest), rich=(new, annotated, dest),
                        initial=(new, annotated, None))
            times = {k: [] for k in arms}
            # Each path is new. Timed only from prepared bytes through atomic
            # directory publication. Reopen all packages after timing.
            outputs = []
            for rep in range(-1, 20):
                order = list(arms)
                order = order[rep % len(arms):] + order[:rep % len(arms)]
                if (rep // len(arms)) % 2:
                    order.reverse()
                for arm in order:
                    pack, manifest, parent = arms[arm]
                    if parent is None:
                        project = root / f"project-{rep}"
                        project.mkdir()
                        parent = project / ".prouse"
                    out = parent / f"{arm}-{rep}"
                    data = copy.deepcopy(manifest)
                    start = perf_counter()
                    package = pack.publish(data, files, data["plan"], content, out)
                    elapsed = (perf_counter() - start) * 1000
                    if rep >= 0:
                        times[arm].append(round(elapsed, 5))
                    if arm == "initial":
                        assert (parent / ".gitignore").read_text().strip() == "*"
                        assert parent.stat().st_mode & 0o777 == 0o700
                    assert package == manifest
                    outputs.append((pack, manifest, out))
            for pack, manifest, out in outputs:
                assert pack.check(out) == manifest
                assert (pack.unpack(out)[1] if hasattr(pack, "unpack") else
                        {b.name: b.read_bytes() for b in (out / "blobs").iterdir()}) == content
            study[name] = dict(files=len(files), modules=len(modules),
                               outcomes=len({m["feature"]["title"] for m in modules}),
                               linked=sum(len(m["focus"][0]["relatedFileIds"]) for m in modules),
                               anchors=sum(len(m["focus"]) for m in modules),
                               ms={k: stats(t) for k, t in times.items()},
                               paired={k: stats([x / y for x,y in zip(t,times["A"])]) for k,t in times.items()},
                               raw=times, validated=len(outputs))
            print(name, {k: round(stats(t)["median"], 3) for k,t in times.items()})
    with (trial / "workspace.json").open("x") as f:
        json.dump(study, f, indent=2)


if __name__ == "__main__":
    exercise(*map(Path, sys.argv[1:]))
