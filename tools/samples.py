"""Generate only invented, local data. Never queries a repository."""

import argparse
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills" / "prouse" / "scripts"))
import pack


def hint(key, question, line=1, why="检查可见行为与约定一致", side="after", symbol=None):
    return dict(
        id=f"q-{key}", fileId=key, question=question, rationale=why, line=line, side=side, symbol=symbol
    )


def group(key, title, files, purpose, scope, reason, focus, level="medium", shared=None):
    return dict(
        id=key,
        title=title,
        fileIds=files,
        purpose=purpose,
        scope=scope,
        reason=reason,
        importance=level,
        focus=focus,
        sourceIds=["scenario"],
        sharedReasons=shared or {},
    )


def sample(kind):
    if kind == "flat":
        spec, data = sample("demo")
        spec["beforeLabel"] = "列表 · 初版"
        spec["plan"].update(preferFlat=True, modules=[])
        return spec, data
    spec = dict(
        title="输入校验与后台重试",
        sourceLabel="本机示例 · 延迟任务",
        beforeLabel="初版",
        afterLabel="修订版",
        files=[],
        plan=dict(
            revision=1,
            modules=[],
            sources=[
                dict(
                    id="scenario",
                    label="延迟任务交互约定",
                    status="已核对",
                    locator="合成示例 · 校验覆盖与取消重试",
                )
            ],
            openQuestions=[],
        ),
    )
    data = {}

    def file(key, old, new, path=None, previous=None):
        path = path or key + ".ts"
        spec["files"].append(
            dict(
                key=key,
                oldPath=(previous or path) if old is not None else None,
                newPath=path if new is not None else None,
            )
        )
        for s, v in (("before", old), ("after", new)):
            if v is not None:
                data[key, s] = v if isinstance(v, bytes) else v.encode()

    groups = spec["plan"]["modules"]
    if kind == "workspace":
        spec.update(title="商品搜索与收藏", sourceLabel="本机示例", beforeLabel="原有搜索", afterLabel="搜索体验升级")
        spec["plan"]["sources"][0].update(label="检索交互约定", locator="合成示例")
        def source(key, path, old, new):
            file(key, old, new, "src/" + path)
        before = """import { formatName } from '../shared/format';
import { recent } from './history';

export function search(query: string) {
  const q = query;
  if (!q) return [];
  return recent(q).map(formatName);
}
"""
        after = before.replace("= query;", "= query.trim();").replace("return [];", "return recent().slice(0, 5);")
        source("input","search/index.ts",before,after)
        source("history","search/history.ts","export function recent(q: string) { return cache(q); }\n",
               "export function recent(q = '') { return cache(q); }\n")
        source("item","search/results/Item.ts","export const lines = 1;\n","export const lines = 2;\n")
        source("empty","search/results/Empty.ts","export const retry = false;\n","export const retry = true;\n")
        source("size","search/results/list/size.ts","export const limit = 20;\n","export const limit = 50;\n")
        source("reset","search/results/list/scroll.ts","reset(0);\n","if (newQuery) reset(0);\n")
        source("card","saved/Card.ts","show(item);\n","show(item, saved);\n")
        source("save","saved/store.ts","add(item);\n","if (!saved) add(item);\n")
        source("limit","network/retry.ts","retry(3);\n","retry(1);\n")
        source("error","network/notify.ts","hide();\n","showRetry();\n")
        source("test","search/search.spec.ts","match('');\n","match(' ');\n")
        groups.extend([
            group("entry","搜索输入",["input","history","test"],"空白输入回到最近搜索。","入口", "空输入显示历史",
                  [dict(hint("input","输入全是空格时，是否回到最近搜索？",6,"空输入最多展示五条历史，不发送请求。"),relatedFileIds=["history"]),
                   hint("history","历史列表是否能在无关键词时读取？",1,"未传关键词时使用空字符串。")]),
            group("results","结果展示",["item","empty","size","reset"],"搜索结果保留更完整的商品名称。","列表","阅读更多内容",
                  [dict(hint("item","长商品名是否保留两行？",1,"同时检查空结果提示的重试入口。"),relatedFileIds=["empty"]),
                   dict(hint("reset","加载下一页时滚动位置是否保持？",1,"仅在更换搜索词后回到顶部。"),relatedFileIds=["size"])]),
            group("saved","收藏商品",["card","save"],"已收藏的商品会显示标记，重复点击不会新增记录。","商品","防止重复",
                  [dict(hint("save","重复收藏是否只会保留一条？",1),relatedFileIds=["card"])]),
            group("network","请求失败与重试",["limit","error"],"搜索失败后减少自动重试次数，并允许手动重试。","请求","减少等待",
                  [dict(hint("limit","自动重试后能否手动重试？",1),relatedFileIds=["error"])])
        ])
        for g in groups[:2]:
            g["feature"] = dict(title="搜索与结果浏览",summary="清空搜索框后显示最近搜索，翻页时保留浏览位置。")
        return spec,data
    if kind in {"scope", "scope-empty"}:
        spec["title"] = "阅读范围 · 延迟任务"
        file("setup", None, "export const ready = true;\n", "__tests__/setup.ts")
        file("manual", "# Run\n", "# Usage\n", "README.MD")
        groups.append(group(
            "m-checks", "验证辅助与说明", ["setup", "manual"],
            "说明如何运行验证。", "仅包含测试工具和文档。", "确保验证步骤可重复。",
            [hint("setup", "初始化是否就绪？"), hint("manual", "使用说明是否同步？")],
        ))
        if kind == "scope":
            demo, pairs = sample("demo")
            spec["files"].extend(demo["files"])
            data.update(pairs)
            file("unit", "it('old');\n", "it('new');\n", "src/validate.spec.ts")
            file("guide", "Old guide\n", None, "docs/retry.rst")
            first, second = demo["plan"]["modules"]
            first["fileIds"].insert(0, "unit")
            first["focus"].insert(0, hint("unit", "校验用例是否正确？"))
            second["fileIds"].extend(["unit", "guide"])
            second["focus"] = [hint("guide", "旧说明能否移除？", side="before")]
            first["sharedReasons"]["unit"] = "核对输入校验失败的分支。"
            second["sharedReasons"]["unit"] = "校验失败后重试应停止。"
            groups.extend([first, second])
    elif kind == "demo":
        file(
            "validate",
            "export function onInput(text: string) {\n  validate(text);\n}\n",
            "import { restart } from './timer';\n\nexport function onInput(text: string) {\n  restart(() => validate(text));\n}\n",
        )
        file(
            "retry",
            "export function retry() {\n  run();\n}\n",
            "import { schedule, cancelRetry } from './timer';\n\nexport function retry() {\n  schedule(run);\n}\nexport function stop() {\n  cancelRetry();\n}\n",
        )
        old = [
            "let id: number;",
            "let retryId: number;",
            "",
            "export function restart(fn: () => void) {",
            "  id = window.setTimeout(fn, 100);",
            "}",
            "",
            "export function cancel() {",
            "  id = 0;",
            "}",
        ]
        new = old[:4] + [
            "  cancel();",
            "  id = window.setTimeout(fn, 250);",
            "}",
            "function cancel() { clearTimeout(id); }",
        ]
        body = ["", "// 计时单位为毫秒"] + [f"export const backoff{n} = {n * 100};" for n in range(1, 46)]
        old += body + ["", "export function schedule(fn: () => void) {", "  setTimeout(fn, 500);", "}"]
        new += body + [
            "",
            "export function schedule(fn: () => void) {",
            "  retryId = window.setTimeout(fn, 500);",
            "}",
            "",
            "export function cancelRetry() {",
            "  clearTimeout(retryId);",
            "}",
        ]
        file("timer", "\n".join(old) + "\n", "\n".join(new) + "\n")
        groups.extend(
            [
                group(
                    "m-input",
                    "输入校验",
                    ["validate", "timer"],
                    "用户停止输入后，只校验最近一次内容。",
                    "输入事件和延迟校验，不含后台请求的调度。",
                    "过期的校验结果可能覆盖最新输入。",
                    [
                        hint(
                            "timer",
                            "再次输入时，是否取消上一次排队的校验？",
                            8,
                            "防止旧回调覆盖最近一次输入",
                            "after",
                            "cancel",
                        ),
                        hint("validate", "输入事件是否都经过防抖入口？", 4, "保证每次输入都能重置计时"),
                    ],
                    shared={"timer": "重新输入时，要取消旧的校验回调。"},
                ),
                group(
                    "m-retry",
                    "后台重试",
                    ["retry", "timer"],
                    "请求短暂失败后延迟重试，任务取消时停止调度。",
                    "仅覆盖重试的调度和中止，不改变输入校验。",
                    "取消后仍触发回调会产生重复请求。",
                    [
                        hint(
                            "timer",
                            "中止任务后，重试回调还会执行吗？",
                            len(new) - 1,
                            "检查取消操作使用了重试自己的句柄",
                            "after",
                            "cancelRetry",
                        ),
                        hint("retry", "停止任务能否到达清理函数？", 7, "确认取消路径可达"),
                    ],
                    "high",
                    {"timer": "任务终止时，清除等待中的重试计时器。"},
                ),
            ]
        )
    elif kind == "edge":
        spec["title"] = "文件类型与行号"
        file("added", None, "export const title = '新增 🌱';\n", "one/name.ts")
        file("deleted", "first\nremoved\n", None, "two/name.ts")
        file("rename", "原文\n", "原文\n", "new/place.md", "old/place.md")
        file("move", "a\nb\n", "a\nc\n", "moved/index.rs", "original/index.rs")
        file("empty", None, b"", "empty.txt")
        file("blank", b"x\n", b"", "blank.txt")
        file("binary", b"\0AB", b"\0CDEF", "icon.bin")
        file("encoding", b"\xff", b"\xfe", "raw.dat")
        file("unicode", "中文👀 + 👨‍👩‍👧‍👦\n", "中文📘 + 👨‍👩‍👧‍👦\n", "中文/名字.ts")
        file("long", "a" * 90000 + "旧尾", "a" * 90000 + "新尾", "many/long.ts")
        file("last", "return 1;", "return 1;\n", "newline.js")
        groups.append(
            group(
                "m-edge",
                "文件迁移",
                [f["key"] for f in spec["files"]],
                "检查路径调整和文件兼容性。",
                "包含新增、删除和迁移，不含调度行为。",
                "路径变化会影响引用。",
                [hint("deleted", "删除前的旧逻辑是否仍有引用？", 2, "迁移后不应依赖原位置", "before")],
            )
        )
    elif kind == "large":
        spec["title"] = "组件迁移 · 300 个文件"
        for i in range(300):
            n = 10_000 if i == 299 else 40
            old = [f"export const value{a} = {a};" for a in range(1, n + 1)]
            new = old.copy()
            new[4] = f"export const value5 = {i + 100};"
            new[-1] = "export const last = '已到末尾';"
            file(
                f"x{i}",
                "\n".join(old) + "\n",
                "\n".join(new) + "\n",
                f"area-{i // 10 + 1:02}/component-{i:03}/index.ts",
            )
        for i in range(30):
            keys = [f"x{k}" for k in range(i * 10, (i + 1) * 10)]
            if i:
                keys.append(f"x{10 * i - 1}")
            shared = {
                v: f"核对区域 {i + 1} 读取的映射与相邻区域保持一致。"
                for v in keys
                if (int(v[1:]) + 1) % 10 == 0 and v != "x299"
            }
            groups.append(
                group(
                    f"m{i}",
                    f"区域 {i + 1:02} · 映射更新",
                    keys,
                    "调整组件读取的初始值。",
                    "本区域值映射，不含其它区域的界面。",
                    "初始值变化会影响首屏。",
                    [
                        hint(keys[0], "默认值是否正确？", 5),
                        hint(keys[9], "末行是否可以定位？", 10000 if i == 29 else 40),
                    ]
                    + ([hint(keys[-1], "上一个区域提供的默认值能否沿用？", 5)] if i else []),
                    ("high", "medium", "low")[i % 3],
                    shared,
                )
            )
    return spec, data


def create_workspace(project):
    """Create a self-contained, synthetic review in a fresh directory."""
    project = project.absolute()
    project.mkdir(mode=0o700)
    spec, data = sample("workspace")
    manifest = pack.build(spec, data, project / ".prouse" / "search")
    for item in spec["files"]:
        target = project / item["newPath"]
        target.parent.mkdir(exist_ok=True, parents=True)
        target.write_bytes(data[item["key"], "after"])
    shared = project / "src/shared"
    shared.mkdir()
    (shared / "format.ts").write_text(
        "// 商品名称\nexport function formatName(name: string) {\n  return name.trim();\n}\n", encoding="utf-8"
    )
    (shared / "unchanged.ts").write_text("export const workspaceOnly = 42;\n")
    return manifest


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    p.add_argument("--kind", choices=("demo", "edge", "large", "flat", "scope", "scope-empty", "workspace", "project"), default="demo")
    args = p.parse_args()
    if args.kind == "project":
        result = create_workspace(args.output)
        folder = args.output / ".prouse" / "search"
    else:
        result = pack.build(*sample(args.kind), args.output)
        folder = args.output
    print(folder / "manifest.json", len(result["files"]), len(result["plan"]["modules"]))
