<p align="center"><img src="assets/ProUse.png" width="104" alt="ProUse"></p>

<h1 align="center">ProUse</h1>

<p align="center"><strong>先把改动理成章，再一页一页读完。</strong></p>

<p align="center">
  <a href="https://github.com/437204933/ProUse/releases/tag/v0.3.0">下载 macOS 版</a> ·
  <a href="docs/prouse/UI_SPEC.md">界面导览</a> ·
  <a href="skills/prouse/SKILL.md">分组技能</a> ·
  <a href="docs/VERIFICATION.md">验证记录</a>
</p>

ProUse 是一款按功能阅读代码改动的 macOS 应用。先在草案里整理文件归属，再读模块目的和核查点。选中一个文件，左边看旧版，右边看新版，滚到末尾就停在这个文件。随时退出，下次继续。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/prouse/ui/05-diff-dark.png">
  <img src="docs/prouse/ui/04-diff-light.png" alt="ProUse 中的输入校验模块，正在对照计时器的取消逻辑">
</picture>

## 开始阅读

从 [GitHub Releases](https://github.com/437204933/ProUse/releases/tag/v0.3.0) 下载 Apple Silicon 版 ZIP，解压后双击 `ProUse.app`。发行包采用本机临时签名，未经 Apple 公证。若系统拦截，可在核实来源后按下方步骤从源码构建。阅读本地包无需登录或运行 Agent。

- 想先看看效果，点「试读示例」。例子包含输入校验、后台重试和两处共用的计时器。预览应显示 3 个唯一文件、4 次引用、1 个共享文件。
- 已有阅读包，点「打开草案」或按 ⌘O，选包含 `manifest.json` 和 `blobs/` 的**整个目录**。在桌面等受系统保护的位置，只选清单有可能读不到同级文件。
- 如果阅读包中有测试或文档，默认开启「只看功能改动」。再点一次可恢复全部文件。要调整分组，可点左下角的「显示全部文件以编辑」。
- 预览里勾选文件可移动、增加共享、拆分或移除归属。勾选多个模块可合并。到「待归类」找回缺失文件。编辑错误可撤销和重做。未完整覆盖时不能确认分组，提示待补充不影响阅读。
- 选择「确认并开始阅读」或「不拆分，按文件看」。不拆分也保留草案。确认后可再调整，取消会回到此前的方案。导入候选需自行比对、采用和确认，过期候选只能查看。

从源码构建后，也可以用命令打开示例。

```sh
open -a "$PWD/dist/ProUse.app" "$PWD/examples/packages/demo"
```

## 只看功能改动

草案、按模块阅读、按文件阅读共用右上角的「只看功能改动」。按钮下方显示隐藏数量，开关按快照保存。没有命中的快照沿用原界面。整份改动都是测试或文档时，点「查看全部」可读原文件。

- 开启后，文件列表、核查点、覆盖数、共享数、进度和批量勾选都按功能文件计算。测试或文档独占的模块会隐藏。共享文件只计一次。单击「整组已读」不会改动任何隐藏文件的状态。
- 例如同一组有 `button.ts`、`button.spec.ts` 和 `README.md`。只看功能时勾选整组，进度变为 1/1。如果后两个文件原来未读，恢复全部后进度就是 1/3。
- 规则按路径和文件名识别，包括常见的 `*.spec.ts(x)`、`*.test.js`、`*_test.go`、`test_*.py`、测试目录和 E2E 测试包，以及 Markdown、reStructuredText、AsciiDoc、README 等文档。测试目录中的辅助文件也会隐藏。`docs/` 下的源码、`api/spec/openapi.yaml` 这类接口定义、可能包含组件的 MDX 和用途不明的文本会保留。重命名时，任一侧可能是功能文件就保留整笔改动。
- 这是文件级筛选。混合文件仍显示完整差异，原有模块说明保持原文。确认、校验、查看候选和交给 Skill 补充都保留完整方案。调整归属或撤销涉及隐藏文件的操作时，先恢复全部文件。若误判，可随时关闭开关。

## 阅读和恢复

1. 模块名打开概览，展开箭头只展开目录。核查点可直接定位。上一处、下一处、滚动和翻页都停在当前文件。拖动左栏边界可改变宽度。长行用横向滚动或行首、行尾控件。
2. 共享文件在各模块中分别保存定位和阅读位置。勾一次就会同步全部引用。模块半选时点击会全选，全选时点击会取消全选。搜索、重要性和「仅未读」只改变导航列表。批量操作仍涵盖当前阅读范围内的整组文件。操作前可看影响，操作后能撤销。
3. ⌘F 搜索，方向键在树中移动，回车打开，树上空格勾选，Esc 返回概览，⌘Z 撤销。用「显示」切换配色和代码字号。仅打开文件或滚到底不会产生已读记录。
4. 退出后在「最近阅读」重开。进度和副本保存在 `~/Library/Application Support/ProUse/`。只移除记录可保留副本，另选清理会移除该快照的本机进度和副本，原阅读包不变。独立快照独立计数。调试构建使用 `ProUse Dev`。

## 从旧版升级

首次使用 ProUse 时，若本机没有新库，应用会读取 `~/Library/Application Support/Review Reader/` 的最近阅读列表。首次打开某份旧快照时，会在本机校验该快照并复制到独立的 ProUse 目录，保留已读状态、分组草案和进度。

请在升级前退出旧版。**保留旧版数据目录，直到需要的旧快照都在新版打开过。** 两个版本各自保存，后续改动不会互相同步。已有 ProUse 库时不会合并旧库。单个旧快照损坏只影响这一份，旧版索引损坏或存储路径含符号链接时应先恢复正常目录和索引。原有手工保存的旧路径仍指向旧版副本，继续修订时请从新版重新复制交接指令。

## 请 Agent 准备一次阅读

工程随附 [prouse 技能](skills/prouse/SKILL.md) 和 [数据约定](skills/prouse/references/contract.md)。在能访问目标的对话中，可以直接说

> 请按 `skills/prouse/SKILL.md` 执行。只读比较我指定的两个版本，结合本次需求按用户行为分组。打开可编辑草案，共享文件请分模块标注核查位置。

宿主已发现该技能时可用简写

> $prouse 把这次改动按输入校验和后台重试准备成草案。计时器在两处共享，测试放进各自功能。只打开预览。

若要补齐编辑后失效的提示，在预览点「请 Skill 补充」，复制指令回对话。应用自身不会召唤模型。宿主 Agent 负责在授权范围内获取两侧完整内容、读需求、核对事实、必要时问清分歧，并检查生成结果。无全局安装要求。由用户在应用确认最终结构。

直接打包和校验只需 Python 3.10+ 标准库。辅助分组使用工程私有的 CPython 环境和本地 JS/TS 解析器。可按下方构建说明准备环境。应用本身不加载这些组件。请在源项目外创建本人独占的私有目录（权限 `0700`），读写期间保持目录和内容稳定，不使用符号链接。输出指向尚不存在的新目录。输入清单、答复与修订计划建议用 `stage.json`、`answer.json` 和 `plan.json` 等普通文件名，避免以 `~` 开头、包含冒号、反斜线或控制字符。先设置 `STAGE` 和 `OUTPUT`，分别指向暂存目录和新包目标路径。

```sh
export PROUSE_ENV="$PWD/.build/prouse-python"
"$PROUSE_ENV/bin/python3" -B -s skills/prouse/scripts/group.py "$STAGE/stage.json" "$OUTPUT" &&
  python3 -B skills/prouse/scripts/pack.py check "$OUTPUT" &&
  open -a "$PWD/dist/ProUse.app" "$OUTPUT"
```

需要复核本地交接时，执行 `python3 -I -B tools/verify_handoff.py "$STAGE/stage.json" "$OUTPUT"`。它只输出汇总计数。它会核对每个文件的旧新字节及标识。若 Agent 提供完整方案，还会检查每个模块和定位是否原样保留。

仅当分组退出 2 且输出 `published: false` 和问题时，先读问题，等决定明确后再传 `--answer answer.json`。文件路径必须相对 `stage.json` 所在目录，不能使用绝对路径。只有参数用法提示时先修正命令。若宿主已逐项确定完整 `plan`，可用 `pack.py build` 直接打包。仅有截断补丁时应先补全内容。输入损坏、候选落后或同一快照有新编辑时，保留旧副本并另存重试。

补充已编辑的分组时，`pack.py revise` 的第二个输入是**完整计划**。从应用草案的 `plan` 复制全部字段，填入当前 `parentRevision`，将 `revision` 加一，仅补充缺项。保留手工选择、原文与顺序。未完成候选可用 `pack.py check "$CANDIDATE" --draft` 检查。只在不加 `--draft` 也通过后声明完整校验成功。

## 构建与测试

构建需要 macOS、完整 Xcode、Rust 1.92 及以上版本和 Python 3.10 及以上版本。发行包的部署目标为 macOS 13.0。本次在 macOS 26.3 的 Apple Silicon 机器验证，未在 macOS 13 或 Intel Mac 实测。锁定的依赖包括 GPUI 0.2.2 和 gpui-component 0.5.1。

### 原生应用

重建前退出正在使用的同名应用。从项目根目录运行以下命令。首次获取依赖需要网络，后面的离线命令复用同一份 Cargo 缓存。

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo fetch --locked --target "$host"
cargo test --workspace --locked --offline
python3 -B tools/bundle.py
codesign --verify --deep --strict "dist/ProUse.app"
open "dist/ProUse.app"
```

### 可选的分组环境

分组助手会在新建的私有环境中编译随附的解析器。已有环境不会被覆盖。更新解析器后请选择新的空路径。

```sh
mkdir -p .build
export PROUSE_ENV="$PWD/.build/prouse-python"
host=$(rustc -vV | sed -n 's/^host: //p')
cargo fetch --locked --target "$host" --manifest-path skills/prouse/scripts/syntax/Cargo.toml
sh skills/prouse/scripts/build_syntax.sh "$PROUSE_ENV"
"$PROUSE_ENV/bin/python3" -B -s tests/test_strategy.py -v
```

## 工程资料

- [品牌与产品](docs/prouse/CONCEPT.md) · [设计规范](docs/prouse/DESIGN_SYSTEM.md) · [实际界面](docs/prouse/UI_SPEC.md)
- [产品需求](PRD.md) · [分组评测方法](ITERATION.md) · [测试结果和复测命令](docs/VERIFICATION.md)
- [上游复用](vendor/rscode-diff/README.md) 固定 RSCode 的 `native/crates/diff`，保留来源、校验摘要、测试适配、Apache 2.0 和 VS Code MIT 声明。实际调用见 [compare.rs](src/compare.rs)。双栏只读渲染、文件树、状态和导入均在本工程实现。没有修改原编辑器。
- [第三方声明](licenses/ThirdPartyNotices.txt)随应用分发。上游组件保留各自的版权与许可。仓库未为其他项目内容授予单独的开源许可。

## 使用边界

应用只消费本地包。没有平台、Git、模型、代码写回、评论或合入入口。文本使用 UTF-8，二进制或不可解码内容展示摘要。极端输入触发简化对齐时保留原始行，可见提示以界面为准。语法着色与逐行比对不保证理解语言语义。私有副本含源文件原文，按源项目的保密要求管理。
