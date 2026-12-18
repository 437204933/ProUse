# ProUse 0.3.0 验证说明

本版在 Apple Silicon、macOS 26.3、Rust 1.92.0 上实测。原生窗口、升级和性能测试使用合成数据。仓库只保留复测脚本、合成输入及结果摘要。业务阅读包、本机历史记录和模型审查原文均留在本机。

## 应用

| 场景 | 结果 |
|---|---|
| Rust 工作区 | 44 项常规测试通过，另有 3 项依赖外部夹具的上游测试单独通过 |
| 代码检查 | 应用包 rustfmt 检查通过，Clippy 启用 QA 和所有目标，警告按错误处理 |
| 分组和阅读包 | 103 项 Python 测试通过 |
| 原生界面 | 1366 × 768 和 920 × 600 各完成 133 次点击与 30 帧检查 |
| 功能范围 | 混合包从 7 个文件筛为 3 个，完整草案仍包含 7 个文件、3 个模块。另测整包隐藏、恢复、撤销、搜索、定位、切换和重启 |
| 升级 | 欢迎页重开、移除与清理、旧版已读、坏文件隔离、可重试复制、悬空链接与新旧目录隔离 |
| 独立启动 | 通过 Launch Services 在临时 HOME 启动临时签名的发行包，验证示例、混合包、旧版进度和正常退出 |
| 离线重启 | 禁止联网，重开时同时禁止访问原始输入目录，仍能通过本地副本读取 |

### 复测

先按[项目说明](../README.md)准备依赖和分组环境。以下命令在项目根目录运行。GUI 测试需要可用的 macOS 图形会话。执行启动测试前请退出已打开的 ProUse 正式版。

```sh
cargo fmt --package prouse --check
cargo clippy --locked --offline --all-targets --features qa --no-deps -- -D warnings
python3 -B tools/test_frames.py --build
.build/frame-test/capture --verify --frames
READER_TEST_NARROW=1 .build/frame-test/capture --verify --frames
python3 -B tools/verify_native.py --offline
python3 -B tools/check_draft.py --build --offline --isolate .build/packages/scope
python3 -B tools/check_draft.py --offline --isolate .build/packages/scope-empty
python3 -B tools/bundle.py
swiftc tools/verify_launch.swift -o .build/verify-launch
.build/verify-launch --bundled --directory
.build/verify-launch --scope --directory
.build/verify-launch --scope --directory --legacy
```

帧测试只修改 `.build/frame-test` 下的私有 GPUI 副本。截图从该程序的 Metal 渲染帧读取。发布脚本单独构建普通目标，不启用 `qa`。正式包仅含可执行文件、图标、固定示例和依赖声明等应用资源。

### 可选的 3 项上游测试

准备一个独立目录。把 [RSCode 的 package.expected.json](https://github.com/rokartur/rscode/blob/82da3a6008760d042aa9ba2dda101b3d1e4ab4ce/native/crates/diff/package.expected.json) 放到该目录根部，将 [VS Code 1.151.0 的 fixtures](https://github.com/microsoft/vscode/tree/1.151.0/src/vs/editor/test/node/diffing/fixtures) 放在相同的相对路径 `src/vs/editor/test/node/diffing/fixtures` 下。外部夹具不随包分发。

```sh
export VSCODE_SRC="$PWD/.build/upstream/test-data"
runner=$(cargo test --locked --offline -p diff --lib --no-run --message-format=json |
  python3 -c 'import sys,json; print(next(v["executable"] for v in map(json.loads,sys.stdin) if v.get("executable") and v["target"]["name"]=="diff"))')
(cd "$VSCODE_SRC" && "$runner" --ignored --test-threads=1)
```

## 分组效果

早期 V0 与改名前冻结的最佳策略使用同一批合成输入、相同答复与相同计时边界。下表的中位数从输入就绪算到有效预览包，计时进程已启动。它不包含取数、交互等待、模型推理或界面渲染。

| 指标 | 开发集 22 例，V0 → 最佳版 | 留出集 14 例，V0 → 最佳版 |
|---|---:|---:|
| 唯一文件覆盖 | 252/252 → 252/252 | 195/195 → 195/195 |
| 归属宏 F1 | 98.123% → 100% | 97.397% → 98.901% |
| 共享识别 F1，排除手工指定 | 54.545% → 100% | 66.667% → 88.889% |
| 应提问且提问 | 5/5 → 5/5 | 3/3 → 3/3 |
| 进程内中位耗时 | 2.8462 → 2.1689 ms | 2.7263 → 2.1167 ms |
| 独立命令中位耗时 | 41.8289 → 42.2565 ms | 44.8907 → 44.5370 ms |

更名为 `prouse` 后，使用各自匹配的本地解析器，针对开发集重新配对。原版和新版各运行 440 次，均无失败，归属宏 F1 同为 100%。首次对照中位耗时为 2.1516 和 2.1839 ms，再测为 2.1380 和 2.1152 ms。两次波动方向不同，未观察到稳定的速度变化。

**解读限制**　文件归属正确不代表每个核查点都有定位。开发集登记的 239 个位置中命中 79 个。早期留出集还有一处多分配，且已用于历史回归。若进一步调整算法，应准备新的独立留出集。真实输入上的效果取决于需求描述、明确归属和人工复核。

### 复跑当前策略

```sh
cargo build --locked --offline --release --example verify_packages
out=$(mktemp -d .build/pair-XXXXXX)
.build/prouse-python/bin/python3 -B -s bench/run.py "$out/dev" --split dev
```

默认对同一版本做两臂复跑。比较两个版本时，用 `--baseline` 和 `--baseline-python` 指定基线技能目录及其匹配的解释器。旧版归档及评审明细留在本机，仓库包含[固定语料](../bench/corpus)和[评测协议](../ITERATION.md)。

## 独立复核和分发边界

- 分组技能的更名回归通过 `agy` 的 Gemini Helium XHigh 独立复核。依旧保留人工确认和手动补充定位。
- NVIDIA SkillEvaluator 静态质量为 **95.2 / 100，A**。Tier 1 的 13 项校验通过，报告另有 11 条建议。未执行更高层级认证。评分反映技能的静态质量，实际分组表现见上表。
- 应用部署目标为 macOS 13.0。正式 ZIP 为 arm64 临时签名构建。没有 Developer ID 签名或 Apple 公证，未在 Intel Mac 及 macOS 13 实机验证。
- 原版曾通过访达双击启动验证。ProUse 0.3.0 的启动复测使用 Launch Services。锁屏时未对用户的真实阅读窗口做画面检查。

[返回项目](../README.md) · [应用界面](prouse/UI_SPEC.md) · [上游来源和许可](../vendor/rscode-diff/README.md)
