# 参与贡献 / Contributing to ProUse

感谢你对 ProUse 的关注！欢迎提交 Bug 反馈、交互建议和 Pull Request。
Thanks for contributing to ProUse! Bug reports, UX ideas, and pull requests are welcome.

## 设计与安全底线 / Core Invariants

1. **只读边界 / Read-only by design**：应用不修改用户仓库、阅读包、Orca 或 Herdr 的任何状态；不调用外部模型或代码托管 API；不执行被审查代码。唯一的联网行为是「设置 › 更新」里由用户点击触发的检查与下载安装（只访问 GitHub 的发布页与安装包，不发送本机数据，只替换应用自身）。
2. **内存安全 / Memory safety**：`src/main.rs` 启用 `#![forbid(unsafe_code)]`，请勿引入 `unsafe`。
3. **离线可复现构建 / Offline reproducible builds**：尽量保持零新增重型依赖，改动后需通过 `cargo test --offline --locked`。新增依赖前请先在 Issue 或 PR 中说明理由与许可。
4. **隐私与脱敏 / No private data**：测试、示例、截图和文档中严禁出现真实仓库路径、内部域名、令牌或公司项目名。

## 本地验证 / Local Verification

提交 PR 前请确认以下命令通过：

```sh
# 1. 单元测试（离线锁定依赖）
cargo test --workspace --locked --offline

# 2. 原生界面回归（标准 1366×768 与窄屏 920×600）
python3 tools/test_frames.py
READER_TEST_NARROW=1 python3 tools/test_frames.py
swift tools/verify_frames.swift

# 3. 打包与签名检查
python3 -B tools/bundle.py
codesign --verify --deep --strict "dist/ProUse.app"
file dist/ProUse.app/Contents/MacOS/prouse
# 4. 为发布包生成 Ed25519 签名的校验清单（私钥放在仓库外）
# 首次使用可执行：openssl genpkey -algorithm ED25519 -out ~/.config/prouse/update-signing-key.pem && chmod 600 ~/.config/prouse/update-signing-key.pem
tools/sign_update.sh dist
```

如改动了 `skills/prouse/`，请同时跑 Python 单元测试：

```sh
python3 -B -s -m unittest discover -s tests -v
```

> 说明：不要并行执行两次 `tools/test_frames.py`（它们共用 `.build/frame-test` 临时目录）。

## 提交 PR 规范 / Pull Request Guidelines

- 保持改动聚焦，一次 PR 解决一个明确问题。
- 涉及 UI 变化时，请附上 `1366×768` 与/或 `920×600` 的实际渲染截图（`.build/frames/` 产物）。
- 涉及快捷键变更时，保留 `⌃⌘F` 给 macOS 系统全屏，全局代码搜索固定为 `⌘⇧F`。
- 涉及双语文档或新手引导文案时，请同步更新中英文两侧内容。
- 合入 `main` 时会自动运行 [release.yml](.github/workflows/release.yml)：只要 `Cargo.toml`（与 `Cargo.lock`）里的版本号尚无对应 GitHub Release（`vX.Y.Z`），就会在 Apple Silicon Runner 上跑测试、构建 `DMG` / `ZIP`、使用 Repository Secret `PROUSE_UPDATE_SIGNING_KEY` 签名 `SHA256SUMS` 并自动发版；未升版本的文档/测试 PR 会自动跳过。
