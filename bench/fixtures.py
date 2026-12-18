"""Freeze explicitly synthetic, behavior-labelled cases. Never import this from a strategy."""

import base64
import gzip
import hashlib
import json
import random
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORPUS = ROOT / "bench" / "corpus"
LEVEL = {"data": "high", "critical": "high", "behavior": "medium", "visual": "low"}


def blob(value):
    return base64.b64encode(value if isinstance(value, bytes) else value.encode()).decode()


def goal(title, when, result, excludes, term, impact, risk):
    return dict(
        id="g" + hashlib.sha256(title.encode()).hexdigest()[:7],
        title=title,
        when=when,
        result=result,
        excludes=excludes,
        terms=[term],
        impact=impact,
        risk=risk,
        sourceIds=["memo", "code"],
    )


# All facts are invented. No file assignments or path labels are provided as terms.
CHECK = goal(
    "输入校验",
    "连续输入",
    "仅校验最后一次输入",
    "重试调度",
    "validateInput",
    "behavior",
    "旧校验会覆盖最新输入。",
)
RETRY = goal(
    "重试取消",
    "取消后台任务",
    "停止排队中的重试",
    "输入事件",
    "stopRetry",
    "critical",
    "回调重入会重复执行任务。",
)
PIN = goal(
    "置顶项目",
    "点击置顶",
    "将所选项固定在列表头部",
    "颜色标记",
    "pinEntry",
    "behavior",
    "错误排序会隐藏用户选中的项目。",
)
TINT = goal(
    "显示色标",
    "切换色标",
    "只改变项目的标记颜色",
    "置顶顺序",
    "tintEntry",
    "visual",
    "错误色标会造成局部辨认困难。",
)
RESTORE = goal(
    "恢复版本",
    "选择旧版本",
    "恢复所选版本的正文",
    "打印设置",
    "restoreCopy",
    "data",
    "选错版本会覆盖现有正文。",
)
PRINT = goal(
    "打印预览",
    "点击预览",
    "展示分页后的纸张布局",
    "保存版本",
    "previewSheet",
    "behavior",
    "分页偏移会影响打印结果。",
)
HIDE = goal(
    "隐藏旁注", "关闭旁注", "折叠纸张边缘的旁注", "正文编辑", "hideNotes", "visual", "仅影响纸张边缘的展示。"
)


class Case:
    def __init__(self, name, *goals):
        self.name = name
        self.goals = list(goals)
        self.spec = dict(
            title="与".join(g["title"] for g in goals),
            sourceLabel="合成材料",
            beforeLabel=name + "-a",
            afterLabel=name + "-b",
            files=[],
            context=dict(
                sources=[
                    dict(id="memo", label="行为说明", locator="验收条件", status="已核对"),
                    dict(id="code", label="变更文件", locator="调用与声明", status="代码事实"),
                ],
                goals=self.goals,
            ),
        )
        self.sides = {}
        self.expected = [[] for _ in self.goals]
        self.locations = {}
        self.asked = False
        self.reply = None
        self.mode = "separate"
        self.manual = {}
        self.alternatives = []

    def add(self, path, old, new, targets, previous=None, anchors=None):
        key = "k" + str(len(self.spec["files"]) + 1)
        item = dict(key=key)
        for field, side, content, filename in (
            ("oldPath", "before", old, previous or path),
            ("newPath", "after", new, path),
        ):
            if content is not None:
                item[field] = filename
                item[side] = side + "/" + key + ".dat"
                self.sides[item[side]] = blob(content)
        self.spec["files"].append(item)
        for n in targets:
            self.expected[n].append(key)
            loc = (anchors or {}).get(n)
            if loc:
                self.locations.setdefault(key, {})[str(n)] = loc
        return key

    def entry(self, n, path, *, also="", pad=0):
        term = self.goals[n]["terms"][0]
        name = "entry" + str(len(self.spec["files"]))
        prefix = "".join(f"const invariant{i} = {i};\n" for i in range(pad))
        return self.add(
            path,
            prefix + f"export function {name}(x) {{ return x; }}\n",
            prefix + f"export function {name}(x) {{ {also}return {term}(x); }}\n",
            [n],
            anchors={n: ["after", pad + 1]},
        )

    def choice(self, mode, placements=None, asked=False):
        decision = {"mode": mode}
        self.asked = asked
        self.mode = mode
        if placements:
            self.manual = placements
            decision["placements"] = {
                key: [self.goals[i]["id"] for i in ns] for key, ns in placements.items()
            }
        if asked:
            self.reply = decision
        else:
            self.spec["decision"] = decision

    def freeze(self):
        random.Random(self.name).shuffle(self.spec["files"])
        expected = []
        for n, g in enumerate(self.goals):
            expected.append(
                dict(
                    intent=g["result"],
                    title=g["title"],
                    risk=g["risk"],
                    level=LEVEL[g["impact"]],
                    files=self.expected[n],
                    locations={k: links[str(n)] for k, links in self.locations.items() if str(n) in links},
                )
            )
        if self.mode == "combine":
            high = max(expected, key=lambda x: {"high": 3, "medium": 2, "low": 1}[x["level"]])["level"]
            expected = [
                dict(
                    intent="；".join(g["intent"] for g in expected),
                    title=self.spec["title"],
                    risk="；".join(g["risk"] for g in expected),
                    level=high,
                    files=[f["key"] for f in self.spec["files"]],
                    locations={},
                )
            ]
        if self.mode == "flat":
            expected = []
        oracle = dict(
            asked=self.asked, mode=self.mode, manual=self.manual, choices=[expected, *self.alternatives]
        )
        return dict(stage=self.spec, content=self.sides), oracle, self.reply


def conflict(name, response, g1, g2):
    c = Case(name, g1, g2)
    c.entry(0, "core/a.ts", pad=28)
    c.entry(1, "core/b.ts", pad=28)
    c.spec["context"]["claims"] = [
        dict(sourceId="memo", relation="combine"),
        dict(sourceId="code", relation="separate"),
    ]
    c.choice(response, asked=True)
    return c


def shared_case(name, g1, g2, *, direct=True, helper="handle"):
    c = Case(name, g1, g2)
    c.entry(0, "actions/start.ts", also=helper + "(x); ", pad=32)
    c.entry(1, "actions/stop.ts", also=helper + "(x); ", pad=46)
    if direct:
        body = "\n".join(
            "  if (mode === " + str(i) + ") " + g["terms"][0] + "(x);" for i, g in enumerate(c.goals)
        )
        new = "export function " + helper + "(x, mode) {\n" + body + "\n}\n"
        anchors = {0: ["after", 2], 1: ["after", 3]}
    else:
        new = "export function " + helper + "(x) { return merge(x, 10); }\n"
        anchors = {0: ["after", 1], 1: ["after", 1]}
    c.add(
        "shared/dispatch.ts",
        "export function " + helper + "(x) { return x; }\n",
        new,
        [0, 1],
        anchors=anchors,
    )
    return c


def dev():
    a = Case("D01", CHECK)
    a.entry(0, "ui/start.ts", pad=55)
    a.add(
        "qa/input.test.ts",
        "it('input', ()=>assert(input()))\n",
        "it('last', ()=>assert(validateInput(current)))\n",
        [0],
    )
    a.add("telemetry/events.ts", None, "export function track(x) { sample(validateInput(x)); }\n", [0])
    a.add("styles/form.css", ".warning { color: #aaa; }\n", ".warning { color: #934; }\n", [0])
    yield a
    a = Case("D02", PIN, TINT)
    for i in range(6):
        a.entry(i % 2, f"list/f{i}.ts", pad=30 + i)
    yield a
    yield shared_case("D03", CHECK, RETRY)
    yield conflict("D04", "separate", PRINT, HIDE)
    yield conflict("D05", "combine", PIN, TINT)
    yield conflict("D06", "flat", CHECK, RETRY)
    a = shared_case("D07", PRINT, RESTORE)
    a.choice("flat")
    yield a
    a = Case("D08", PIN, TINT)
    a.entry(0, "list/main.ts")
    a.entry(1, "list/color.ts")
    k = a.add("list/animate.ts", "ease();\n", "tintEntry(current);\n", [0])
    a.choice("separate", {k: [0]})
    yield a
    a = Case("D09", RESTORE, PRINT, HIDE)
    for n in range(99):
        a.entry(n % 3, f"components/v{n}/index.ts", pad=60 + (n % 20))
    a.add("old/archive.ts", "restoreCopy(draft);\n", None, [0], anchors={0: ["before", 1]})
    a.add("new/place.ts", "previewSheet(a);\n", "previewSheet(b);\n", [1], "previous/print.ts")
    a.entry(2, "components/tail.ts", pad=9999)
    yield a
    a = Case("D10", CHECK, RETRY)
    a.entry(0, "input/main.ts", also="clearClock(x); ", pad=35)
    a.entry(1, "tasks/app.ts", also="clearClock(x); ", pad=40)
    a.add(
        "common/clock.ts",
        "export function clearClock(x) { reset(x); }\n",
        "export function clearClock(x) { release(x); }\n// validateInput uses the same active handle.\n",
        [0, 1],
        anchors={0: ["after", 1], 1: ["after", 1]},
    )
    yield a
    a = Case("D11", PIN, TINT)
    a.entry(0, "menu/a.ts", pad=40)
    a.entry(1, "menu/b.ts", pad=40)
    a.add(
        "tests/item.test.ts",
        "test(() => select(row));\n",
        "// tintEntry is intentionally outside this test.\ntest(() => pinEntry(row));\n",
        [0],
        anchors={0: ["after", 2]},
    )
    yield a
    yield shared_case("D12", RESTORE, PRINT, direct=False, helper="queuePaint")
    a = Case("D13", RESTORE, PRINT, HIDE)
    for n in range(9):
        a.entry(n % 3, f"pages/p{n}/unit.ts", also="commonFrame(x); " if n < 2 else "", pad=34 + n)
    a.add(
        "core/tick.ts",
        "export function commonFrame(x) { refresh(x); }\n",
        "// previewSheet support\nexport function commonFrame(x) { refresh(clone(x)); }\n",
        [0, 1],
        anchors={0: ["after", 2], 1: ["after", 2]},
    )
    yield a
    a = Case("D14", PIN, TINT)
    a.entry(0, "list/pin.ts")
    a.entry(1, "list/tint.ts")
    k = a.add("theme/dot.bin", None, b"\x00\x01\x02", [1])
    a.choice("separate", {k: [1]})
    yield a
    a = Case("D15", PRINT, RESTORE)
    a.entry(0, "forms/a.ts")
    a.entry(1, "forms/b.ts")
    k = a.add("shared/slot.ts", "let limit = 5;\n", "let limit = 7;\n", [0, 1])
    a.choice("separate", {k: [0, 1]}, asked=True)
    yield a
    a = Case("D16", PIN, TINT)
    a.add("legacy/drop.ts", "pinEntry(previous);\n", None, [0], anchors={0: ["before", 1]})
    a.add("new/preview.ts", None, "tintEntry(current);\n", [1], anchors={1: ["after", 1]})
    yield a
    a = Case("D17", CHECK, RETRY)
    for i in range(15):
        a.entry(i % 2, f"tasks/{i}.ts", pad=120)
    a.add(
        "qa/cancel.test.ts",
        "run();\n",
        "// unrelated: validateInput\nassert(stopRetry(x));\n",
        [1],
        anchors={1: ["after", 2]},
    )
    yield a
    a = Case("D18", RESTORE, PRINT)
    for i in range(41):
        a.entry(i % 2, f"documents/a{i}.ts", pad=100)
    a.add("doc/help.txt", "restoreCopy\n", "restoreCopy\npreviewSheet\n", [0, 1], anchors={1: ["after", 2]})
    yield a

    a = Case("D19", PRINT, RESTORE)
    a.entry(0, "editor/show.ts", also="startLayout(x); ", pad=71)
    a.entry(1, "editor/save.ts", pad=34)
    a.add(
        "editor/display.ts",
        "export function startLayout(x) { return x; }\n",
        "export function startLayout(x) { return wrap(x); }\n",
        [0],
    )
    a.add("theme/badge.css", ".previewSheet { opacity: .4; }\n", ".previewSheet { opacity: 1; }\n", [0])
    yield a
    a = Case("D20", PRINT, RESTORE)
    a.entry(0, "photo/entry.ts", pad=80)
    a.entry(1, "photo/load.ts", pad=55)
    a.add("photo/report.ts", "const detail = 0;\n", "record(previewSheet(value));\n", [0])
    a.add("photo/reset.test.ts", "expect(version);\n", "expect(restoreCopy(saved));\n", [1])
    yield a
    a = Case("D21", CHECK, RETRY)
    a.add(
        "runtime.ts",
        "start();\n",
        "validateInput(x);\nstopRetry(y);\n",
        [0, 1],
        anchors={0: ["after", 1], 1: ["after", 2]},
    )
    a.choice("separate", asked=True)
    yield a
    a = Case("D22", RESTORE, PRINT, HIDE)
    for n in range(30):
        a.entry(n % 3, f"pieces/section{n}.ts", pad=55)
    a.add("legacy/notes.ts", "hideNotes(false);\n", None, [2])
    yield a


def holdout():
    # Independent domains, file layouts and languages. Never used to choose a policy.
    a1 = goal(
        "租约续期",
        "租期即将结束",
        "只为有效租约延长时限",
        "发送提醒",
        "renewLease",
        "critical",
        "过期续约会占用稀缺资源。",
    )
    a2 = goal(
        "到期提醒",
        "达到提前提醒时刻",
        "仅发送一次到期提醒",
        "变更租期",
        "pingExpiry",
        "behavior",
        "多次提醒会打扰收件人。",
    )
    a3 = goal(
        "归还资源",
        "确认归还",
        "记录归还并释放占用",
        "通知渠道",
        "releaseSeat",
        "data",
        "错误释放会导致租用记录丢失。",
    )
    b1 = goal(
        "裁取区域",
        "拖动选区",
        "仅取选中范围的像素",
        "旋转画布",
        "cropArea",
        "behavior",
        "选区越界会造成图像偏移。",
    )
    b2 = goal(
        "旋转画布",
        "使用旋转工具",
        "绕画布中心转动",
        "裁剪区域",
        "rotateCanvas",
        "behavior",
        "中心点错误会改变图像位置。",
    )
    c = Case("H01", b1)
    c.entry(0, "view/grab.ts", pad=75)
    c.add("tests/pixel.py", None, "def test_bounds():\n    assert cropArea(box).width == 5\n", [0])
    c.add("observability/count.py", "emit(width)\n", "emit(cropArea(box).width)\n", [0])
    yield c
    c = Case("H02", a1, a2, a3)
    for i in range(15):
        c.entry(i % 3, f"jobs/task{i}.ts", pad=84)
    yield c
    c = Case("H03", b1, b2)
    c.entry(0, "draw/select.ts", also="applyGrid(x); ", pad=17)
    c.entry(1, "draw/turn.ts", also="applyGrid(x); ", pad=19)
    c.add(
        "engine/grid.ts",
        "export function applyGrid(x) { return x; }\n",
        "export function applyGrid(x) { return snap(x); }\n/* Also called by cropArea. */\n",
        [0, 1],
        anchors={0: ["after", 1], 1: ["after", 1]},
    )
    yield c
    c = Case("H04", a1, a2)
    c.add("api/lease.py", "def extend(t):\n    return t\n", "def extend(t):\n    return renewLease(t)\n", [0])
    c.add("api/alarm.py", "def send(t):\n    return t\n", "def send(t):\n    return pingExpiry(t)\n", [1])
    c.add(
        "test/time.py",
        "def test_valid():\n    pass\n",
        "def test_valid():\n    # pingExpiry belongs to another job\n    assert renewLease(active)\n",
        [0],
        anchors={0: ["after", 3]},
    )
    yield c
    yield conflict("H05", "combine", a1, a2)
    c = Case("H06", a1, a2, a3)
    for i in range(113):
        c.entry((i + 1) % 3, f"lease/s{i}/state.ts", pad=43)
    c.add("old/stale.ts", "releaseSeat(resource);\n", None, [2], anchors={2: ["before", 1]})
    c.entry(1, "core/final.ts", pad=8999)
    c.add("account/tile.ts", "renewLease(v1);\n", "renewLease(v2);\n", [0], "legacy/banner.ts")
    yield c
    c = Case("H07", a1, a2)
    c.entry(0, "clock/mutate.ts")
    c.entry(1, "clock/signal.ts")
    k = c.add("ui/color.css", ".display {opacity:0}\n", ".display {opacity:1}\n", [1])
    c.choice("separate", {k: [1]})
    yield c
    yield shared_case("H08", b1, b2, direct=False, helper="drawCursor")
    c = Case("H09", a2, a3)
    c.entry(0, "side/warn.ts", pad=15)
    c.entry(1, "side/return.ts", pad=17)
    c.choice("flat")
    yield c
    c = Case("H10", b1, b2)
    for i in range(9):
        c.entry((i + 1) % 2, f"controls/r{i}.ts", pad=140)
    c.add(
        "preview/repaint.ts",
        "redraw();\n",
        "rotateCanvas(x);\ncropArea(x);\n",
        [1, 0],
        anchors={0: ["after", 2], 1: ["after", 1]},
    )
    yield c
    yield conflict("H11", "separate", a2, a3)
    c = Case("H12", b1, b2)
    c.add("work/clip.ts", None, "export function clip(img) { return cropArea(img); }\n", [0])
    c.add("work/spin.ts", None, "export function spin(img) { return rotateCanvas(img); }\n", [1])
    k = c.add("work/settings.ts", "let step = 1;\n", "let step = 4;\n", [0])
    c.choice("separate", {k: [0]}, asked=True)
    yield c
    c = Case("H13", a2, a3)
    for i in range(20):
        c.entry(i % 2, f"zones/z{i}/worker.ts", pad=48)
    c.add(
        "hooks/events.ts",
        "register();\n",
        "pingExpiry(x);\nreleaseSeat(y);\n",
        [0, 1],
        anchors={0: ["after", 1], 1: ["after", 2]},
    )
    yield c
    c = Case("H14", b1, b2)
    for i in range(8):
        c.entry(i % 2, f"w{i}/action.ts", pad=40)
    c.add(
        "tools/verify.ts",
        "test(ready);\n",
        "/* rotateCanvas is tested separately. */\nassert(cropArea(box));\n",
        [0],
        anchors={0: ["after", 2]},
    )
    yield c


def encode(data):
    return json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def main():
    CORPUS.mkdir(parents=True, exist_ok=True)
    manifest = {}
    for split, generate in [("dev", dev), ("holdout", holdout)]:
        inputs, truth, replies = {}, {}, {}
        for case in generate():
            frozen, oracle, reply = case.freeze()
            inputs[case.name] = frozen
            truth[case.name] = oracle
            if reply:
                replies[case.name] = reply
        manifest[split] = {
            "cases": len(inputs),
            "files": sum(len(c["stage"]["files"]) for c in inputs.values()),
        }
        for label, value in [("inputs", inputs), ("truth", truth), ("responses", replies)]:
            raw = encode(value)
            manifest[split][label] = hashlib.sha256(raw).hexdigest()
            path = CORPUS / (split + "-" + label + ".json.gz")
            if not path.exists():
                path.write_bytes(gzip.compress(raw, mtime=0))
            if gzip.decompress(path.read_bytes()) != raw:
                raise ValueError("Do not mutate a frozen cohort")
    dest = CORPUS / "freeze.json"
    if not dest.exists():
        dest.write_text(json.dumps(manifest, indent=2) + "\n")
    assert json.loads(dest.read_text()) == manifest
    for k, s in manifest.items():
        print(k, s["cases"], s["files"], s["inputs"][:12])


if __name__ == "__main__":
    main()
