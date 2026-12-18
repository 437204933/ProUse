"""Produce a Chinese table from an existing paired run. Never reads or generates the corpus."""

import argparse
import json
from pathlib import Path


def read(path):
    return json.loads(path.read_bytes())


def pct(x):
    return "—" if x is None else f"{x * 100:.3f}%"


def f(value):
    return "—" if value is None else f"{value:.4f}"


def ratio(values):
    return "/".join(map(str, values))


def main(d):
    meta = read(d / "conditions.json")
    pair = read(d / "paired.json")
    main = read(d / "summary.json")
    scores = [main[k]["accuracy"] for k in "AB"]
    speed = [main[k]["speed"] for k in "AB"]
    cold = read(d / "cli/summary.json")
    assert meta["hashes"] == cold["hashes"]
    cli = [cold["results"][k] for k in "AB"]
    results = [read(d / f"cases-{k}.json") for k in "AB"]
    assert results[0].keys() == results[1].keys()
    kind = "开发集" if meta["split"] == "dev" else "锁定留出集"
    title = "同版校准" if len(set(meta["hashes"].values())) == 1 else "配对测量"
    rows = [
        f"# {kind} · {title}",
        "",
        "A 和 B 表示本次实际执行顺序中的两种策略编号。每个样本都交替运行两种策略，列顺序与匿名送审标签独立。",
        "",
    ]
    for arm, h in meta["hashes"].items():
        rows.append(f"- {arm} · `{h}`")
    rows.extend(
        [
            "",
            f"{meta['host']}，Python {meta['python']}，协议 {meta['protocol']}。每臂 {meta['batches']} 批，每例每批 {meta['repetitions']} 遍。每臂每例的质量只记一次。独立 CLI 每例每臂另执行 4 次。{meta['rustImport']['status']}。",
            "",
        ]
    )
    rows += ["## 文件与归属", "", "| 项目 | A | B |", "|---|---:|---:|"]

    def row(label, values):
        rows.append("| " + " | ".join([label] + list(map(str, values))) + " |")

    row(
        "全部 / 计分 / 有金标共享的用例",
        [ratio([x["samples"], x["scored"], x["sharedSamples"]]) for x in scores],
    )
    row("覆盖 / 输入文件", [ratio([x["coverage"], x["files"]]) for x in scores])
    row(
        "遗漏 / 虚构 / 重复 / 无效定位",
        [ratio([x[k] for k in ("missing", "phantoms", "duplicates", "invalid")]) for x in scores],
    )
    row("完全正确的分组例 / 计分例", [ratio([x["exactCases"], x["scored"]]) for x in scores])
    row("命中 / 应问 / 多问", [ratio([x["askHit"], x["askNeeded"], x["extraQuestions"]]) for x in scores])
    for k, label in [("decisions", "决定保留"), ("flat", "不分组校验")]:
        row(label, [ratio(x[k]) for x in scores])
    row("漏共享 / 错误共享", [ratio([x["lostShared"], x["falseShared"]]) for x in scores])
    for k, label in [
        ("importance", "影响依据"),
        ("focus", "问题证据"),
        ("focusWithLocation", "其中有定位标注"),
        ("focusWithoutLocation", "其中无位置可判"),
        ("focusMisassigned", "其中错误归属"),
        ("anchors", "已输出可判锚点，含误归属"),
        ("requiredAnchors", "全部登记位置已覆盖"),
        ("sharedAnchors", "共享定位覆盖"),
    ]:
        if k in scores[0]["evidence"]:
            row(label, [ratio(x["evidence"][k]) for x in scores])
    rows.extend(
        [
            "",
            "问题证据是行为、影响依据和已标位置的自动检查，不能证明每句提示都恰当。全部登记位置是可用定位的集合，分母包括未选入少数核查点的普通文件。",
            "",
            "| 口径 | A 精确率 / 召回率 / F1 | B 精确率 / 召回率 / F1 | F1 变化（百分点） |",
            "|---|---:|---:|---:|",
        ]
    )
    for k, label in [
        ("macro", "主指标，逐例宏平均"),
        ("micro", "合并全部归属"),
        ("through50Micro", "至多 50 文件的归属"),
        ("automaticMicro", "去掉手工归属"),
        ("sharedMacro", "预标共享宏平均"),
        ("sharedMicro", "预标共享合并"),
        ("sharedPenalizedMicro", "额外共享罚误报"),
        ("sharedUnionMicro", "金标与预测共享并集"),
        ("detectedSharedMicro", "共享文件识别"),
        ("autoSharedMicro", "去掉手工的共享识别"),
    ]:
        if k not in scores[0]:
            continue
        lines = [" / ".join(pct(x[k][m]) for m in ("precision", "recall", "f1")) for x in scores]
        a, b = [x[k]["f1"] for x in scores]
        row(label, lines + ["—" if None in (a, b) else f"{100 * (b - a):+.3f}"])
    for k, label in [
        ("micro", "归属"),
        ("sharedPenalizedMicro", "共享含罚分"),
        ("autoSharedMicro", "自动共享识别"),
    ]:
        row(
            label + " TP / FP / FN",
            [ratio([x[k][field] for field in ("tp", "fp", "fn")]) for x in scores] + [""],
        )
    rows.extend(
        [
            "",
            "## 从固定输入到首份有效包",
            "",
            "单位为毫秒。改善按 (A − B) / A 计算，正数表示缩短。同版差异只描述波动。各阶段分别取中位数，相加不等于总中位数。",
            "",
            "| 耗时 | A 中位 / P95 | B 中位 / P95 | 中位改善 |",
            "|---|---:|---:|---:|",
        ]
    )

    def timing(label, series):
        a, b = [x.get("median") for x in series]
        row(
            label,
            [f(x.get("median")) + " / " + f(x.get("p95")) for x in series]
            + [pct(1 - b / a) if a and b is not None else "—"],
        )

    for k, label in [("overall", "进程内全量"), ("first", "每批各例首遍"), ("warm", "每批后续重复")]:
        timing(label, [x[k] for x in speed])
    for i in range(meta["batches"]):
        timing(f"第 {i + 1} 批", [x["batches"][i] for x in speed])
    for key in speed[0]["sizeBins"]:
        timing(key + " 文件", [x["sizeBins"][key] for x in speed])
    timing("逐例中位的几何平均", [dict(median=x["geoMedianMs"]) for x in speed])
    for k, label in [
        ("context", "上下文"),
        ("assignment", "归属"),
        ("guidance", "引导"),
        ("packageCheck", "写包、回读校验与发布"),
    ]:
        timing(label, [x["phases"][k] for x in speed])
    for k, label in [
        ("beforePackaging", "打包前合计"),
        ("assignmentGuidance", "归属与引导合计"),
        ("simulatedWait", "模拟答复通信，已扣除"),
    ]:
        if k in speed[0]:
            timing(label, [x[k] for x in speed])
    for k, label in [
        ("overall", "独立 CLI"),
        ("first", "独立 CLI 首遍"),
        ("oneProcess", "其中单进程"),
        ("twoProcesses", "其中问答两进程"),
    ]:
        timing(label, [x[k] for x in cli])
    if (d / "cli/stress.json").exists():
        stress = read(d / "cli/stress.json")["results"]
        timing("附测 102 文件两进程，未计分", [stress[k]["elapsedMs"] for k in "AB"])
    rows += ["", "| 观测 | A | B |", "|---|---:|---:|"]
    for label, data in [("进程内", speed), ("独立 CLI", cli)]:
        row(
            label + " 成功 / 失败 / 超时",
            [ratio([x["overall"]["n"], x["failures"], x["timeouts"]]) for x in data],
        )
    for label, data in [("进程内", pair), ("独立 CLI", read(d / "cli/paired.json"))]:
        row(
            label + " 配对数，逐例比值中位 / P95",
            [
                f"{x['pairs']}，{f(x['ratioToOther']['median'])} / {f(x['ratioToOther'].get('p95'))}"
                for x in [data["A"], data["B"]]
            ],
        )
    for label, counts in [
        ("进程内", [main[k]["reads"] for k in "AB"]),
        ("独立 CLI", [x["readAudit"] for x in cli]),
    ]:
        row(
            label + " 输入 / 答复 / 校验 / 同路径重读",
            [
                ratio([x.get(k, 0) for k in ("stageReads", "answerReads", "verificationReads", "rereads")])
                for x in counts
            ],
        )
    rows += [
        "",
        "每例额外审计一次文件读取，独立于计时。进程内每臂每批解释器预启动，首次运行也不清系统页缓存。独立 CLI 计入启动和退出，模拟等待除外。每次都用本地规则，无结果缓存、生成模型调用、推理 token 或重试。固定材料已备好，无外部取数、人工等待或应用渲染。真实 Agent 阅读需求和获取内容的等待未包含在内。",
    ]
    rows += [
        "",
        "## 逐例",
        "",
        "用例后所列为策略 B 的漏项与多余项，采用序号从 0 开始的登记方案。下面列出的是合成样例键。",
        "",
        "| 样例 | A / B 的方案 | A / B 归属 F1 | A / B 中位毫秒 | B 漏项 / 多余项 |",
        "|---|---|---:|---:|---|",
    ]
    for name in sorted(results[0]):
        a, b = [x[name]["score"] for x in results]

        def val(x):
            return "平铺" if x["flat"] else pct(x["memberships"]["f1"])

        def items(v):
            return "、".join(f"功能{i}·{fid}" for i, fid in v) or "无"

        row(
            name,
            [
                ratio([a["registeredOption"], b["registeredOption"]]),
                " / ".join(map(val, [a, b])),
                " / ".join(f(x["byCase"][name]["median"]) for x in speed),
                items(b["missed"]) + " / " + items(b["extra"]),
            ],
        )
    rows += [
        "",
        "两臂的逐项遗漏、误报、已配对功能、核查点、定位和错误均见 [A](cases-A.json) 与 [B](cases-B.json)。[参数](conditions.json)、[汇总](summary.json)、[原始计时](runs.jsonl)、[配对比值](paired.json)、[独立 CLI](cli/summary.json)、[独立 CLI 原始计时](cli/runs.jsonl)。",
    ]
    (d / "MEASUREMENTS.md").write_text("\n".join(rows) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trial", type=Path)
    main(parser.parse_args().trial.resolve())
