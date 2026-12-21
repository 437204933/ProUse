<p align="center"><img src="assets/ProUse.png" width="104" alt="ProUse"></p>

<h1 align="center">ProUse</h1>

<p align="center"><strong>See what changed by feature first, then verify the key lines of code.</strong></p>

<p align="center">
  <a href="README.md">中文</a> · <strong>English</strong>
</p>

<p align="center">
  <a href="https://github.com/LvEunjung/ProUse/releases/latest">Download for macOS</a> ·
  <a href="docs/prouse/UI_SPEC.md">UI Guide</a> ·
  <a href="skills/prouse/SKILL.md">Grouping Skill</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="docs/VERIFICATION.md">Verification</a>
</p>

ProUse is a read-only macOS code-review reader built with GPUI. Instead of dumping a flat list of changed files, it groups changes into concise feature summaries and checkpoints: pick a feature on the left, review the side-by-side diff with an overview minimap in the middle, and navigate a scoped directory tree on the right. You can also open any local folder directly or import workspaces from **Orca** and **Herdr** for offline TypeScript/Monorepo definition lookup and global search.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/prouse/ui/05-diff-dark.png">
  <img src="docs/prouse/ui/04-diff-light.png" alt="ProUse three-pane interface showing feature list, side-by-side diff, and scoped file tree">
</picture>

## Install with Your Agent (Copy & Paste)

Paste the prompt below into your Coding Agent (Codex, Claude Code, Gemini CLI, etc.) to install `ProUse.app`, the `prouse` CLI, and the `$prouse` skill:

```text
Please install ProUse and its Agent skill from https://github.com/LvEunjung/ProUse.
1. From the latest GitHub Release, download ProUse.app (move to /Applications) and the `prouse` CLI (put in ~/.local/bin/prouse and run chmod +x). If downloads are unavailable, clone the repo and build from source following README.en.md.
2. Install `skills/prouse` into my Agent skills directory. Verify `which prouse` and tell me how to run `$prouse`.
```

Once installed, paste this inside any repository chat to prepare a review draft:

```text
$prouse Organize [PR/CR link or commit range] into a few feature groups with a one-line summary each and detailed checkpoints. Save a draft under .prouse/ in this workspace and open the preview. Keep feature-only filtering enabled and let me start reading.
```

> On first launch, ProUse opens a bilingual (`中文 / EN`) onboarding guide with copy buttons for both prompts and a shortcut cheat-sheet. Reopen it anytime from Home, **More (`•••`)**, or `⌘⇧P`. The guide's `中文 / EN` switch also sets the language of the whole interface; change it later in **Settings** (`⌘,`).

## Try It in One Minute

Download the Apple Silicon DMG from [GitHub Releases](https://github.com/LvEunjung/ProUse/releases/latest), open it, drag `ProUse.app` onto Applications, and launch it from there (0.6.1 and earlier ship a ZIP: unzip, then move the app to Applications yourself). Builds are ad-hoc signed (not Apple-notarized); updates also verify an Ed25519-signed `SHA256SUMS` with a public key embedded in the app before checking the installer. If Gatekeeper blocks launch, you can inspect the source and [build locally](#build-and-test). The built-in example works completely offline with no account or agent required.

1. Click **Try Example** (`试读示例`). The sample search-and-favorites review contains 3 features with one-line summaries; click **Start Reading**.
2. Select a feature on the left to filter the right-hand file tree. Click the first checkpoint to narrow the tree further and jump straight to the relevant lines.
3. Click or double-click any symbol (e.g. `recent`) to select and highlight all matching occurrences across both panes. Hold `⌘` and hover to peek a definition; `⌘`-click to jump; press `Esc` or `⌘[` to go back.
4. Drag the split divider or the diff overview minimap to scan changes quickly. Check off files on the right—folders automatically collapse once every tracked file inside is marked read.

## Features & Keyboard Shortcuts

| Feature | Shortcut / Action |
|---|---|
| Word selection & highlight | Click or double-click a symbol to highlight matching occurrences across both panes without jumping |
| Definition peek & jump | `⌘` + hover to peek, `⌘` + click to jump (pure-Rust resolver for `tsconfig`/`jsconfig`, `paths`, `package.json` `exports`, monorepos, `export *`, `super.`/instance methods, and `.vue`/`.san`/`.svelte` `<script>`) |
| Copyable jump path | Path bar after jumping lets you select text or click Copy for `path:line` |
| Find in file | `⌘F` inside a code view (prefills selected word, `Aa` case sensitivity, `↑`/`↓`/`Enter`) |
| Global workspace search | `⌘⇧F` searches the workspace or snapshot source and opens the top hit on `Enter` (`⌃⌘F` stays reserved for macOS fullscreen) |
| Filter right-hand file tree | Click the tree filter icon (or press `⌘F` when focus is outside the code view) |
| Diff overview minimap | Vertical bar on the right edge of the diff showing deletions, additions, find hits, and selected word ticks; click or drag to scrub |
| Collapse sidebar / Zen mode | `⌘B` toggles the left feature list; `⌘⇧↩` enters Zen fullscreen diff (`Esc` exits) |
| Command palette | `⌘⇧P` to relaunch ProUse, open the workspace in Terminal, copy the `prouse` command, import from Orca / Herdr, open onboarding, or change theme/font size |
| Settings | `⌘,` (or Home, More (`•••`), `⌘⇧P`) opens sectioned settings: General (interface language 中文 / English), Appearance (theme and code font size), a keyboard shortcut reference, and Updates (click **Check for Updates** to look up the latest release; a new version downloads, installs, and takes effect after a restart) |
| Folder-only browse mode | Open any folder without drafts via `⌘O` or `prouse --workspace .` |
| Orca / Herdr import | Read-only scan of local Orca repos/worktrees and Herdr recent spaces / active terminals from Home, More (`•••`), or `⌘⇧P` |
| Auto-collapse read folders | Folders collapse automatically when all tracked files inside are read; shared files stay synced while feature checkboxes only tick at 100% |

## CLI & Lightweight Workspace Drafts

Link `tools/prouse` once after installing `ProUse.app` (with `~/.local/bin` on your `PATH`):

```sh
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/tools/prouse" "$HOME/.local/bin/prouse"
```

Run `prouse` from a project root or any subdirectory to discover `.prouse/` drafts automatically, or run `prouse --workspace .` (`--folder`) to browse any local folder read-only.

- `.prouse/<draft>/manifest.json` stores features, checkpoints, relative paths, and content fingerprints. Files already matching the workspace are referenced directly; missing base versions are packed into a single `basis.bin`.
- After first validation, ProUse caches verified read-only copies and reading progress in `~/Library/Application Support/ProUse/` so you can switch branches without losing your review state.
- A local ignore rule is written inside `.prouse/` without modifying the repository's root `.gitignore`.

## Feature-Only Filtering

New drafts hide tests and pure documentation files by default. Toggle the top bar filter anytime to include or exclude them; the tree, checkpoints, progress counters, and batch marking stay aligned while `⌘⇧F` continues to search the full workspace.

## Preparing Reviews with an Agent

The repository ships [skills/prouse/SKILL.md](skills/prouse/SKILL.md) and its [data contract](skills/prouse/references/contract.md). When you already have commits and a lightweight outline JSON, see [skills/prouse/references/local.md](skills/prouse/references/local.md):

```sh
OUTPUT="$WORKSPACE/.prouse/review-$(date +%Y%m%d-%H%M%S)"
python3 -B -s skills/prouse/scripts/workspace.py "$STAGE/outline.json" "$OUTPUT" --commits "$BASE" "$HEAD_ID" &&
  open -a "$PWD/dist/ProUse.app" "$OUTPUT"
```

## Build and Test

Requirements: macOS, full Xcode, Rust 1.92+, and Python 3.10+. No external AST crate is added, and builds support `--locked --offline`. Deployment target is macOS 13.0 (currently verified on macOS Apple Silicon).

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo fetch --locked --target "$host"
cargo test --workspace --locked --offline
python3 -B tools/bundle.py
codesign --verify --deep --strict "dist/ProUse.app"
open "dist/ProUse.app"
```

Build the drag-to-install disk image for a release (Finder lays out the window, so the first run asks to let your terminal control Finder):

```sh
python3 -B tools/dmg.py   # dist/ProUse-<version>-macOS-<arch>.dmg
```

Run native dual-viewport UI frame checks:

```sh
python3 tools/test_frames.py
READER_TEST_NARROW=1 python3 tools/test_frames.py
swift tools/verify_frames.swift
```

## Documentation & Contributing

- [Concept](docs/prouse/CONCEPT.md) · [Design System](docs/prouse/DESIGN_SYSTEM.md) · [UI Guide](docs/prouse/UI_SPEC.md)
- [PRD](PRD.md) · [Evaluation](ITERATION.md) · [Verification Log](docs/VERIFICATION.md)
- Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
- [Upstream diff engine](vendor/rscode-diff/README.md) pins RSCode's `native/crates/diff` (Apache 2.0 / VS Code MIT); integration lives in [src/compare.rs](src/compare.rs).
- [Third-party notices](licenses/ThirdPartyNotices.txt) ship inside the app bundle. ProUse itself is licensed under the [MIT License](LICENSE); upstream components (including `vendor/rscode-diff`) retain their own licenses.

## Security & Scope Boundaries

ProUse reads local review packages, bound workspaces, and (only when requested) local Orca / Herdr workspace lists in read-only mode. It never calls LLMs or hosting APIs, never executes reviewed code, uses the network only for the update check and install you start yourself in Settings › Updates (it reads the GitHub release page and installer, sends no local data, and replaces only the app itself), and never modifies your repositories or Orca / Herdr state. Workspace indexing reads `.gitignore` / `.ignore` strictly downward from the chosen root and skips symlinks, `.prouse`, common dependency/cache directories, and common sensitive filenames (e.g., `.env.local`, `.netrc`, `.ssh/`, key backups).
