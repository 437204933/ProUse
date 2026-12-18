# 输入与修订格式

## 暂存目录

`STAGE` 是 Agent 在源项目之外新建的私有目录。按字节保存本次改动所需的完整文件，每个版本各用一个内部路径。不要把用户提供的路径直接当成本地写入路径。输入为 UTF-8 JSON，不允许绝对路径、空路径段、反斜线、冒号、控制字符、上级路径、符号链接和可执行字段。文件名大小写原样保留。校验器不会执行包中的文本。

- 头部是 `title, sourceLabel, beforeLabel, afterLabel, files`。两端标签使用无歧义的版本标识。需要区分项目时在标签中包含稳定的项目标识。不要写入登录参数和令牌。
- 每个文件有唯一临时 `key`。字符限字母、数字、点、下划线、短横线，最长 128 字节。另有 `oldPath, newPath` 表示仓库相对路径，`before, after` 表示暂存目录内文件名。新增省略旧侧两个字段，删除省略新侧，重命名两侧路径不同。空文件放真实的零字节文件，不能省略。
- 文本按 UTF-8 计算原始行号。如果任一侧为二进制或无法解码，整个文件在 App 中仅显示元数据，保留双方原始内容。允许使用可读侧理解归属，但两侧都禁止设置行号。
- 来源对象为 `id, label, status, locator`。用简短章节标识或相对位置，状态注明已核对、仅据代码推断或不可访问。不要存完整需求。

## 辅助分块

提供 `context.sources` 和 `context.goals`。每个行为有独立的 `id, title, when, result, excludes, terms, impact, risk, sourceIds`。可附 `rule` 记录需要核对的项目约定。`terms` 是源码中用于区分行为的完整标识符数组，避免通用动词和目录当标签。`impact` 可选 `critical, data, behavior, visual`，分别对应关键路径、持久数据、局部行为、外观。原因写在 `risk`，不得按文件数量推断。

涉及整批目标的明确验收口径可放 `context.claims`，每项为 `{"sourceId":"brief","relation":"separate"}` 或 `combine`。多个来源冲突时脚本先返回问题。即使已逐文件指定归属，来源冲突或合并依据与手工归属矛盾时，仍需明确 mode。收到过回答但本次没有提问时，先核对当前决定，脚本会拒绝多余的 --answer。只有部分目标的阅读范围重合时，按 `overlapSets` 和涉及文件在对话里列出各组。`combine` 始终表示整批合并，用户只希望合并其中几项时，由 Agent 根据明确回答直接准备方案。`absentGoals` 表示缺乏独立证据的目标，需要继续核对范围。

可选 `decision` 只记录用户真实决定。示例为 `{"mode":"separate","placements":{"timer":["check","retry"]}}`。模式为 `separate`、`combine` 或 `flat`。明确指定的文件归属优先于推断。若用户想把一项再拆开，先根据回答细化目标再运行。组合方式复杂时用直接打包。仅按文件看时可提供空的目标数组与 `{"mode":"flat"}`，应用保留唯一文件列表及确认权。

增量回复 `answer.json` 的结构与 `decision` 相同。相同文件已有明确归属时不得静默覆盖。只在用户明确要求用全新决定取代全部旧选择时，回复里额外加 `"replace":true` 并写全新的决定。指定新的分组方式时必须包含 `mode: separate` 和所有曾手工指定的文件、待决文件的最终归属。若已有任何冲突尚未解决，不接受替换。新回复选择 `combine` 或 `flat` 时不得同时附加手工归属。没有答案就不调用回复命令。

## 直接打包

用 `plan` 代替 `context`。首次修订为 1。输入中的 `fileIds`、核查点 `fileId` 和 `sharedReasons` 的键使用临时文件键，打包时统一转换。

```json
{
  "revision": 1,
  "sources": [{"id":"brief","label":"显示约定","status":"已核对","locator":"空值"}],
  "openQuestions": [],
  "modules": [{
    "id":"empty","title":"空值提示","purpose":"空内容显示占位文字。",
    "scope":"包含显示逻辑，排除保存流程。","importance":"low","reason":"影响空值显示，不改动原值。",
    "fileIds":["view"],"sourceIds":["brief"],"sharedReasons":{},
    "focus":[{"id":"q1","fileId":"view","question":"空内容是否显示占位文字？",
              "rationale":"仍须区分空值与零。","side":"after","line":1,"symbol":"renderEmpty"}]
  }]
}
```

同一文件在多组出现时，在每个模块的 `sharedReasons` 中提供不同的阅读理由。核查点不确定时省略 `side, line, symbol` 并在所属模块标记 `pending: true`。可用 `preferFlat: true` 和空模块表示用户明确选择不拆分。只有应用可确认草案。

## 阅读包 v1 与再次补充

包只需 `manifest.json` 和 `blobs/<小写 SHA-256>`。清单包括 `schemaVersion: 1`、头部、`snapshotId`、文件记录与 `plan`。文件记录有 `id, oldPath, newPath, beforeRef, afterRef, kind`，缺失侧为 null。内容引用是小写 SHA-256，类型为 added、deleted、modified 或 renamed。相同内容只存一份。

文件 ID 等于 `f-` 加有序数组 `[oldPath,newPath,kind,beforeRef,afterRef]` 的摘要。快照 ID 等于 `s-` 加 `[beforeLabel,afterLabel,sortedFileIds]` 的摘要。两者均先编码为无额外空白的 UTF-8 JSON 再算 SHA-256。使用脚本计算，模型不手算。

用户明确请求补充时，读取应用给出的 `draft.json` 以及同目录内容。以其 `plan` 为基础在另一个私有目录准备新的方案 JSON。沿用真实文件 ID，不再用临时键。填入当前修订为 `parentRevision`，将 `revision` 加一。保留已有顺序、归属、名称、重要性、用户问题与填写好的依据。只在空缺或待补充位置添加证据，不得改写用户已有的非空内容。校验共享理由时使用 Unicode NFKC 和大小写折叠，仅比较文字及数字。只有标点的理由视为空缺，改空格、全角和标点不能使两份理由变得不同。对这样的空缺或重复，只有已经待补充的模块可以保留原文、向末尾追加本模块独有的阅读依据。仅含标点的目的、范围或影响也只能在待补充模块原文之后继续补全。其余非空共享理由由用户在应用「归属」中编辑。不得直接改应用目录。

新问题要有独立的内容、真实定位和理由。仅二进制或两侧均无文本行的文件可新增只关联文件的摘要问题，必须提供依据，保留原有待补充标记并省略行号、侧和符号。不得新增待补充状态。仅在有实质补充且解决已有问题时清除标记，修改空白、标点和重复问题均不算补充。清除最后一个标记之前须通过完整包校验，若仍有文件未归类，请在应用中补齐后再更新。

运行 `pack.py revise` 会复核引用、修订和内容。原本未完成的草案可继续补充。用 `pack.py check "$CANDIDATE" --draft` 校验此类候选的基础结构和内容，不能据此声称已完整覆盖。正常首份分组与完整候选均须通过不带 `--draft` 的严格校验。
