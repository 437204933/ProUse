//! Normalized schema shared by all readers. Inventory paths are display
//! data here. Only the local draft importer resolves verified source paths.
use crate::compare::{Comparison, decode};
use crate::i18n::tr;
use crate::scope::Scope;
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{CWD, Mode as OpenMode, OFlags, openat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn fingerprint(value: &impl Serialize) -> String {
    digest(&serde_json::to_vec(value).expect("infallible JSON record"))
}
fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
pub fn snapshot_key(s: &str) -> bool {
    s.strip_prefix("s-").is_some_and(is_digest)
}
fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !matches!(s, "." | "..")
}
pub fn relative(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['/', '~'])
        && !s.contains(['\\', ':'])
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && s.split('/').all(|q| !matches!(q, "" | "." | ".."))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub snapshot_id: String,
    pub title: String,
    pub source_label: String,
    pub before_label: String,
    pub after_label: String,
    pub files: Vec<FileEntry>,
    pub plan: Plan,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileEntry {
    pub id: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub kind: String,
    pub before_ref: Option<String>,
    pub after_ref: Option<String>,
}
impl FileEntry {
    pub fn path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or("")
    }
    pub fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || [&self.old_path, &self.new_path]
                .iter()
                .any(|v| v.as_ref().is_some_and(|s| s.to_lowercase().contains(q)))
    }
    pub fn paths(&self) -> [Option<String>; 2] {
        [self.old_path.clone(), self.new_path.clone()]
    }
    pub fn refs(&self) -> [Option<&str>; 2] {
        [self.before_ref.as_deref(), self.after_ref.as_deref()]
    }
    pub fn key(&self) -> String {
        format!(
            "f-{}",
            fingerprint(&(
                &self.old_path,
                &self.new_path,
                &self.kind,
                &self.before_ref,
                &self.after_ref
            ))
        )
    }
    pub fn status(&self) -> &'static str {
        match self.kind.as_str() {
            "added" => tr("新增", "Added"),
            "deleted" => tr("删除", "Deleted"),
            "renamed" if self.before_ref == self.after_ref => tr("仅重命名", "Renamed"),
            "renamed" => tr("重命名并修改", "Renamed and modified"),
            _ => tr("修改", "Modified"),
        }
    }
    fn check(&self) -> Result<()> {
        let a = self.old_path.as_deref();
        let b = self.new_path.as_deref();
        ensure!(
            [a, b].into_iter().flatten().all(relative),
            "文件路径越界或含有不可见控制符"
        );
        ensure!(
            matches!(
                (self.kind.as_str(), a, b),
                ("added", None, Some(_)) | ("deleted", Some(_), None)
            ) || a.is_some()
                && b.is_some()
                && ((a == b && self.kind == "modified") || (a != b && self.kind == "renamed")),
            "{} 的状态与前后路径不匹配",
            self.path()
        );
        for (s, (path, r)) in [a, b].into_iter().zip(self.refs()).enumerate() {
            ensure!(
                path.is_some() == r.is_some() && r.is_none_or(is_digest),
                "{} 的{}侧引用无效",
                self.path(),
                if s == 0 { "旧" } else { "新" }
            );
        }
        ensure!(
            self.id == self.key(),
            "{} 的文件 ID 与内容指纹不一致",
            self.path()
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    pub revision: u64,
    #[serde(default)]
    pub parent_revision: Option<u64>,
    pub modules: Vec<Module>,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub prefer_flat: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Feature {
    pub title: String,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Module {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<Feature>,
    pub title: String,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub scope: String,
    pub importance: String,
    #[serde(default)]
    pub reason: String,
    pub file_ids: Vec<String>,
    #[serde(default)]
    pub focus: Vec<Focus>,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub shared_reasons: BTreeMap<String, String>,
    #[serde(default)]
    pub pending: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Focus {
    pub id: String,
    pub file_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_file_ids: Vec<String>,
    pub question: String,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub line: Option<i64>,
    #[serde(default)]
    pub symbol: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub locator: String,
    pub status: String,
}
impl Focus {
    pub fn target(&self) -> Option<(usize, usize)> {
        let s = match self.side.as_deref()? {
            "before" => 0,
            "after" => 1,
            _ => return None,
        };
        let n = usize::try_from(self.line?).ok()?;
        (n > 0).then_some((s, n))
    }
    pub fn location(&self) -> String {
        self.target()
            .map(|(s, n)| {
                let side = if s == 0 {
                    tr("旧", "Old")
                } else {
                    tr("新", "New")
                };
                format!("{side} {n}")
            })
            .unwrap_or_else(|| tr("待补充", "To be filled").into())
    }
}
pub fn rank(s: &str) -> &'static str {
    match s {
        "high" => tr("高", "High"),
        "medium" => tr("中", "Medium"),
        "low" => tr("低", "Low"),
        _ => tr("未选", "Not set"),
    }
}
impl Module {
    pub fn contains(&self, id: &str) -> bool {
        self.file_ids.iter().any(|v| v == id)
    }
    pub fn missing(&self) -> bool {
        self.pending
            || self.purpose.trim().is_empty()
            || self.reason.trim().is_empty()
            || self.scope.trim().is_empty()
            || self.focus.is_empty()
            || self
                .focus
                .iter()
                .any(|f| f.target().is_none() || f.rationale.trim().is_empty())
    }
    pub fn remove_check(&mut self, key: &str) -> Result<()> {
        let index = self
            .focus
            .iter()
            .position(|q| q.id == key)
            .context("检查点已移除")?;
        self.focus.remove(index);
        self.pending = true;
        Ok(())
    }
    pub fn remove(&mut self, id: &str) {
        if self.contains(id) {
            self.file_ids.retain(|v| v != id);
            self.focus.retain(|q| q.file_id != id);
            for q in &mut self.focus {
                q.related_file_ids.retain(|other| other != id);
            }
            self.shared_reasons.remove(id);
            self.pending = true;
        }
    }
    pub fn add(&mut self, id: &str) {
        if !self.contains(id) {
            self.file_ids.push(id.into());
            self.pending = true;
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub owners: BTreeMap<String, Vec<String>>,
    pub missing: Vec<String>,
    pub references: usize,
    pub shared: usize,
}
impl Coverage {
    pub fn is_shared(&self, id: &str) -> bool {
        self.owners.get(id).is_some_and(|v| v.len() > 1)
    }
}
pub fn display_name(name: &str) -> String {
    icu_normalizer::ComposingNormalizer::new_nfkc()
        .normalize(name)
        .trim()
        .to_uppercase()
        .to_lowercase()
}
pub fn printable_line(s: &str) -> bool {
    static FORBIDDEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[\p{C}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\x{2800}]").unwrap()
    });
    !FORBIDDEN.is_match(s) && !s.chars().any(|c| c.is_whitespace() && c != ' ')
}

pub fn valid_title(s: &str) -> bool {
    s.trim() == s
        && s.chars().count() <= 64
        && s.chars().any(char::is_alphanumeric)
        && printable_line(s)
}
impl Plan {
    /// A legacy confirmation was made before stricter title rules existed.
    /// Re-check coverage and structure, without renaming the user's work.
    pub fn readable(&self, snap: &Snapshot) -> bool {
        self.coverage(snap).missing.is_empty()
            && !self.modules.is_empty()
            && self.modules.iter().all(|m| {
                !m.title.trim().is_empty()
                    && !m.file_ids.is_empty()
                    && matches!(m.importance.as_str(), "high" | "medium" | "low")
            })
    }
    pub fn group(&self, id: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.id == id)
    }
    pub fn group_mut(&mut self, id: &str) -> Option<&mut Module> {
        self.modules.iter_mut().find(|m| m.id == id)
    }
    pub fn coverage(&self, snap: &Snapshot) -> Coverage {
        self.coverage_in(snap, &crate::scope::ALL)
    }
    pub fn coverage_in(&self, snap: &Snapshot, scope: &Scope) -> Coverage {
        let mut c = Coverage::default();
        for m in &self.modules {
            for f in m.file_ids.iter().filter(|id| scope.includes(id)) {
                c.owners.entry(f.clone()).or_default().push(m.id.clone());
                c.references += 1;
            }
        }
        c.shared = c.owners.values().filter(|o| o.len() > 1).count();
        c.missing = snap
            .sorted
            .iter()
            .filter(|f| scope.includes(f) && !c.owners.contains_key(*f))
            .cloned()
            .collect();
        c
    }
    pub fn errors(&self, snap: &Snapshot) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let c = self.coverage(snap);
        if !c.missing.is_empty() {
            out.push((String::new(), format!("待归类 {} 个文件", c.missing.len())));
        }
        let mut titles = HashSet::new();
        for (i, m) in self.modules.iter().enumerate() {
            let name = m.title.trim();
            let mut error =
                |s: &str| out.push((m.id.clone(), format!("第 {} 组「{}」{s}", i + 1, name)));
            if name.is_empty() {
                error("名称为空");
            } else if !valid_title(&m.title) {
                error("请用 1 到 64 个字符的单行名称，包含文字或数字");
            } else if !titles.insert(display_name(name)) {
                error("与其他模块重名");
            }
            if m.file_ids.is_empty() {
                error("还没有文件");
            }
            if !matches!(m.importance.as_str(), "high" | "medium" | "low") {
                error("请设置重要性");
            }
        }
        out
    }
    /// Reject malformed check identities before any normalization for a new
    /// or adoptable plan. Stale previews and old on-disk state remain repairable.
    pub(crate) fn check_incoming(&self) -> Result<()> {
        for m in &self.modules {
            let members: HashSet<_> = m.file_ids.iter().collect();
            let mut ids = HashSet::new();
            for q in &m.focus {
                ensure!(
                    safe_id(&q.id) && ids.insert(&q.id),
                    "「{}」检查点编号重复或无效",
                    m.title
                );
                ensure!(
                    !q.question.trim().is_empty(),
                    "「{}」检查点问题为空",
                    m.title
                );
                ensure!(
                    members.contains(&q.file_id),
                    "「{}」检查点文件不在当前分组",
                    m.title
                );
            }
        }
        Ok(())
    }
    pub fn validate_refs(&mut self, snap: &Snapshot) -> Result<()> {
        let mut ids = HashSet::new();
        let mut sources = HashSet::new();
        let mut outcomes = BTreeMap::new();
        for s in &self.sources {
            ensure!(
                safe_id(&s.id) && sources.insert(s.id.clone()),
                "来源 ID 重复或无效"
            );
        }
        for m in &mut self.modules {
            ensure!(
                safe_id(&m.id) && ids.insert(m.id.clone()),
                "模块 ID 重复或无效"
            );
            if let Some(feature) = &m.feature {
                for (value, bound) in [(&feature.title, 64), (&feature.summary, 160)] {
                    ensure!(
                        value.trim() == value
                            && value.chars().any(char::is_alphanumeric)
                            && printable_line(value)
                            && value.chars().count() <= bound,
                        "功能名称或描述无效"
                    );
                }
                let name = display_name(&feature.title);
                ensure!(
                    outcomes
                        .entry(name)
                        .or_insert(Some(feature.clone()))
                        .as_ref()
                        == Some(feature),
                    "功能名称重复或同一功能有多个描述"
                );
            } else {
                ensure!(
                    outcomes
                        .entry(display_name(&m.title))
                        .or_insert(None)
                        .is_none(),
                    "独立模块与已有主功能重名"
                );
            }
            let mut seen = HashSet::new();
            for id in &m.file_ids {
                ensure!(snap.file(id).is_some(), "「{}」引用了未知文件", m.title);
                ensure!(seen.insert(id.clone()), "「{}」中同一文件出现两次", m.title);
            }
            ensure!(
                m.source_ids.iter().all(|s| sources.contains(s)),
                "「{}」中存在未知来源",
                m.title
            );
            m.shared_reasons.retain(|id, _| seen.contains(id));
            let mut questions = HashSet::new();
            let previous = m.focus.len();
            m.focus.retain(|q| {
                seen.contains(&q.file_id)
                    && !q.question.trim().is_empty()
                    && safe_id(&q.id)
                    && questions.insert(q.id.clone())
            });
            if previous != m.focus.len() {
                m.pending = true;
            }
            for q in &mut m.focus {
                let mut others = HashSet::new();
                ensure!(
                    q.related_file_ids
                        .iter()
                        .all(|id| seen.contains(id) && id != &q.file_id && others.insert(id)),
                    "检查点关联文件重复或超出分组"
                );
                if !snap.valid(q) {
                    if q.line.is_some() || q.side.is_some() {
                        q.line = None;
                        q.side = None;
                        q.symbol = None;
                    }
                    m.pending = true;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub size: usize,
    pub lines: Option<usize>,
}
impl Metadata {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            size: bytes.len(),
            lines: decode(bytes).map(|s| s.split_terminator('\n').count()),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub manifest: Manifest,
    pub folder: PathBuf,
    pub sorted: Vec<String>,
    pub features: Scope,
    pub details: BTreeMap<String, Metadata>,
    index: BTreeMap<String, usize>,
}
impl Snapshot {
    pub fn workspace_only(root: PathBuf, title: String) -> Self {
        let manifest = Manifest {
            schema_version: 1,
            snapshot_id: format!("s-{}", digest(root.to_string_lossy().as_bytes())),
            title,
            source_label: "本地工作区".into(),
            before_label: "只读浏览".into(),
            after_label: "当前磁盘".into(),
            files: vec![],
            plan: Plan {
                revision: 1,
                prefer_flat: true,
                ..Default::default()
            },
        };
        Self {
            manifest,
            folder: root,
            sorted: vec![],
            features: Scope::default(),
            details: BTreeMap::new(),
            index: BTreeMap::new(),
        }
    }
}
impl Manifest {
    pub fn key(&self) -> String {
        let mut ids = self.files.iter().map(|f| &f.id).collect::<Vec<_>>();
        ids.sort();
        format!(
            "s-{}",
            fingerprint(&(&self.before_label, &self.after_label, ids))
        )
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.schema_version == 1,
            "不支持阅读包格式 v{}，请用本机打包工具重新生成 v1",
            self.schema_version
        );
        ensure!(!self.files.is_empty(), "没有可阅读的改动");
        ensure!(!self.title.trim().is_empty(), "阅读标题为空");
        let mut ids = HashSet::new();
        let mut paths = [HashSet::new(), HashSet::new()];
        for file in &self.files {
            file.check()?;
            ensure!(ids.insert(&file.id), "{} 的文件 ID 重复", file.path());
            for (idx, path) in file.paths().into_iter().enumerate() {
                if let Some(path) = path {
                    ensure!(paths[idx].insert(path), "{} 的同侧路径重复", file.path());
                }
            }
        }
        ensure!(
            self.snapshot_id == self.key(),
            "快照 ID 与文件清单指纹不同，未覆盖本机副本"
        );
        Ok(())
    }
}
pub enum Content {
    Text(Comparison),
    Binary,
}
impl Snapshot {
    pub fn new(
        manifest: Manifest,
        folder: PathBuf,
        details: BTreeMap<String, Metadata>,
    ) -> Result<Self> {
        manifest.check()?;
        let mut sorted = manifest.files.iter().map(|f| &f.id).collect::<Vec<_>>();
        let index: BTreeMap<_, _> = manifest
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id.clone(), i))
            .collect();
        sorted.sort_by_key(|id| manifest.files[index[*id]].path());
        let sorted = sorted.into_iter().cloned().collect();
        let mut snap = Self {
            features: Scope::features(&manifest.files),
            manifest,
            folder,
            details,
            sorted,
            index,
        };
        let mut plan = std::mem::take(&mut snap.manifest.plan);
        plan.validate_refs(&snap)?;
        snap.manifest.plan = plan;
        Ok(snap)
    }
    pub fn file(&self, id: &str) -> Option<&FileEntry> {
        self.manifest.files.get(*self.index.get(id)?)
    }
    pub fn meta(&self, id: &str, side: usize) -> Option<&Metadata> {
        self.details
            .get(self.file(id)?.refs().get(side)?.as_ref().copied()?)
    }
    pub fn valid(&self, q: &Focus) -> bool {
        let Some((s, n)) = q.target() else {
            return false;
        };
        let Some(f) = self.file(&q.file_id) else {
            return false;
        };
        if f.refs()
            .into_iter()
            .flatten()
            .any(|h| self.details.get(h).is_none_or(|d| d.lines.is_none()))
        {
            return false;
        }
        self.meta(&q.file_id, s)
            .and_then(|m| m.lines)
            .is_some_and(|count| n <= count)
    }
}
pub fn checked_file(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path).is_ok_and(|m| m.is_file()),
        "文件缺失、不是普通文件或为符号链接"
    );
    Ok(())
}
pub fn checked_dir(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()),
        "目录缺失或为符号链接"
    );
    Ok(())
}
pub(crate) const MAX_MANIFEST_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_SOURCE: u64 = 8 * 1024 * 1024;

pub(crate) fn open_dir(path: &Path) -> Result<File> {
    Ok(File::from(openat(
        CWD,
        path,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        OpenMode::empty(),
    )?))
}

pub(crate) fn open_regular(parent: &File, name: &str) -> Result<File> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(openat(parent, name, flags, OpenMode::empty())?);
    ensure!(file.metadata()?.is_file(), "仅支持普通文件");
    Ok(file)
}

pub(crate) fn read_source(file: File) -> Result<Vec<u8>> {
    let n = file.metadata()?.len();
    ensure!(n <= MAX_SOURCE, "代码预览仅支持不大于 8 MiB 的文件");
    let mut data = Vec::with_capacity(n as usize);
    file.take(MAX_SOURCE + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX_SOURCE, "文件过大");
    Ok(data)
}

pub fn read_blob(root: &Path, h: &str) -> Result<Vec<u8>> {
    blob(root, h, false)
}

/// Full diff rendering has its own large-file handling. Navigation is bounded
/// separately so preview and search never buffer large binary payloads.
pub(crate) fn blob(root: &Path, h: &str, bounded: bool) -> Result<Vec<u8>> {
    ensure!(is_digest(h), "无效的内容引用");
    let dir = open_dir(&root.join("blobs"))?;
    let mut file = open_regular(&dir, h).context("读取内容失败")?;
    let bytes = if bounded {
        read_source(file)?
    } else {
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        data
    };
    if digest(&bytes) != h {
        bail!("SHA-256 与快照不符");
    }
    Ok(bytes)
}
pub fn load_content(root: &Path, f: &FileEntry) -> Result<Content> {
    let mut bytes = [Vec::new(), Vec::new()];
    for (i, h) in f.refs().into_iter().enumerate() {
        if let Some(h) = h {
            bytes[i] = read_blob(root, h).with_context(|| {
                format!("{} 的{}侧", f.path(), if i == 0 { "旧" } else { "新" })
            })?;
        }
    }
    match (decode(&bytes[0]), decode(&bytes[1])) {
        (Some(a), Some(b)) => Ok(Content::Text(Comparison::build(a, b))),
        _ => Ok(Content::Binary),
    }
}
pub type Ids = BTreeSet<String>;
