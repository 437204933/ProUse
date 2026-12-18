# RSCode 原生差异计算

来自 [rokartur/rscode](https://github.com/rokartur/rscode/tree/82da3a6008760d042aa9ba2dda101b3d1e4ab4ce/native/crates/diff)，提交 `82da3a6008760d042aa9ba2dda101b3d1e4ab4ce`。原作者 Artur Rok。保留 Apache-2.0 的 LICENSE.txt 和 NOTICE.txt，包括派生部分的 Microsoft MIT 归属。上游文件摘要见 UPSTREAM.sha256。

- 直接使用上游 Cargo.toml、src/lib.rs、computer、algorithms、heuristics、sequences、moved_lines、lcs_diff、string_diff。工作区在根 Cargo.toml 提供版次、许可证、lints 和 serde_json。
- 仅修改了 src/tests.rs 的外部测试装载方式，具体差异在 test-adaptation.patch。上游要求 VS Code 源码夹具及 package.expected.json 的三项测试改为手动启用，外部夹具未随库或应用分发。[复测说明](../../docs/VERIFICATION.md)说明如何在独立目录复测。其余上游单测可以随 `cargo test --workspace` 运行。
- ProUse 的 src/compare.rs 使用 `diff::compute_diff` 的行范围、行内变化和原文列坐标生成同一个双栏行表。空侧处理、极长行比较键、UTF-8 字节位置和换行提示由本项目实现。阅读视图使用 GPUI 的虚拟列表。工作台原有编辑器、命令注册、仓库读取及多文件容器没有引入。
