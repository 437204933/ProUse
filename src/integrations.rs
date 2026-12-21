//! Read-only discovery of local workspaces registered in Orca and Herdr.
//! Never mutates external app state or executes shell commands.
use crate::{i18n::tr, trf};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VIEW_BYTES: u64 = 1024 * 1024;
const CLI_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceApp {
    Orca,
    Herdr,
}

impl SourceApp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Orca => "Orca",
            Self::Herdr => "Herdr",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalWorkspace {
    pub source: SourceApp,
    pub name: String,
    pub path: PathBuf,
    pub detail: String,
    pub has_drafts: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Discovery {
    pub workspaces: Vec<ExternalWorkspace>,
    pub notes: Vec<String>,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn find_bin(name: &str, fallbacks: &[PathBuf]) -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    fallbacks.iter().find(|p| p.is_file()).cloned()
}

fn orca_binary() -> Option<PathBuf> {
    let mut fallbacks = vec![
        PathBuf::from("/usr/local/bin/orca"),
        PathBuf::from("/opt/homebrew/bin/orca"),
        PathBuf::from("/Applications/Orca.app/Contents/Resources/bin/orca"),
    ];
    if let Some(home) = home_dir() {
        fallbacks.push(home.join("Applications/Orca.app/Contents/Resources/bin/orca"));
    }
    find_bin("orca", &fallbacks)
}

fn herdr_binary(name: &str) -> Option<PathBuf> {
    let mut fallbacks = vec![
        PathBuf::from(format!("/opt/homebrew/bin/{name}")),
        PathBuf::from(format!("/usr/local/bin/{name}")),
    ];
    if let Some(home) = home_dir() {
        fallbacks.insert(0, home.join(".local/bin").join(name));
    }
    find_bin(name, &fallbacks)
}

fn run_readonly(bin: &Path, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动：{} ({e})", bin.display()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取输出".to_string())?;
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take(MAX_OUTPUT_BYTES + 1).read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err("读取超时".into());
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(format!("等待退出失败：{e}"));
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| "读取输出线程异常".to_string())?;
    if !status.success() {
        return Err("命令未返回有效列表".into());
    }
    if bytes.len() as u64 > MAX_OUTPUT_BYTES {
        return Err("输出过大，已跳过".into());
    }
    Ok(bytes)
}

fn read_regular_json(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.is_symlink() || !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc_o_nofollow())
        .open(path)
        .ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= max_bytes).then_some(buf)
}

#[cfg(target_os = "macos")]
fn libc_o_nofollow() -> i32 {
    0x0000_0100 // O_NOFOLLOW on Darwin
}

#[cfg(not(target_os = "macos"))]
fn libc_o_nofollow() -> i32 {
    0
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn clean_branch(raw: &str) -> String {
    let s = raw.trim();
    s.strip_prefix("refs/heads/").unwrap_or(s).to_string()
}

fn clean_where(raw: &str) -> String {
    raw.split(" / ").next().unwrap_or(raw).trim().to_string()
}

#[derive(Deserialize)]
struct OrcaEnvelope<T> {
    ok: Option<bool>,
    result: Option<T>,
}

#[derive(Deserialize)]
struct OrcaRepos {
    #[serde(default)]
    repos: Vec<OrcaRepo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrcaRepo {
    path: Option<String>,
    display_name: Option<String>,
    kind: Option<String>,
}

#[derive(Deserialize)]
struct OrcaWorktrees {
    #[serde(default)]
    worktrees: Vec<OrcaWorktree>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrcaWorktree {
    path: Option<String>,
    display_name: Option<String>,
    branch: Option<String>,
    is_bare: Option<bool>,
    is_archived: Option<bool>,
    is_main_worktree: Option<bool>,
}

#[derive(Deserialize)]
struct HerdrView {
    #[serde(default)]
    recent: Vec<HerdrRecent>,
}

#[derive(Deserialize)]
struct HerdrRecent {
    name: Option<String>,
    folder: Option<String>,
}

#[derive(Deserialize)]
struct HcList {
    #[serde(default)]
    terminals: Vec<HcTerminal>,
}

#[derive(Deserialize)]
struct HcTerminal {
    cwd: Option<String>,
    #[serde(rename = "where")]
    location: Option<String>,
}

#[derive(Deserialize)]
struct HerdrWorkspaceEnvelope {
    workspaces: Option<Vec<HerdrWorkspaceItem>>,
    result: Option<HerdrWorkspaceResult>,
}

#[derive(Deserialize)]
struct HerdrWorkspaceResult {
    #[serde(default)]
    workspaces: Vec<HerdrWorkspaceItem>,
}

#[derive(Deserialize)]
struct HerdrWorkspaceItem {
    name: Option<String>,
    label: Option<String>,
    path: Option<String>,
    folder: Option<String>,
    cwd: Option<String>,
    root: Option<String>,
}

fn push_candidate(
    out: &mut Vec<ExternalWorkspace>,
    seen: &mut HashSet<PathBuf>,
    source: SourceApp,
    name: String,
    raw_path: &str,
    detail: String,
    home: Option<&Path>,
    check_fs: bool,
) {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() || path == Path::new("/") {
        return;
    }
    if let Some(h) = home {
        if path == h {
            return;
        }
        if check_fs
            && let (Ok(pc), Ok(hc)) = (fs::canonicalize(&path), fs::canonicalize(h))
            && pc == hc
        {
            return;
        }
    }
    if check_fs && !path.is_dir() {
        return;
    }
    let key = if check_fs {
        fs::canonicalize(&path).unwrap_or_else(|_| path.clone())
    } else {
        path.clone()
    };
    if !seen.insert(key) {
        return;
    }
    let display = if name.trim().is_empty() {
        dir_name(&path)
    } else {
        name.trim().to_string()
    };
    let has_drafts = check_fs && path.join(".prouse").is_dir();
    out.push(ExternalWorkspace {
        source,
        name: display,
        path,
        detail,
        has_drafts,
    });
}

fn parse_orca_worktrees_into(
    bytes: &[u8],
    out: &mut Vec<ExternalWorkspace>,
    seen: &mut HashSet<PathBuf>,
    home: Option<&Path>,
    check_fs: bool,
) -> bool {
    let Ok(env) = serde_json::from_slice::<OrcaEnvelope<OrcaWorktrees>>(bytes) else {
        return false;
    };
    if env.ok == Some(false) {
        return false;
    }
    let Some(res) = env.result else {
        return false;
    };
    for wt in res.worktrees {
        if wt.is_bare.unwrap_or(false) || wt.is_archived.unwrap_or(false) {
            continue;
        }
        let Some(raw_path) = wt.path.as_deref() else {
            continue;
        };
        let branch = wt
            .branch
            .as_deref()
            .map(clean_branch)
            .filter(|s| !s.is_empty());
        let detail = match (wt.is_main_worktree.unwrap_or(false), branch) {
            (true, Some(b)) => trf!("主工作树 · {b}", "Main worktree · {b}"),
            (false, Some(b)) => format!("Worktree · {b}"),
            (true, None) => tr("主工作树", "Main worktree").into(),
            (false, None) => "Worktree".into(),
        };
        let name = wt.display_name.unwrap_or_default();
        push_candidate(out, seen, SourceApp::Orca, name, raw_path, detail, home, check_fs);
    }
    true
}

fn parse_orca_repos_into(
    bytes: &[u8],
    out: &mut Vec<ExternalWorkspace>,
    seen: &mut HashSet<PathBuf>,
    home: Option<&Path>,
    check_fs: bool,
) -> bool {
    let Ok(env) = serde_json::from_slice::<OrcaEnvelope<OrcaRepos>>(bytes) else {
        return false;
    };
    if env.ok == Some(false) {
        return false;
    }
    let Some(res) = env.result else {
        return false;
    };
    for repo in res.repos {
        let Some(raw_path) = repo.path.as_deref() else {
            continue;
        };
        let detail = match repo.kind.as_deref() {
            Some(k) if !k.trim().is_empty() => trf!("仓库 · {k}", "Repo · {k}"),
            _ => tr("仓库", "Repo").into(),
        };
        push_candidate(
            out,
            seen,
            SourceApp::Orca,
            repo.display_name.unwrap_or_default(),
            raw_path,
            detail,
            home,
            check_fs,
        );
    }
    true
}

fn parse_herdr_view_into(
    bytes: &[u8],
    out: &mut Vec<ExternalWorkspace>,
    seen: &mut HashSet<PathBuf>,
    home: Option<&Path>,
    check_fs: bool,
) -> bool {
    let Ok(view) = serde_json::from_slice::<HerdrView>(bytes) else {
        return false;
    };
    for item in view.recent {
        let Some(raw_path) = item.folder.as_deref() else {
            continue;
        };
        push_candidate(
            out,
            seen,
            SourceApp::Herdr,
            item.name.unwrap_or_default(),
            raw_path,
            tr("最近工作区", "Recent space").into(),
            home,
            check_fs,
        );
    }
    true
}

fn parse_hc_terminals_into(
    bytes: &[u8],
    out: &mut Vec<ExternalWorkspace>,
    seen: &mut HashSet<PathBuf>,
    home: Option<&Path>,
    check_fs: bool,
) -> bool {
    let Ok(list) = serde_json::from_slice::<HcList>(bytes) else {
        return false;
    };
    for term in list.terminals {
        let Some(raw_path) = term.cwd.as_deref() else {
            continue;
        };
        let label = term
            .location
            .as_deref()
            .map(clean_where)
            .filter(|s| !s.is_empty() && s != "~")
            .unwrap_or_default();
        push_candidate(
            out,
            seen,
            SourceApp::Herdr,
            label,
            raw_path,
            "活跃终端目录".into(),
            home,
            check_fs,
        );
    }
    true
}

fn parse_herdr_workspaces_into(
    bytes: &[u8],
    out: &mut Vec<ExternalWorkspace>,
    seen: &mut HashSet<PathBuf>,
    home: Option<&Path>,
    check_fs: bool,
) -> bool {
    let Ok(env) = serde_json::from_slice::<HerdrWorkspaceEnvelope>(bytes) else {
        return false;
    };
    let items = env
        .workspaces
        .or_else(|| env.result.map(|r| r.workspaces))
        .unwrap_or_default();
    if items.is_empty() {
        return false;
    }
    for ws in items {
        let Some(raw_path) = ws
            .path
            .as_deref()
            .or(ws.folder.as_deref())
            .or(ws.cwd.as_deref())
            .or(ws.root.as_deref())
        else {
            continue;
        };
        let name = ws.name.or(ws.label).unwrap_or_default();
        push_candidate(
            out,
            seen,
            SourceApp::Herdr,
            name,
            raw_path,
            "Herdr 工作区".into(),
            home,
            check_fs,
        );
    }
    true
}

/// Discover local workspaces from Orca and Herdr without modifying their state.
pub fn discover_all() -> Discovery {
    let mut discovery = Discovery::default();
    let mut seen = HashSet::new();
    let home = home_dir();

    // Orca: prefer worktrees (richer branch metadata), then fall back to repos.
    if let Some(bin) = orca_binary() {
        let before = discovery.workspaces.len();
        let wt_ok = run_readonly(&bin, &["worktree", "list", "--json"], CLI_TIMEOUT)
            .ok()
            .is_some_and(|b| {
                parse_orca_worktrees_into(
                    &b,
                    &mut discovery.workspaces,
                    &mut seen,
                    home.as_deref(),
                    true,
                )
            });
        let repo_ok = run_readonly(&bin, &["repo", "list", "--json"], CLI_TIMEOUT)
            .ok()
            .is_some_and(|b| {
                parse_orca_repos_into(
                    &b,
                    &mut discovery.workspaces,
                    &mut seen,
                    home.as_deref(),
                    true,
                )
            });
        if !wt_ok && !repo_ok {
            discovery
                .notes
                .push("已找到 Orca，但未读取到列表（请确认 Orca 正在运行）".into());
        } else if discovery.workspaces.len() == before {
            discovery.notes.push("Orca 中暂无可用的本地工作区".into());
        }
    } else {
        discovery.notes.push("未检测到 Orca CLI".into());
    }

    // Herdr: read recent spaces from view.json, active terminals from hc, and server workspaces if running.
    let before_herdr = discovery.workspaces.len();
    let mut herdr_seen_source = false;
    if let Some(h) = &home {
        let view_path = h.join(".config/herdr-app/view.json");
        if let Some(bytes) = read_regular_json(&view_path, MAX_VIEW_BYTES)
            && parse_herdr_view_into(
                &bytes,
                &mut discovery.workspaces,
                &mut seen,
                Some(h.as_path()),
                true,
            )
        {
            herdr_seen_source = true;
        }
    }
    if let Some(hc) = herdr_binary("hc")
        && let Ok(bytes) = run_readonly(&hc, &["ls", "--json"], CLI_TIMEOUT)
        && parse_hc_terminals_into(
            &bytes,
            &mut discovery.workspaces,
            &mut seen,
            home.as_deref(),
            true,
        )
    {
        herdr_seen_source = true;
    }
    if let Some(herdr) = herdr_binary("herdr")
        && let Ok(bytes) = run_readonly(&herdr, &["workspace", "list"], Duration::from_secs(2))
        && parse_herdr_workspaces_into(
            &bytes,
            &mut discovery.workspaces,
            &mut seen,
            home.as_deref(),
            true,
        )
    {
        herdr_seen_source = true;
    }
    if !herdr_seen_source {
        discovery
            .notes
            .push("未检测到 Herdr 工作区记录或活跃终端".into());
    } else if discovery.workspaces.len() == before_herdr {
        discovery
            .notes
            .push("Herdr 中暂无可用的本地项目目录".into());
    }

    discovery.workspaces.sort_by(|a, b| {
        b.has_drafts
            .cmp(&a.has_drafts)
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    discovery
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_orca_worktrees_and_repos_and_dedups() {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let wt = br#"{
            "ok": true,
            "result": {
                "worktrees": [
                    {"path": "/tmp/demo-main", "displayName": "Demo", "branch": "refs/heads/main", "isMainWorktree": true, "isBare": false, "isArchived": false},
                    {"path": "/tmp/demo-feat", "displayName": "", "branch": "feat/search", "isMainWorktree": false, "isBare": false, "isArchived": false},
                    {"path": "/tmp/demo-old", "displayName": "Old", "branch": "old", "isArchived": true},
                    {"path": "/tmp/demo-bare", "displayName": "Bare", "isBare": true}
                ]
            }
        }"#;
        let repos = br#"{
            "ok": true,
            "result": {
                "repos": [
                    {"path": "/tmp/demo-main", "displayName": "Demo Repo", "kind": "git"},
                    {"path": "/tmp/demo-extra", "displayName": "Extra", "kind": "git"}
                ]
            }
        }"#;
        assert!(parse_orca_worktrees_into(wt, &mut out, &mut seen, None, false));
        assert!(parse_orca_repos_into(repos, &mut out, &mut seen, None, false));
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].name, "Demo");
        assert_eq!(out[0].detail, "主工作树 · main");
        assert_eq!(out[1].name, "demo-feat");
        assert_eq!(out[1].detail, "Worktree · feat/search");
        assert_eq!(out[2].name, "Extra");
        assert_eq!(out[2].detail, "仓库 · git");
    }

    #[test]
    fn parses_herdr_view_and_hc_terminals_skipping_home() {
        let home = Path::new("/tmp/fake-home");
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let view = br#"{
            "recent": [
                {"name": "web-app", "folder": "/tmp/fake-home/code/web-app"},
                {"name": "home", "folder": "/tmp/fake-home"}
            ]
        }"#;
        let hc = br#"{
            "terminals": [
                {"cwd": "/tmp/fake-home", "where": "~ / 1"},
                {"cwd": "/tmp/fake-home/code/web-app", "where": "web-app / 2"},
                {"cwd": "/tmp/fake-home/code/api", "where": "api-srv / 1"}
            ]
        }"#;
        assert!(parse_herdr_view_into(view, &mut out, &mut seen, Some(home), false));
        assert!(parse_hc_terminals_into(hc, &mut out, &mut seen, Some(home), false));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].name, "web-app");
        assert_eq!(out[0].source, SourceApp::Herdr);
        assert_eq!(out[1].name, "api-srv");
    }

    #[test]
    fn parses_herdr_workspaces_and_detects_draft_dir() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("sample-proj");
        fs::create_dir_all(ws.join(".prouse")).unwrap();
        let payload = serde_json::json!({
            "workspaces": [
                { "name": "Sample", "path": ws.to_string_lossy() }
            ]
        });
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        assert!(parse_herdr_workspaces_into(
            payload.to_string().as_bytes(),
            &mut out,
            &mut seen,
            None,
            true
        ));
        assert_eq!(out.len(), 1);
        assert!(out[0].has_drafts);
    }
}
