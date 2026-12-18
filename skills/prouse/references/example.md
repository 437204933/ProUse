# 离线例子

本例只涉及一个可见结果。设置 `STAGE` 为新建私有目录，`OUTPUT` 为其旁边尚不存在的输出路径。在暂存目录中准备三个文件。

`old.txt` 的全文如下。

```ts
export const renderEmpty = value => value;
```

`new.txt` 的全文如下。

```ts
export const renderEmpty = value => value ?? "—";
```

`stage.json` 使用真实证据字段，不包含最终文件 ID。

```json
{
  "title": "空值显示",
  "sourceLabel": "离线示例",
  "beforeLabel": "例子 v1",
  "afterLabel": "例子 v2",
  "files": [{"key":"view","oldPath":"ui/view.ts","newPath":"ui/view.ts","before":"old.txt","after":"new.txt"}],
  "context": {
    "sources": [{"id":"brief","label":"显示约定","status":"已核对","locator":"空值"}],
    "goals": [{
      "id":"empty","title":"空值提示","when":"值为空","result":"显示占位文字并保留数字零",
      "excludes":"保存流程","terms":["renderEmpty"],"impact":"visual",
      "risk":"仅影响显示，零值不应被隐藏。","sourceIds":["brief"]
    }]
  }
}
```

执行 `"$READER_ENV/bin/python3" -B -s scripts/group.py "$STAGE/stage.json" "$OUTPUT"`，再执行 `python3 -B scripts/pack.py check "$OUTPUT"`。预期结果是一个文件、一个低重要性模块，定位到新侧第 1 行。对照表达式确认零值没有被替换。要测不拆分，在顶层添加 `"decision":{"mode":"flat"}`，换一个新输出目录。
