"""Write a compact index of audited evidence. Does not run either strategy."""

import argparse
import os
from pathlib import Path

from audit import inspect_gate, inspect_measurement
from rate import read
from run import frozen_skill, ROOT, fingerprint


def pair(values):
    return "/".join(map(str, values))


def pct(value):
    return f"{value * 100:.3f}%"


def shift(a, b):
    return f"{100 * (1 - b / a):+.2f}%"


def med(x):
    return x["median"]


def ms_range(x):
    return f"{med(x):.3f} / {x['p95']:.3f}"


def render(accepted, final, target):
    scores = [
        "## 文件归属",
        "",
        "每个样本只计一次。归属和共享宏 F1 先按用例计算，再等权平均。平铺只验证唯一文件清单。",
        "",
        "| 对照 | 覆盖 | 分组全对 | 归属精确率 / 召回率 / 宏 F1 | 归属微 F1 | 预标共享宏 F1 | 加罚误共享微 F1 | 排除手工的共享识别 F1 | 错例 |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    checks = [
        "## 提问与定位",
        "",
        "登记位置只涵盖有可判定目标的归属。已生成的位置全对也可能只覆盖少数文件。各表中的 A、B 都指同一行实验的两个版本，和静态等级无关。",
        "",
        "| 对照 | 问中 / 应问 / 多问 | 保留决定 | 平铺 | 误共享 / 漏共享 | 共享位置 | 正确位置 / 已输出 | 正确位置 / 登记总数 |",
        "|---|---:|---:|---:|---:|---:|---:|---:|",
    ]
    timing = [
        "## 从输入就绪到首份预览",
        "",
        "单位为毫秒，时间列为中位数 / P95。正向变化表示耗时缩短。两臂各自的全量中位数和 P95 分别计算。独立 CLI 包括启动解释器及应问后重新启动的成本。",
        "",
        "| 同组试验 | 每臂次数，进程内 / CLI | A 进程内 | B 进程内 | 中位改善 | 两批各自变化 | A 独立 CLI | B 独立 CLI | CLI 中位改善 |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    stages = [
        "## 进程内各阶段",
        "",
        "单位为毫秒。各项中位数独立计算，相加不等于全流程中位数。外部取数、模拟等待、App 渲染、独立复核和静态检查均不在主计时中。",
        "",
        "| 对照 | 上下文 | 分组 | 引导 | 打包前合计 | 落盘与校验 | 首遍 | 后续 | 等待模拟回复 | 失败 / 超时 |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    reviews = [
        "## 已保留版本的独立复核与静态检查",
        "",
        "链接分别指向原始回复、逐项处理、质量报告和无模型检查。耗时单位为秒，退出码按复核、质量、Tier 1 的顺序列出。未保留试次见[过程记录](STATUS.md)。",
        "",
        "| 试次 | 候选指纹 | Gemini Helium XHigh | 质量 | Tier 1 | 各步骤耗时 | 退出码 |",
        "|---|---|---|---|---|---:|---:|",
    ]
    versions = [fingerprint(frozen_skill(d)) for d in accepted]
    for i, d in enumerate(accepted + final):
        if i < len(accepted):
            old, new = versions[max(0, i - 1)], versions[i]
        else:
            old, new = versions[0], versions[-1]
        meta = inspect_measurement(d, old, new)
        prefix = os.path.relpath(d, target.parent)
        name = str(d.relative_to(ROOT / "reports/iteration"))
        label = f"[{name}]({prefix}/MEASUREMENTS.md)"
        report = read(d / "summary.json")
        cli = read(d / "cli/summary.json")["results"]
        a, b = (report[k]["speed"] for k in "AB")
        x, y = (cli[k]["overall"] for k in "AB")
        batch = pair(shift(med(u), med(v)) for u, v in zip(a["batches"], b["batches"], strict=True))
        assert meta["split"] in ("dev", "holdout")
        timing.append(
            f"| {label} | {a['overall']['n']} / {x['n']} | {ms_range(a['overall'])} | {ms_range(b['overall'])} | {shift(med(a['overall']), med(b['overall']))} | {batch} | {ms_range(x)} | {ms_range(y)} | {shift(med(x), med(y))} |"
        )
        for k in "AB":
            row = f"{label} {k}"
            z = report[k]["accuracy"]
            m, e = z["macro"], z["evidence"]
            macro = " / ".join(pct(m[t]) for t in ("precision", "recall", "f1"))
            f1 = " | ".join(
                pct(z[f]["f1"]) for f in ("micro", "sharedMacro", "sharedPenalizedMicro", "autoSharedMicro")
            )
            scores.append(
                f"| {row} | {z['coverage']}/{z['files']} | {z['exactCases']}/{z['scored']} | {macro} | {f1} | {', '.join(z['mismatches']) or '无'} |"
            )
            checks.append(
                f"| {row} | {z['askHit']}/{z['askNeeded']}/{z['extraQuestions']} | {pair(z['decisions'])} | {pair(z['flat'])} | {z['falseShared']}/{z['lostShared']} | {pair(e['sharedAnchors'])} | {pair(e['anchors'])} | {pair(e['requiredAnchors'])} |"
            )
            s = report[k]["speed"]
            p = s["phases"]
            values = [
                p["context"],
                p["assignment"],
                p["guidance"],
                s["beforePackaging"],
                p["packageCheck"],
                s["first"],
                s["warm"],
                s["simulatedWait"],
            ]
            parts = " | ".join(f"{med(v):.4f}" if v["n"] else "—" for v in values)
            stages.append(f"| {row} | {parts} | {s['failures']}/{s['timeouts']} |")
        if i >= len(accepted):
            continue
        gate = inspect_gate(d, new)
        rating = read(d / "quality/rating.json")
        folder = rating["review"]
        logs = [read(d / folder / "invocation.json"), rating, read(d / "tier1/invocation.json")]
        durations = pair(f"{v['seconds']:.1f}" for v in logs)
        status = pair(v["exitCode"] for v in logs)
        reviews.append(
            f"| {label} | {new[:12]} | [{gate['material']}]({prefix}/{folder}/agy-review.txt) · [处置]({prefix}/{folder}/disposition.md) | [{gate['score']:.1f} {gate['grade']}]({prefix}/quality/skillevaluator-quality.md) | [{'通过' if gate['tier1Pass'] else '有发现'}]({prefix}/tier1/skillevaluator-tier1.md) | {durations} | {status} |"
        )
    head = [
        "# 分块对照数据",
        "",
        "逐轮对照中 A 为上一采用版、B 为本次候选。第一行是 V0 同版校准。最终对照直接用 V0 和冻结最佳版在同一批次复跑。各试次的时间只在同一试次内比较。具体方法见[复跑说明](REPRODUCE.md)。",
    ]
    return (
        "\n\n".join("\n".join(section) for section in (head, timing, scores, checks, stages, reviews)) + "\n"
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("accepted", type=Path, nargs="+")
    p.add_argument("--final", type=Path, nargs="*", default=[])
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    body = render([d.resolve() for d in args.accepted], [d.resolve() for d in args.final], args.out.resolve())
    with args.out.open("x") as f:
        f.write(body)
