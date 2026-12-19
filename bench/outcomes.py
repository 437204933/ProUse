"""Fresh synthetic feature tasks. Do not use these tasks to select the frozen F1 winner."""
import copy
import hashlib
import json
import random
import secrets
import subprocess
import sys
import tempfile
from pathlib import Path
from time import perf_counter

from run import canonical, fingerprint, frozen_skill, stats


def study(trial):
    skill = frozen_skill(trial)
    assert fingerprint(skill) == json.loads((trial / "conditions.json").read_bytes())["hashes"]["B"]
    sys.path.insert(0, str(skill / "scripts"))
    import group
    import pack

    seed = secrets.randbits(63)
    rng = random.Random(seed)
    report = {"hash": fingerprint(skill), "seed": seed, "tasks": []}
    with tempfile.TemporaryDirectory(prefix="prouse-outcome-") as folder:
        root = Path(folder)
        for case in range(4):
            name = f"X{case}"
            goal_count = 2 + case
            feature_count = (goal_count + 1) // 2
            # Random paths and opaque keys are assigned after freezing the candidate.
            # The oracle knows each task's inputs and never inspects the proposed output.
            spec = dict(title="操作响应", sourceLabel="合成", beforeLabel="old", afterLabel="new",
                        files=[], context=dict(sources=[dict(id="spec",label="操作说明",locator="模拟场景",status="已核对")], goals=[]))
            folder = root / name
            folder.mkdir(mode=0o700)
            truth = {}
            for i in range(goal_count):
                action = "invoke" + format(rng.getrandbits(40), "x")
                goal = f"g{i}"
                main = f"功能 {i // 2 + 1}"
                spec["context"]["goals"].append(dict(
                    id=goal, terms=[action], title=f"触发 {i+1}", impact="behavior",
                    when=f"点击选项 {i+1}", result=f"打开面板 {i+1}", excludes="其他选项",
                    sourceIds=["spec"], risk=f"点击应打开面板 {i+1}。",
                    feature=dict(title=main, summary=f"操作后打开第 {i//2+1} 组面板。")))
                keys = []
                for j in range(8):
                    key = "f" + format(rng.getrandbits(48), "x")
                    keys.append(key)
                    path = f"src/{key}.ts"
                    (folder / key).write_text(f"// item {j}\n{action}();\n")
                    spec["files"].append(dict(key=key, newPath=path, after=key))
                truth[goal] = (main, sorted(keys))
            rng.shuffle(spec["files"])
            stage = folder / "input.json"
            stage.write_bytes(canonical(spec))
            expected = hashlib.sha256(canonical(truth)).hexdigest()
            (root / f"oracle-{name}.json").write_bytes(canonical(truth))
            guided = copy.deepcopy(spec)
            guided.pop("context")
            guided["plan"] = dict(revision=1, modules=[])
            for g in spec["context"]["goals"]:
                keys = truth[g["id"]][1]
                guided["plan"]["modules"].append(dict(
                    id=g["id"], title=g["title"], feature=g["feature"], fileIds=keys,
                    purpose=g["result"], scope=g["when"], importance="medium", reason=g["risk"],
                    focus=[dict(id="q", fileId=keys[0], relatedFileIds=keys[1:3],
                                question=g["result"]+"？", rationale=g["risk"], side="after", line=2)]))
            manual = folder / "plan.json"
            manual.write_bytes(canonical(guided))
            record = dict(case=name, oracle=expected, files=len(spec["files"]),
                          groups=goal_count, outcomes=feature_count)
            for kind in ["group", "pack"]:
                source = stage if kind == "group" else manual
                cmd = [sys.executable, "-B", "-s", str(skill / "scripts" / f"{kind}.py")]
                if kind == "pack":
                    cmd.append("build")
                output = []
                times = dict(hot=[], cold=[])
                for rep in range(8):
                    for mode in (("hot","cold"), ("cold","hot"))[rep % 2]:
                        out = root / ".prouse" / f"{name}-{kind}-{rep}-{mode}"
                        start = perf_counter()
                        if mode == "cold":
                            subprocess.run([*cmd, str(source), str(out)], capture_output=True,
                                           timeout=30, check=True)
                        elif kind == "group":
                            assert group.run(source, out)["published"]
                        else:
                            pack.build(*pack.read_stage(source), out)
                        times[mode].append((perf_counter() - start) * 1000)
                        m = pack.check(out)
                        ids = {f["id"]: Path(f["newPath"]).stem for f in m["files"]}
                        assert len(ids) == len(spec["files"]) and len(m["plan"]["modules"]) == goal_count
                        actual = {}
                        for g in m["plan"]["modules"]:
                            key = g["id"]
                            files = sorted(ids[f] for f in g["fileIds"])
                            actual[key] = (g["feature"]["title"], files)
                            points = g["focus"]
                            assert all(q["line"] == 2 and q["side"] == "after" for q in points)
                            if kind == "group":
                                assert sorted(ids[q["fileId"]] for q in points) == truth[key][1][:6]
                            else:
                                assert [ids[x] for x in points[0]["relatedFileIds"]] == truth[key][1][1:3]
                        assert actual == truth and len(set(v[0] for v in actual.values())) == feature_count
                        output.append(hashlib.sha256(canonical(m)).hexdigest())
                assert len(set(output)) == 1
                record[kind] = dict(checked=len(output), digest=output[0],
                                    timings={k:stats(v) for k,v in times.items()})
            report["tasks"].append(record)
            print(name, len(spec["files"]), goal_count, feature_count, "group + pack verified")
    with (trial / "outcomes.json").open("x") as f:
        json.dump(report, f, indent=2)


if __name__ == "__main__":
    study(Path(sys.argv[1]))
