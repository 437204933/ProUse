# ProUse 0.5.1 验证说明

本版在 Apple Silicon、macOS 26.3、Rust 1.92.0 上实测。原生窗口、升级和性能测试使用合成数据。仓库只保留复测脚本、合成输入及结果摘要。业务阅读包、本机历史记录和模型审查原文均留在本机。

## 应用

| 场景 | 结果 |
|---|---|
| Rust 工作区 | 91 项常规测试通过，另有 3 项依赖外部夹具的上游测试单独通过 |
| 代码检查 | 应用包 rustfmt 检查通过，Clippy 启用 QA 和所有目标，警告按错误处理 |
| 分组和阅读包 | 165 项 Python 测试通过，另测合成包的内容与计划交接 |
| 原生界面 | 1366 × 768 和 920 × 600 各完成 194 次点击与 47 帧检查。另验 4 段可见文字及连续 4 级目录间距 |
| 功能范围 | 混合包从 7 个文件筛为 3 个，完整草案仍包含 7 个文件、3 个模块。另测整包隐藏、恢复、撤销、搜索、定位、切换和重启 |
| 升级 | 欢迎页重开、移除与清理、旧版已读、坏文件隔离、可重试复制、悬空链接与新旧目录隔离 |
| 独立启动 | 通过 Launch Services 在临时 HOME 启动临时签名的发行包，验证示例、项目目录、终端子目录、混合包、旧版进度和单个清单，均正常退出 |
| 离线重启 | 禁止联网，重开时同时禁止访问原始输入目录，仍能通过本地副本读取 |

### 轻量草稿

- 固定提交、工作树、两目录都使用临时合成输入。验证新增、删除、纯移动、改名后修改、空文件、二进制、目录与普通文件互换以及磁盘内容与指定版本不一致的情形。
- 首次打开核对路径和内容指纹。已测工作区变更、链接、大小写冲突、补充数据损坏、清单展开上限、旧版完整包回退和同一快照的进度复用。补充方案逐条核实原定位与核查理由。修复缓存缺失项时，拒绝替换符号链接。
- 单文件演示中，纯新增只写 679 字节的 `manifest.json`。修改已有文件时，921 字节清单和 26 字节旧内容能还原双栏对比。两次生成后合成仓库的 `git status --porcelain` 均为空。首次导入之前替换磁盘内容，脚本和应用导入器都会拒绝。
- 在合成 Git 历史中逐个提交 20 种受限路径。命中规则的改动都在批量取 Git 对象和打开工作区文件前停止。应用索引和路径直读也覆盖了隐藏密钥名与常见备份名，普通 `cache.key.ts` 仍可读取。这些规则只覆盖列出的名称。
- 另外在两种格式中让两个功能共享同一个二进制或空文件。没有行号的摘要问题保持待补充。伪造行号或直接清除标记时，两种格式都会拒绝交付。
- 打开项目目录时自动发现草稿。显式选择清单时优先打开该文件。首次导入后即使工作区变化，也能使用本机核实过的副本。同一草稿重复导入时，进度内容没有变化就不替换已有进度文件。

### 阅读和导航回归

- 商品搜索示例有 11 个文件、4 个底层行为、3 个功能点和 6 个检查点。默认隐藏 1 个测试。第一项功能在树中展示 6 个文件，第一条检查点缩小到 2 个。关闭检查点恢复 6 个文件。路径查找与仅未读筛选分别验证。
- 两个功能点各有两个文件，并共享一个计时器。勾选计时器后，右侧文件打勾，左侧两个功能点均为 1/2 并保留空框。读完第一个功能时，仅第一个打勾。两种窗口都验证了实际渲染的标记。另测筛选、撤销、重新打开和空集合。
- 原生渲染检查覆盖目录折叠与刷新、深层缩进、浅色与暗色、左右侧栏与对比分隔线拖动、双击复位、悬停、双侧跳转和逐层返回。搜索命中未改动文件后，已读计数保持不变。
- 工作区只枚举选中根目录内的文件。校验父级忽略规则不起作用，项目内分层规则与否定规则生效，符号链接、敏感文件和被替换成链接的目录不会被读取。原生发布验收覆盖打开应用包内的嵌套示例目录。
- 历史方案展示不超过 10 个功能点，保持文件覆盖与归属顺序。检查过期候选、无效检查点、连续移除、撤销、损坏文件、元数据大小限制和写入失败后的原进度。
- 在本机的一次合成性能测试中，导入 300 个文件至可操作的预览耗时 66.8 ms。切换 100 次，中位 15.5 ms，P95 为 16.7 ms。定位到一万行文件末段耗时 22.9 ms。结果随硬件、缓存和并行负载变化。

### 复测

先按[项目说明](../README.md)准备依赖和分组环境。以下命令在项目根目录运行。GUI 测试需要可用的 macOS 图形会话。执行启动测试前请退出已打开的 ProUse 正式版。

```sh
cargo fmt --package prouse --check
cargo clippy --locked --offline --package prouse --all-targets --features qa --no-deps -- -D warnings
cargo test --workspace --locked --offline
.build/prouse-python/bin/python3 -B -s -m unittest discover -s tests
python3 -B tests/check_handoff.py
python3 -B tools/test_frames.py --build
.build/frame-test/capture --verify --frames
READER_TEST_NARROW=1 .build/frame-test/capture --verify --frames
swift tools/verify_frames.swift
python3 -B tools/verify_native.py --offline
python3 -B tools/check_draft.py --build --offline --isolate .build/packages/scope
python3 -B tools/check_draft.py --offline --isolate .build/packages/scope-empty
python3 -B tools/bundle.py
swiftc tools/verify_launch.swift -o .build/verify-launch
.build/verify-launch --bundled --directory
.build/verify-launch --workspace
.build/verify-launch --workspace --cli
.build/verify-launch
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

## 工作区交付耗时

在同一台机器用 300 个改动文件、600 份不同内容共 1,258,526 字节，轮换六种运行次序，正反交错，每种 12 次。列出中位数，单位为毫秒。每一列都从相同起点开始计时。发布前两版都复核字节，最后一列在此基础上再各自调用一次 `check`。

| 本机路径 | 0.4 到发布 | 0.5 到发布 | 0.4 含复查 | 0.5 含复查 |
|---|---:|---:|---:|---:|
| 本地内容，旧版已在内存、新版读两个目录 | 133.767 | 58.504 | 163.077 | 83.651 |
| 同一进程，含 Git 批量取数 | 228.430 | 124.536 | 257.746 | 149.569 |
| 命令行，含 Git 取数和解释器启动 | 257.506 | 167.569 | 320.365 | 229.362 |

旧版没有一体化 Git 命令。对照组用相同的批量取数逻辑在宿主中导出，暂存后调用原版打包器。新版直接生成路径草稿。每次都在计时之外复查展开后的完整清单、方案、快照和所有字节是否一致，并核对 Git 状态。所有输出都通过。

| 每份草稿 | 0.4 完整包 | 0.5 本机路径 |
|---|---:|---:|
| 文件数 | 601 | 2 |
| 清单字节 | 160,735 | 91,573 |
| 草稿目录总字节 | 1,419,261 | 719,189 |

0.4 没有一体化 Git 取数入口。两组 Git 对照都采用本版的批量导出步骤，其中包含核对工作区内容的开销。0.4 一侧由进程内的模拟宿主暂存，再调用原打包器。实际宿主的导出和暂存方式可能不同。

本次本地目录交付含复查减少约 48.7%，Git 命令行交付含复查减少约 28.4%。计时场景的 300 个小文本文件均为修改，磁盘全部命中目标版本。结果取自合成输入和本机热缓存，不包含远程取数、模型判断、用户答复、应用首开校验和渲染。对比时已有完整归属和描述，不能根据这组数据估算整个 CR 的等待时间。

另将工作区中的 150 个文件或全部 300 个文件替换为与对比双方均不同的内容，仍指定原来的两个提交。工作区中的目标版本从全部命中降为一半、再降为零，补充内容相应从 627,616 增为 1,096,486 和 1,258,526 字节。三种情况都能恢复同一份清单和全部 600 份原文，原生导入通过。该覆盖检查未计时。

从包含 `v0.4.0` 标签的源码仓库运行以下命令。需要 macOS 自带 Git 和 Python，全部历史与内容均在临时目录合成。

```sh
base=$(mktemp -d)
git archive v0.4.0 skills/prouse | tar -x -C "$base"
.build/prouse-python/bin/python3 -B bench/local_delivery.py --baseline "$base/skills/prouse" --repetitions 12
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

### 0.3 与 0.4 的同批对照

使用两个版本各自的解析器，两边在 22 个冻结开发样例上各运行 440 次，均无失败。文件覆盖均为 252/252，归属宏 F1 均为 100%，5 个必须提问的样例都提问了。进程内中位耗时从 2.1541 ms 到 2.1987 ms。本轮目标是减少首屏功能项并保留归属，未观察到提速。

### 0.4 与 0.5 的同批对照

22 个冻结开发样例，两版各运行 440 次，均无失败。覆盖 252/252，有归属真值的 20 例宏 F1 均为 100%，5 个必须提问的样例都提问了。进程内中位耗时为 2.2537 → 2.1774 ms。另做三批每版各 88 次冷启动，小样例的新版与旧版的中位耗时差分别为 +1.82、+1.67、+1.34 ms。本轮工作区打包有改善，自动分组速度没有稳定改善。

**适用范围**　自动检查点只命中了登记的 239 个位置中的 80 个。文件归属正确无法保证问题完整、摘要准确或代码语义已核实。早期留出集已用于历史回归，表中的历史成绩不代表 0.5 在新项目上的准确率。真实审查仍要核实功能描述和检查点。新一轮调参应另备未见过的样例。

### 复跑当前策略

```sh
cargo build --locked --offline --release --example verify_packages
out=$(mktemp -d .build/pair-XXXXXX)
.build/prouse-python/bin/python3 -B -s bench/run.py "$out/dev" --split dev
```

默认对同一版本做两臂复跑。比较两个版本时，用 `--baseline` 和 `--baseline-python` 指定基线技能目录及其匹配的解释器。旧版归档及评审明细留在本机，仓库包含[固定语料](../bench/corpus)和[评测协议](../ITERATION.md)。

## 独立复核和分发边界

- 0.5.1 的功能点标记单独使用 `agy` 的 Gemini Helium XHigh 复核。此前同一模型已复核 0.5.0 的轻量工作区草稿和本机导入。已修复计时边界不一致、检查点补充漏检、显式选中清单被覆盖和展开体积预检不足。工作区初建与补充阶段都检查共享文件的独立定位。
- NVIDIA SkillEvaluator 1.5.0 的静态质量为 **93.8 / 100，A**。Tier 1 的 13 项校验通过，共 16 条非阻断发现，其中 4 条为中等，涉及调用本地 Git、工具权限声明、文档引用层级和脚本调用说明。Git 使用固定程序及独立参数，不经 shell。未验证可选 Semgrep、Tier 2、Tier 3 或平台发布资格。分数仅反映技能静态质量。
- 部署目标为 macOS 13.0。正式 ZIP 为 arm64 临时签名构建，未使用 Developer ID 签名或 Apple 公证，未在 Intel Mac 及 macOS 13 实机验证。
- 0.5.1 通过 Launch Services 做正式应用启动测试。未在锁屏期间执行前台访达双击或截取用户的实际阅读画面。

[返回项目](../README.md) · [应用界面](prouse/UI_SPEC.md) · [上游来源和许可](../vendor/rscode-diff/README.md)
