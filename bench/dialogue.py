"""Create a readable record of the five registered synthetic clarifications only."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from run import CURRENT, canonical, cohort, fingerprint, stage
from score import case_score


def call(script, *args, code=0):
    run = subprocess.run(
        [sys.executable, "-B", "scripts/" + script + ".py", *args],
        cwd=CURRENT,
        capture_output=True,
        timeout=20,
        check=False,
    )
    assert run.returncode == code, (code, run.returncode)
    return json.loads(run.stdout)


def main(destination):
    source = fingerprint(CURRENT)
    inputs, answers, truth = (cohort("dev", name) for name in ("inputs", "responses", "truth"))
    lines = [
        "# A15 · 五次合成对话回放",
        "",
        "下面的问题来自实际命令行输出。回答来自开发集预先登记的模拟选择。未向用户发送这些问题，也未替用户确认任何真实草案。",
        "",
        "被测目录指纹为 " + source + "。",
        "",
        "每例启动分组命令，检查退出码 2、问题内容、尚未写包。只有收到登记的答复后才用相对路径传入回答，验证实际方案和完整性。最后保留已经明确的决定重新运行，验证不再询问、清单逐项相同。",
        "",
    ]
    with TemporaryDirectory(prefix="reader-dialogue-") as root:
        root = Path(root)
        stage({k: inputs[k] for k in answers}, root / "input")
        for key, reply in sorted(answers.items()):
            file = root / "input" / key / "stage.json"
            out = root / "preview" / key
            question = call("group", file, out, code=2)
            assert question["published"] is False and not out.exists() and question["questions"]
            (file.parent / "answer.json").write_bytes(canonical(reply))
            summary = call("group", file, out, "--answer", "answer.json")
            check = call("pack", "check", out)
            assert summary["snapshotId"] == check["snapshotId"]
            book = json.loads((out / "manifest.json").read_bytes())
            diagnostic, _ = case_score(inputs[key], truth[key], book, question["questions"])
            assert not diagnostic["errors"] and not diagnostic["extra"] and not diagnostic["missed"]
            spec = json.loads(file.read_bytes())
            spec.setdefault("decision", {}).update(reply)
            file.write_bytes(canonical(spec))
            replay = root / "replay" / key
            call("group", file, replay)
            assert json.loads((replay / "manifest.json").read_bytes()) == book
            names = {g["id"]: g["title"] for g in spec["context"]["goals"]}
            paths = {f["key"]: f.get("newPath") or f["oldPath"] for f in spec["files"]}
            lines.extend(["## " + key, ""])
            for prompt in question["questions"]:
                lines.extend(["> " + prompt["prompt"], ""])
            action = {"separate": "保留独立模块", "combine": "合并为一组", "flat": "不拆分，按文件看"}[
                reply["mode"]
            ]
            lines.append("模拟选择为「" + action + "」。")
            for f, destinations in reply.get("placements", {}).items():
                lines.append(paths[f] + " 归入 " + "、".join(names[g] for g in destinations) + "。")
            lines.extend(
                [
                    "",
                    f"校验通过，得到 {check['files']} 个文件、{check['groups']} 个模块。沿用决定重跑时没有再次提问。",
                    "",
                ]
            )
            for group in book["plan"]["modules"]:
                lines.append(
                    "- "
                    + group["title"]
                    + " · "
                    + group["purpose"]
                    + "涉及 "
                    + str(len(group["fileIds"]))
                    + " 个文件。"
                )
            lines.append("")
    assert source == fingerprint(CURRENT)
    with destination.open("x") as f:
        f.write("\n".join(lines))
    print("Verified", len(answers), "synthetic response paths and deterministic replays", source[:12])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    main(parser.parse_args().destination)
