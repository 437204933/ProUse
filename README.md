<p align="center"><img src="assets/ProUse.png" width="104" alt="ProUse"></p>

<h1 align="center">ProUse</h1>

<p align="center"><strong>先看功能变化，再核对关键代码。</strong></p>

<p align="center">
  <a href="https://github.com/437204933/ProUse/releases/tag/v0.5.1">下载 macOS 版</a> ·
  <a href="docs/prouse/UI_SPEC.md">界面导览</a> ·
  <a href="skills/prouse/SKILL.md">分组技能</a> ·
  <a href="docs/VERIFICATION.md">验证记录</a>
</p>

ProUse 帮你按需求审查一次代码改动。先用几句话了解这次改了什么，再从左侧选一个功能。中间看检查点和新旧对比，右侧只留下相关文件。读完一个勾一个，切换功能后照样知道还有哪些没看。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/prouse/ui/05-diff-dark.png">
  <img src="docs/prouse/ui/04-diff-light.png" alt="ProUse 的三栏界面，左侧选中搜索与结果浏览，中间对比两版代码，右侧按目录显示该功能的改动文件">
</picture>

## 先试一分钟

从 [0.5.1 发行页](https://github.com/437204933/ProUse/releases/tag/v0.5.1) 下载 Apple Silicon 版 ZIP，解压后打开 `ProUse.app`。应用采用本机临时签名，未经 Apple 公证。若系统拦截，核实来源后也可以[从源码构建](#构建与测试)。使用示例无需网络、账号或 Agent。

1. 选「试读示例」。商品搜索案例有 3 个功能点，每个只有一句话简介。点「开始阅读」。
2. 左边选「搜索与结果浏览」。右边会显示 6 个改动文件。点中间第一条检查点，文件树会缩小到搜索入口与历史记录两个文件，并定位到空输入的处理逻辑。
3. 在代码上按住 ⌘，将鼠标停在 `recent` 上预览定义，点击跳转，按 Esc 逐层返回。拖动新旧代码间的线可改变宽度，双击恢复等宽。
4. 在右侧勾选看完的文件。回到「全部文件」可以看到其他目录。按 ⌘⇧F 搜索 `workspaceOnly`，试着打开一个本次没有改动的文件。

## 打开你的项目

把 CR 链接或确定的比较版本交给能读取代码的 Agent。已安装[分组技能](skills/prouse/SKILL.md)时，在项目对话里发这句话，替换方括号里的内容即可。

> $prouse 把 [CR 链接或版本范围] 按需求整理成少量功能点，每项写一句话，细节放进检查点。在当前项目的 .prouse/ 生成草稿并打开预览。保留只看功能改动，等我自己开始阅读。

在 ProUse 按 ⌘O 选项目目录。只有一份有效草稿时会直接打开，多份时可选择。没有草稿时，先请 Agent 准备，再点刷新。旧阅读包也能直接打开，选择含 `manifest.json` 和 `blobs/` 的目录即可。需要全库搜索时，通过右上角「更多」里的「关联工作区」选择对应的本地项目。

**终端入口**　安装 `ProUse.app` 后，可从源码树根目录一次性链接 `tools/prouse`，确保 `~/.local/bin` 已加入 PATH。脚本会查找源码树的 `dist`、用户的「应用程序」和系统的「应用程序」。

```sh
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/tools/prouse" "$HOME/.local/bin/prouse"
```

发行页也附带同一份 `prouse` 脚本。使用下载版时把应用放进「应用程序」，把脚本放到 `~/.local/bin/prouse`，执行 `chmod +x "$HOME/.local/bin/prouse"`。两种安装方式任选其一。

在项目根目录或子目录中执行 `prouse`。也可以指定 `prouse /path/to/project` 或 `prouse /path/to/project/.prouse/草稿名`。命令负责打开已有草稿。生成草稿由对话里的 `$prouse` 完成。

### 工作区里保存了什么

`.prouse/<草稿名>/manifest.json` 记录功能、检查点、相对路径和内容指纹。生成时会核对工作区文件与指定版本，内容相同就直接引用。比如新增文件都已在磁盘上时，一份清单就够了。比较两个不同版本时，磁盘里没有的旧内容会合并去重，保存到同目录的 `basis.bin`。超过轻量格式限制时自动写完整包。

- 首次打开前请保留原工作区。路径内容变化且本机没有已核验副本时，应用会提示重新生成，避免误读其他版本。
- 首次打开成功后，应用在本机保存已核验的两侧内容。切换分支后可以从「最近阅读」继续，手动勾选仍保留。
- 不要只复制轻量清单。跨机器交付请用项目外的完整包。所有草稿都按源码的保密要求管理。生成器在 `.prouse/` 内添加局部忽略规则，不改根目录的 `.gitignore`。

## 只看功能改动

新草稿默认隐藏测试和纯文档，按钮上显示隐藏数量。再点一次即可恢复，开关按快照保存。若全是测试或文档，选择「查看全部」。

- 文件树、检查点、功能进度和批量勾选使用同一范围。只含测试或文档的功能会隐藏，共享文件在总数中只算一次。已关联的工作区仍可通过全库搜索查看原始源码。
- 例如同一组有 `button.ts`、`button.spec.ts` 和 `README.md`。只看功能改动时勾选整组，进度变为 1/1。如果后两个文件原来未读，恢复全部后进度就是 1/3。
- 规则按路径和文件名识别，包括常见的 `*.spec.ts(x)`、`*.test.js`、`*_test.go`、`test_*.py`、测试目录和 E2E 测试包，以及 Markdown、reStructuredText、AsciiDoc、README 等文档。测试目录中的辅助文件也会隐藏。`docs/` 下的源码、`api/spec/openapi.yaml` 这类接口定义、可能包含组件的 MDX 和用途不明的文本会保留。重命名时，任一侧可能是功能文件就保留整笔改动。
- 这是文件级筛选。混合文件仍显示完整差异，原有模块说明保持原文。确认、校验、查看候选和交给 Skill 补充都保留完整方案。调整归属或撤销涉及隐藏文件的操作时，先恢复全部文件。若误判，可随时关闭开关。

## 阅读和恢复

| 你想做什么 | 操作 |
|---|---|
| 快速看完方案 | 预览只列功能和简述。选择「开始阅读」或「按文件阅读」。 |
| 缩小范围 | 选功能看它的改动，选检查点看关联文件。点「概览」回到该功能，点「全部文件」查看项目。 |
| 找文件和代码 | ⌘F 按路径查找。⌘⇧F 搜索工作区，也能切换到旧版或新版的改动文件。回车打开首项。 |
| 跟踪实现 | ⌘ 悬停预览，⌘ 点击跳转。多个候选可选，找不到定义时退回文本搜索。Esc 或「返回」回到原处。 |
| 调整布局 | 左右侧栏与新旧代码分隔线均可拖动，双击各自复位。主题和字号在「更多」中调整。 |
| 记录进度 | 勾选文件或点「标为已读」。共享文件同步计数。左侧功能点只有在当前范围内的文件全部读完时才打勾，其余时候保持空框。打开、滚动和跳转都不自动标记。⌘Z 撤销。 |
| 调整分组 | 点「调整方案」。恢复显示全部文件后可移动、拆分、合并、共享或归入同一功能。编辑时可撤销和重做。 |
| 继续审查 | 从「最近阅读」重开。进度与只读副本在 `~/Library/Application Support/ProUse/`，调试版另用 `ProUse Dev`。 |

工作区搜索按单行文本匹配，默认忽略大小写，可用 Aa 切换。每次最多显示 300 个匹配行。搜索与定义预览读取不超过 8 MiB 的 UTF-8 文本。跳转优先解析所选侧的路径、常见导入和本地声明，动态绑定、复杂类型和部分项目别名可能需要手动搜索。未改动文件取自当前工作区，界面标出实际来源。修改磁盘目录后可点文件树顶部的刷新。

## 从旧版升级

0.3、0.4 和 0.5.0 的草稿、独立包和已读进度可继续使用。旧版细分方案超过 10 项时，预览和阅读页会按相邻标题与共享文件合并展示，保留原有归属、手工调整和已读标记。旧方案的概括可能不够准确，可在「调整方案」中指定同一主功能。

首次使用 ProUse 时，若本机没有新库，应用会读取 `~/Library/Application Support/Review Reader/` 的最近阅读列表。首次打开某份旧快照时，会在本机校验该快照并复制到独立的 ProUse 目录，保留已读状态、分组草案和进度。

请在升级前退出旧版。**保留旧版数据目录，直到需要的旧快照都在新版打开过。** 两个版本各自保存，后续改动不会互相同步。已有 ProUse 库时不会合并旧库。单个旧快照损坏只影响这一份，旧版索引损坏或存储路径含符号链接时应先恢复正常目录和索引。原有手工保存的旧路径仍指向旧版副本，继续修订时请从新版重新复制交接指令。

## 请 Agent 准备一次阅读

工程随附 [prouse 技能](skills/prouse/SKILL.md) 和 [数据约定](skills/prouse/references/contract.md)。在能访问目标的对话中，可以直接说

> 请按 `skills/prouse/SKILL.md` 执行。只读比较我指定的两个版本，结合本次需求按用户行为分组。打开可编辑草案，共享文件请分模块标注核查位置。

宿主已发现该技能时可用简写

> $prouse 把这次改动按输入校验和后台重试准备成草案。计时器在两处共享，测试放进各自功能。只打开预览。

若要补齐编辑后失效的提示，在「调整方案」点「请 Skill 补充」，复制指令回对话。应用自身不会召唤模型。宿主 Agent 负责在授权范围内获取两侧完整内容、读需求、核对事实、必要时问清分歧，并检查生成结果。无全局安装要求。由用户在应用确认最终结构。

### 直接使用本地版本

已有准确的比较版本和功能归属时，使用[轻量方案示例](skills/prouse/references/local.md)。例如一个功能的文件可以只列 `["src/search/", "src/shared/history.ts"]`。目录只展开本次比较的改动。Agent 不需要逐个暂存文件或填写哈希。请用本机可信项目的绝对路径设置 `WORKSPACE`，在项目外的私有目录 `STAGE` 中保存 `outline.json`。从本工程根目录执行以下命令。`BASE`、`HEAD_ID` 分别是已核实且本机已有的完整提交 ID。

```sh
OUTPUT="$WORKSPACE/.prouse/review-$(date +%Y%m%d-%H%M%S)"
python3 -B -s skills/prouse/scripts/workspace.py "$STAGE/outline.json" "$OUTPUT" --commits "$BASE" "$HEAD_ID" &&
  open -a "$PWD/dist/ProUse.app" "$OUTPUT"
```

比较已指定的本地修改时可用 `--worktree "$BASE"`，比较两个本机目录时可用 `--before-dir "$BEFORE_DIR"`。这两种方式需要在输入中列出完整的变更路径。命令输出的 `pendingGroups` 是引导仍待补充的组数，`transport` 标明工作区草稿或完整包。请先核对功能描述和检查点，再在应用中开始阅读。

### 完整暂存输入与辅助分组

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
"$PROUSE_ENV/bin/python3" -B -s -m unittest discover -s tests -v
```

## 工程资料

- [品牌与产品](docs/prouse/CONCEPT.md) · [设计规范](docs/prouse/DESIGN_SYSTEM.md) · [实际界面](docs/prouse/UI_SPEC.md)
- [产品需求](PRD.md) · [分组评测方法](ITERATION.md) · [测试结果和复测命令](docs/VERIFICATION.md)
- [上游复用](vendor/rscode-diff/README.md) 固定 RSCode 的 `native/crates/diff`，保留来源、校验摘要、测试适配、Apache 2.0 和 VS Code MIT 声明。实际调用见 [compare.rs](src/compare.rs)。双栏只读渲染、文件树、状态和导入均在本工程实现。没有修改原编辑器。
- [第三方声明](licenses/ThirdPartyNotices.txt)随应用分发。上游组件保留各自的版权与许可。仓库未为其他项目内容授予单独的开源许可。

## 使用边界

应用离线读取本地包和已关联工作区，不调用 Git、模型或代码托管平台，不执行被审查代码，不修改业务文件、发评论或合入。工作区索引从所选根目录向下读取 `.gitignore` 和 `.ignore`，忽略上级规则、符号链接、`.prouse`、常见依赖与缓存目录以及部分常见敏感文件名。比如 `.env.local`、`.netrc`、`.npmrc.backup`、`.ssh/` 和常见密钥会被排除，`.gitignore` 仍可作为普通项目配置处理。路径规则不能识别所有机密。只关联允许阅读的目录。深度超过 128 层的子目录不会收录。文本使用 UTF-8，二进制或不可解码内容展示摘要。极端输入触发简化对齐时保留原始行，可见提示以界面为准。语法着色与逐行比对不保证理解语言语义。私有副本含源文件原文，按源项目的保密要求管理。
