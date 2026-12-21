<p align="center"><img src="assets/ProUse.png" width="104" alt="ProUse"></p>

<h1 align="center">ProUse</h1>

<p align="center"><strong>先看功能变化，再核对关键代码。</strong></p>

<p align="center">
  <strong>中文</strong> · <a href="README.en.md">English</a>
</p>

<p align="center">
  <a href="https://github.com/LvEunjung/ProUse/releases/latest">下载 macOS 版</a> ·
  <a href="docs/prouse/UI_SPEC.md">界面导览</a> ·
  <a href="skills/prouse/SKILL.md">分组技能</a> ·
  <a href="CONTRIBUTING.md">参与贡献</a> ·
  <a href="docs/VERIFICATION.md">验证记录</a>
</p>

ProUse 是一款面向 macOS 的只读代码评审阅读器。它先把一次改动整理成少量功能点与检查点，让你从业务行为进入代码：左侧选功能，中间看双栏 Diff 与缩略图，右侧只展示相关文件树。也支持直接打开任意本地文件夹，或从 Orca / Herdr 导入工作区，享受跨文件 TS/Monorepo 定义跳转与全库搜索。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/prouse/ui/05-diff-dark.png">
  <img src="docs/prouse/ui/04-diff-light.png" alt="ProUse 三栏阅读界面：左侧功能点、中间双栏代码对比、右侧目录文件树">
</picture>

## 一键让 Agent 帮你安装

把下面这段话直接复制发给你的 Coding Agent（如 Codex、Claude Code、Gemini CLI 等），它会自动帮你安装 `ProUse.app`、`prouse` 命令行和 `$prouse` 技能：

```text
请帮我安装 ProUse 和对应的 Agent 技能（仓库：https://github.com/LvEunjung/ProUse）。
1. 查看最新 GitHub Release，下载适用于 Apple Silicon 的 ProUse.app（放入 /Applications）和 prouse 命令（放入 ~/.local/bin/prouse 并 chmod +x）；若无法下载，则在本地克隆仓库并按 README 构建。
2. 将仓库中的 skills/prouse 目录安装到我的 Agent Skills 目录，完成后验证 `which prouse` 并告诉我如何使用 `$prouse`。
```

装好之后，在任意代码仓库的 Agent 对话里复制下面这句话就能开始一次评审：

```text
$prouse 把 [CR 链接或版本范围] 按需求整理成少量功能点，每项写一句话，细节放进检查点。在当前项目的 .prouse/ 生成草稿并打开预览。保留只看功能改动，等我自己开始阅读。
```

> 应用首次启动时会打开中英双语的「新手引导」（支持随时在首页、「更多」或 `⌘⇧P` 中重开），内含上述 Prompt 的一键复制按钮和快捷键速查。引导右上角的 `中文 / EN` 同时切换整个界面的语言，之后可随时在「设置」（`⌘,`）中更改。

## 先试一分钟

从 [GitHub Releases](https://github.com/LvEunjung/ProUse/releases/latest) 下载 Apple Silicon 版 DMG，打开后把 `ProUse.app` 拖到「应用程序」再启动（0.6.1 及更早版本为 ZIP，解压后同样移入「应用程序」）。应用采用本机临时签名，未经 Apple 公证；设置里的更新还会用内置 Ed25519 公钥验证已签名的 `SHA256SUMS`，再校验安装包。若系统拦截，核实来源后也可以[从源码构建](#构建与测试)。内置示例无需网络、账号或 Agent。

1. 在首页点「试读示例」。商品搜索案例包含 3 个功能点，每个只有一句话简介，点击「开始阅读」。
2. 左侧选「搜索与结果浏览」，右侧会列出 6 个改动文件。点中间第一条检查点，文件树会缩小到搜索入口与历史记录两个文件，并定位到对应逻辑。
3. 单击或双击变量（如 `recent`）会选中并高亮同屏出现位置；按住 `⌘` 悬停预览定义，`⌘` 点击跳转，`Esc` 或 `⌘[` 逐层返回。
4. 拖动中间分隔线或右侧 Diff 缩略图快速浏览改动；在右侧勾选已读文件，文件夹内全部文件读完后会自动折叠。

## 核心功能与快捷键

| 功能 | 操作 / 快捷键 |
|---|---|
| 选中高亮 | 单击 / 双击变量，高亮双栏内所有同名出现（不误跳） |
| 定义预览与跳转 | `⌘` + 悬停预览、`⌘` + 点击跳转（纯 Rust 解析 `tsconfig`/`jsconfig`、`paths`、`package.json` `exports`、Monorepo、`export *`、`super.`/实例方法与 `.vue`/`.san`/`.svelte` `<script>`） |
| 跳转路径复制 | 顶部路径栏支持选中和一键复制 `path:line` |
| 文件内查找 | `⌘F`（代码视图激活时，默认带入当前选中词，支持 `Aa` 大小写与 `↑/↓/Enter`） |
| 全局代码搜索 | `⌘⇧F`（搜索工作区与快照源码，回车打开首项；`⌃⌘F` 留给 macOS 全屏） |
| 筛选右侧文件树 | 树顶 `🔍` 按钮（焦点在树搜索框时也支持 `⌘F`） |
| Diff 缩略图 | 双栏右侧竖条总览删改与高亮命中，支持点击和拖动定位 |
| 收起功能点 / 禅模式 | `⌘B` 收起左侧功能点；`⌘⇧↩` 进入全屏看 Diff 禅模式（`Esc` 退出） |
| 命令面板 | `⌘⇧P`（重开 ProUse、在终端打开工作区、复制 `prouse` 命令、导入 Orca / Herdr、新手引导、切换主题字号等） |
| 设置 | `⌘,`（或首页、「更多」、`⌘⇧P`）打开分区设置：通用（界面语言 中文 / English）、外观（主题与代码字号）、快捷键速查、更新（点击「检查更新」查询最新版本，有新版本时可下载并安装，重启后生效） |
| 文件夹直开模式 | `⌘O` 选无草稿文件夹直接浏览，或终端执行 `prouse --workspace .` |
| 从 Orca / Herdr 导入 | 首页「从 Orca / Herdr 导入」、「更多」或 `⌘⇧P` 只读扫描本机 Orca 仓库/Worktree 与 Herdr 最近工作区/活跃终端 |
| 已读自动折叠 | 某个文件夹内全部追踪文件标为已读后自动收起；共享文件同步计数，左侧功能点仅在全部读完时打勾 |

## 终端入口与工作区轻量草稿

安装 `ProUse.app` 后，可一次性链接 `tools/prouse`（确保 `~/.local/bin` 在 `PATH` 中）：

```sh
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/tools/prouse" "$HOME/.local/bin/prouse"
```

在项目根目录或子目录运行 `prouse` 会自动向上查找 `.prouse/` 草稿；运行 `prouse --workspace .`（或 `--folder`）可直接以只读文件夹模式浏览任意代码库。

- `.prouse/<草稿名>/manifest.json` 只记录功能、检查点、相对路径与指纹；工作区中已有的文件直接复用，缺失的旧版本才写入同目录 `basis.bin`。
- 首次打开校验通过后，本机 `~/Library/Application Support/ProUse/` 会保存只读副本与阅读进度，后续即使切换分支也能从「最近阅读」继续。
- 生成器只在 `.prouse/` 内添加局部忽略规则，不修改项目根目录的 `.gitignore`。

## 只看功能改动

新草稿默认隐藏测试与纯文档文件，点击顶栏「只看功能改动」可随时切换。文件树、检查点、进度和批量勾选使用同一范围；已关联工作区仍可通过 `⌘⇧F` 搜索完整源码。

## 请 Agent 准备一次阅读

仓库随附 [prouse 技能](skills/prouse/SKILL.md) 与 [数据约定](skills/prouse/references/contract.md)。常用触发方式：

> `$prouse` 把这次改动按输入校验和后台重试准备成草案。计时器在两处共享，测试放进各自功能。只打开预览。

若已有准确的本地提交与功能归属，可使用[轻量方案示例](skills/prouse/references/local.md)：

```sh
OUTPUT="$WORKSPACE/.prouse/review-$(date +%Y%m%d-%H%M%S)"
python3 -B -s skills/prouse/scripts/workspace.py "$STAGE/outline.json" "$OUTPUT" --commits "$BASE" "$HEAD_ID" &&
  open -a "$PWD/dist/ProUse.app" "$OUTPUT"
```

完整暂存输入与可选分组助手的详细用法见 [skills/prouse/SKILL.md](skills/prouse/SKILL.md)。

## 构建与测试

构建需要 macOS、完整 Xcode、Rust 1.92+ 与 Python 3.10+。应用零新增外部 AST 依赖，支持 `--locked --offline` 离线构建，部署目标为 macOS 13.0（当前在 macOS Apple Silicon 验证）。

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo fetch --locked --target "$host"
cargo test --workspace --locked --offline
python3 -B tools/bundle.py
codesign --verify --deep --strict "dist/ProUse.app"
open "dist/ProUse.app"
```

发行用的拖拽安装镜像（窗口由「访达」排版，首次运行需允许终端控制访达）：

```sh
python3 -B tools/dmg.py   # dist/ProUse-<版本>-macOS-<架构>.dmg
```

原生双尺寸界面回归测试（需先运行一次 `cargo fetch`）：

```sh
python3 tools/test_frames.py
READER_TEST_NARROW=1 python3 tools/test_frames.py
swift tools/verify_frames.swift
```

## 工程资料与贡献

- [品牌与产品](docs/prouse/CONCEPT.md) · [设计规范](docs/prouse/DESIGN_SYSTEM.md) · [界面导览](docs/prouse/UI_SPEC.md)
- [产品需求](PRD.md) · [分组评测方法](ITERATION.md) · [验证记录](docs/VERIFICATION.md)
- 欢迎通过 Issue 和 Pull Request 参与改进，请先阅读 [CONTRIBUTING.md](CONTRIBUTING.md)。
- [上游复用](vendor/rscode-diff/README.md) 固定 RSCode 的 `native/crates/diff`（Apache 2.0 / VS Code MIT），调用见 [src/compare.rs](src/compare.rs)。
- [第三方声明](licenses/ThirdPartyNotices.txt) 随应用分发。ProUse 本体采用 [MIT 许可证](LICENSE)，上游组件（含 `vendor/rscode-diff`）保留各自的版权与许可。

## 安全与使用边界

应用离线只读本地阅读包、已关联工作区，以及用户主动点击时的 Orca / Herdr 工作区列表；不调用模型或代码托管平台，不执行被审查代码，唯一的联网行为是「设置 › 更新」中由你点击触发的检查更新与下载安装（只访问 GitHub 的发布页与安装包，不发送本机数据，只替换应用自身），不修改业务仓库、Orca / Herdr 状态、发评论或合入。工作区索引仅从所选根目录向下读取 `.gitignore` 与 `.ignore`，跳过符号链接、`.prouse`、常见依赖目录和常见敏感文件名（如 `.env.local`、`.netrc`、`.ssh/`、密钥备份等）。
