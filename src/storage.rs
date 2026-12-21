//! Read a single package or its exact referenced paths. The private copy
//! owns all mutable state and uses atomic replacement on the same filesystem.
use crate::{
    local::{LocalDraft, Sources},
    model::*,
    session::Session,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
static NONCE: AtomicU64 = AtomicU64::new(0);
fn stamp() -> String {
    format!(
        ".stage-{}-{}",
        std::process::id(),
        NONCE.fetch_add(1, Ordering::Relaxed)
    )
}
// Path::exists follows links and incorrectly treats a dangling link as absent.
fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(!meta.is_symlink(), "阅读记录中有符号链接，已停止访问");
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn private_dir(path: &Path) -> Result<()> {
    if !present(path)? {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(path)?;
    }
    checked_dir(path)
}
fn create(path: &Path, bytes: &[u8], flush: bool) -> Result<()> {
    if path.extension().is_some_and(|ext| ext == "json") {
        ensure!(
            bytes.len() as u64 <= metadata_limit(path),
            "草稿或进度过大，无法保存"
        );
    }
    let mut f = OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(bytes)?;
    if flush {
        f.sync_data()?;
    }
    Ok(())
}
fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 <= metadata_limit(path),
        "草稿或进度过大，旧记录已保留"
    );
    let parent = path.parent().context("缺少保存目录")?;
    checked_dir(parent)?;
    let tmp = parent.join(stamp());
    let res = create(&tmp, bytes, true).and_then(|_| {
        fs::rename(&tmp, path)?;
        Ok(())
    });
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.context("保存失败，请检查可用空间和目录权限后重试")
}
fn metadata_limit(path: &Path) -> u64 {
    match path.file_name().and_then(|name| name.to_str()) {
        Some("manifest.json" | "recent.json") => MAX_MANIFEST_BYTES as u64,
        Some("categories.json") => 1024 * 1024,
        Some("session.json" | "draft.json") => 256 * 1024 * 1024,
        _ => 256, // Ownership or migration marker.
    }
}
fn read_metadata(path: &Path) -> Result<Vec<u8>> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("记录名称无效")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file = open_regular(&open_dir(parent)?, name)?;
    let max = metadata_limit(path);
    ensure!(file.metadata()?.len() <= max, "清单或本机记录过大");
    let mut bytes = vec![];
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "清单或本机记录过大");
    Ok(bytes)
}
fn read_marker(path: impl AsRef<Path>) -> Result<String> {
    Ok(String::from_utf8(read_metadata(path.as_ref())?)?)
}
fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    // Do not include serde's offending input snippet in diagnostics.
    parse(&read_metadata(path)?)
}
fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| {
        anyhow::anyhow!(
            "清单或本机状态格式不正确，第 {} 行第 {} 列。检查必填字段及版本",
            e.line(),
            e.column()
        )
    })
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    pub snapshot_id: String,
    pub title: String,
    pub files: usize,
}
#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    legacy: Option<PathBuf>,
}
pub struct Book {
    pub snapshot: Snapshot,
    pub session: Session,
    pub ephemeral: bool,
}
impl Book {
    pub fn workspace_only(root: &Path) -> Result<Self> {
        let root = crate::workspace::project(root)?;
        let title = root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "工作区".into());
        let snapshot = Snapshot::workspace_only(root.clone(), title);
        let mut session = Session::initial(&snapshot);
        session.mode = crate::session::Mode::Flat;
        session.features_only = false;
        session.workspace = Some(root);
        Ok(Self {
            snapshot,
            session,
            ephemeral: true,
        })
    }
    pub fn save(&self) -> Result<()> {
        if self.ephemeral {
            return Ok(());
        }
        atomic(
            &self.snapshot.folder.join("session.json"),
            &serde_json::to_vec(&self.session)?,
        )
    }
    /// Confirmation is transactional. The view keeps its editable draft and
    /// previous confirmed version if a write cannot be committed.
    pub fn commit(&mut self) -> Result<()> {
        ensure!(!self.ephemeral, "工作区浏览模式无须确认草案");
        let mut next = self.session.clone();
        next.confirm(&self.snapshot)?;
        atomic(
            &self.snapshot.folder.join("session.json"),
            &serde_json::to_vec(&next)?,
        )?;
        self.session = next;
        Ok(())
    }
    pub fn handoff(&self) -> Result<PathBuf> {
        ensure!(!self.ephemeral, "工作区浏览模式没有草案可交接");
        let path = self.snapshot.folder.join("draft.json");
        let mut m = self.snapshot.manifest.clone();
        m.plan = self.session.draft.clone();
        atomic(&path, &serde_json::to_vec_pretty(&m)?)?;
        Ok(path)
    }
}
fn read_input(path: &Path, source: &Path) -> Result<(Manifest, Option<Sources>)> {
    #[derive(Deserialize)]
    struct Format {
        #[serde(rename = "schemaVersion")]
        version: u32,
    }
    let bytes = read_metadata(path)?;
    if parse::<Format>(&bytes)?.version == 2 {
        let (manifest, index) = parse::<LocalDraft>(&bytes)?.expand(source)?;
        Ok((manifest, Some(index)))
    } else {
        Ok((parse(&bytes)?, None))
    }
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root, legacy: None }
    }
    pub fn system() -> Self {
        let base =
            PathBuf::from(std::env::var_os("HOME").expect("macOS home directory unavailable"))
                .join("Library/Application Support");
        Self::in_support(&base, cfg!(debug_assertions))
    }
    fn in_support(base: &Path, debug: bool) -> Self {
        let (current, previous) = if debug {
            ("ProUse Dev", "Review Reader Dev")
        } else {
            ("ProUse", "Review Reader")
        };
        Self {
            root: base.join(current),
            legacy: Some(base.join(previous)),
        }
    }
    // Never combine two existing libraries. Until the first operation, the
    // welcome screen may read the previous index without writing anything.
    fn upgrade_source(&self) -> Result<Option<Self>> {
        let Some(old) = &self.legacy else {
            return Ok(None);
        };
        if present(&self.root)? || !present(old)? {
            return Ok(None);
        }
        checked_dir(old)?;
        let index = present(&old.join("recent.json"))?;
        let snapshots = present(&old.join("Snapshots"))?;
        if index || snapshots {
            return Ok(Some(Self::new(old.clone())));
        }
        Ok(None)
    }

    fn pending(&self, id: &str) -> PathBuf {
        self.root.join(format!(".pending-{id}"))
    }

    // Freeze the old index and eligible IDs, including copies whose recent
    // entries were intentionally forgotten. No user package is opened here.
    fn upgrade(&self) -> Result<()> {
        let Some(old) = self.upgrade_source()? else {
            return Ok(());
        };
        let parent = self.root.parent().context("无法确定阅读记录目录")?;
        checked_dir(parent)?;
        let stage = parent.join(format!(".prouse{}", stamp()));
        fs::DirBuilder::new().mode(0o700).create(&stage)?;
        let cleanup = Stage(stage.clone());
        let next = Self::new(stage);
        // A malformed legacy index is not a reason to block an unrelated
        // new workspace. Never copy malformed entries or mutate the old file.
        // The independent per-snapshot import markers remain available.
        let index = old.root.join("recent.json");
        let recent = if present(&index)? {
            checked_file(&index)?;
            match serde_json::from_slice::<Vec<Recent>>(&read_metadata(&index)?) {
                Ok(rows) => rows
                    .into_iter()
                    .filter(|r| snapshot_key(&r.snapshot_id))
                    .collect(),
                Err(e) if e.is_io() => return Err(e.into()),
                Err(_) => vec![],
            }
        } else {
            vec![]
        };
        if present(&old.snapshots())? {
            checked_dir(&old.snapshots())?;
            for entry in fs::read_dir(old.snapshots())? {
                let entry = entry?;
                let id = entry.file_name();
                if let Some(id) = id.to_str().filter(|key| snapshot_key(key)) {
                    // Only trust the name here. All ownership, schema and byte
                    // checks happen before the selected snapshot is published.
                    create(&next.pending(id), id.as_bytes(), true)?;
                }
            }
        }
        atomic(
            &next.root.join("recent.json"),
            &serde_json::to_vec(&recent)?,
        )?;
        ensure!(!present(&self.root)?, "阅读目录已由其他进程创建，请重试");
        fs::rename(&cleanup.0, &self.root).context("导入旧版记录失败，原数据未改动")?;
        Ok(())
    }

    // A broken old session must not prevent opening another book. Isolate
    // each import and leave its marker in place until all checks succeed.
    fn import_previous(&self, id: &str) -> Result<()> {
        let Some(previous) = &self.legacy else {
            return Ok(());
        };
        ensure!(snapshot_key(id), "无效的快照 ID");
        let marker = self.pending(id);
        if !present(&marker)? {
            return Ok(());
        }
        checked_dir(&self.root)?;
        checked_file(&marker)?;
        ensure!(read_marker(&marker)? == id, "旧版快照索引不符");
        let target = self.snapshots().join(id);
        if present(&target)? {
            // Interrupted after publishing. Never replace a newer local copy.
            checked_dir(&self.snapshots())?;
            checked_dir(&target)?;
            checked_file(&target.join(".owned"))?;
            ensure!(
                read_marker(target.join(".owned"))? == id,
                "本机副本标记不符"
            );
            fs::remove_file(marker)?;
            return Ok(());
        }
        checked_dir(previous)?;
        let old = previous.join("Snapshots");
        checked_dir(&old)?;
        let folder = old.join(id);
        checked_dir(&folder)?;
        let owner = folder.join(".owned");
        checked_file(&owner)?;
        ensure!(read_marker(owner)? == id, "旧版副本标记不符");
        let stage = self.root.join(stamp());
        fs::DirBuilder::new().mode(0o700).create(&stage)?;
        let cleanup = Stage(stage.clone());
        let mut book = Self::new(stage).open_impl(&folder, true)?;
        ensure!(
            book.snapshot.manifest.snapshot_id == id,
            "旧版快照与目录不符"
        );
        let mut saved: Session = read_json(&folder.join("session.json"))?;
        saved.validate(&book.snapshot)?;
        book.session = saved;
        book.save()?;
        let draft = folder.join("draft.json");
        if present(&draft)? {
            checked_file(&draft)?;
            create(
                &book.snapshot.folder.join("draft.json"),
                &read_metadata(&draft)?,
                true,
            )?;
        }
        private_dir(&self.snapshots())?;
        ensure!(!present(&target)?, "快照已由其他进程导入，请重试");
        fs::rename(&book.snapshot.folder, target).context("导入旧快照失败，原数据未改动")?;
        drop(cleanup);
        fs::remove_file(marker)?;
        Ok(())
    }

    fn snapshots(&self) -> PathBuf {
        self.root.join("Snapshots")
    }
    pub fn recent(&self) -> Result<Vec<Recent>> {
        if let Some(old) = self.upgrade_source()? {
            return old.recent();
        }
        let p = self.root.join("recent.json");
        if !present(&p)? {
            return Ok(vec![]);
        }
        checked_dir(&self.root)?;
        let recent: Vec<Recent> = read_json(&p)?;
        ensure!(
            recent.iter().all(|r| snapshot_key(&r.snapshot_id)),
            "最近阅读索引无效"
        );
        Ok(recent)
    }
    pub fn is_onboarded(&self) -> bool {
        if self.upgrade_source().ok().flatten().is_some() {
            return true;
        }
        present(&self.root.join("onboarded")).unwrap_or(true)
    }
    /// The saved interface language. None before the user picks one.
    pub fn language(&self) -> Option<crate::i18n::Lang> {
        let code = read_marker(self.root.join("language")).ok()?;
        crate::i18n::Lang::parse(code.trim())
    }
    pub fn set_language(&self, lang: crate::i18n::Lang) -> Result<()> {
        // Never create an empty ProUse directory before legacy migration runs.
        if self.upgrade_source()?.is_some() {
            return Ok(());
        }
        private_dir(&self.root)?;
        atomic(&self.root.join("language"), lang.code().as_bytes())
    }
    pub fn mark_onboarded(&self) -> Result<()> {
        // Never create an empty ProUse directory before legacy migration runs.
        if self.upgrade_source()?.is_some() {
            return Ok(());
        }
        private_dir(&self.root)?;
        let path = self.root.join("onboarded");
        if !present(&path)? {
            atomic(&path, b"1")?;
        }
        Ok(())
    }
    pub fn categories(&self) -> Result<BTreeMap<String, String>> {
        if self.upgrade_source()?.is_some() {
            return Ok(BTreeMap::new());
        }
        let path = self.root.join("categories.json");
        if !present(&path)? {
            return Ok(BTreeMap::new());
        }
        checked_dir(&self.root)?;
        let map: BTreeMap<String, String> = read_json(&path)?;
        Ok(map
            .into_iter()
            .filter(|(k, v)| snapshot_key(k) && crate::workspace::valid_category_name(v))
            .collect())
    }
    pub fn set_category(&self, id: &str, category: Option<&str>) -> Result<()> {
        ensure!(snapshot_key(id), "无效的快照 ID");
        self.upgrade()
            .context("导入旧版阅读记录失败，未更改旧副本")?;
        private_dir(&self.root)?;
        let mut map = self.categories().unwrap_or_default();
        if let Some(cat) = category.map(str::trim).filter(|s| !s.is_empty()) {
            ensure!(
                crate::workspace::valid_category_name(cat),
                "归类名称限 1～48 个可见字符，且不含 /、.. 或前导点"
            );
            map.insert(id.to_owned(), cat.to_owned());
        } else {
            map.remove(id);
        }
        atomic(
            &self.root.join("categories.json"),
            &serde_json::to_vec(&map)?,
        )
    }
    pub fn path(&self, id: &str) -> Result<PathBuf> {
        ensure!(snapshot_key(id), "无效的快照 ID");
        Ok(self.snapshots().join(id).join("manifest.json"))
    }
    /// Lightweight lookup of the workspace bound to a stored snapshot, if any.
    pub fn workspace_of(&self, id: &str) -> Option<PathBuf> {
        if !snapshot_key(id) {
            return None;
        }
        #[derive(Deserialize)]
        struct Bound {
            workspace: Option<PathBuf>,
        }
        let session = self.snapshots().join(id).join("session.json");
        read_json::<Bound>(&session).ok().and_then(|b| b.workspace)
    }
    fn remember(&self, m: &Manifest) -> Result<()> {
        let mut recent = self.recent()?;
        recent.retain(|item| item.snapshot_id != m.snapshot_id);
        recent.insert(
            0,
            Recent {
                snapshot_id: m.snapshot_id.clone(),
                title: m.title.clone(),
                files: m.files.len(),
            },
        );
        atomic(
            &self.root.join("recent.json"),
            &serde_json::to_vec(&recent)?,
        )
    }
    pub fn forget(&self, id: &str, remove_copy: bool) -> Result<()> {
        self.upgrade()
            .context("导入旧版阅读记录失败，未更改旧副本")?;
        let mut recent = self.recent()?;
        ensure!(
            recent.iter().any(|item| item.snapshot_id == id),
            "找不到最近阅读条目"
        );
        let target = self.path(id)?.parent().unwrap().to_owned();
        checked_dir(&self.root)?;
        if remove_copy {
            // Validate both objects before deleting either one. A stale
            // migration marker can coexist with a copy after an interrupted quit.
            let marker = self.pending(id);
            let pending = self.legacy.is_some() && present(&marker)?;
            if pending {
                checked_file(&marker)?;
                ensure!(read_marker(&marker)? == id, "旧版快照索引不符，已取消清理");
            }
            if present(&self.snapshots())? {
                checked_dir(&self.snapshots())?;
            }
            let copied = present(&target)?;
            if copied {
                checked_dir(&self.snapshots())?;
                checked_dir(&target)?;
                checked_file(&target.join(".owned"))?;
                ensure!(
                    read_marker(target.join(".owned"))? == id,
                    "未识别到应用副本，已取消清理"
                );
            }
            if pending {
                fs::remove_file(marker)?;
            }
            if copied {
                fs::remove_dir_all(target)?;
            }
        }
        recent.retain(|item| item.snapshot_id != id);
        atomic(
            &self.root.join("recent.json"),
            &serde_json::to_vec(&recent)?,
        )?;
        let cats_path = self.root.join("categories.json");
        if present(&cats_path)? {
            let mut map = self.categories().unwrap_or_default();
            if map.remove(id).is_some() {
                atomic(&cats_path, &serde_json::to_vec(&map)?)?;
            }
        }
        Ok(())
    }

    /// Validate every byte before exposing a snapshot. Repeated references are
    /// verified once at import and checked again on the lazy file-open path.
    pub fn open(&self, input: &Path) -> Result<Book> {
        self.open_impl(input, false)
    }
    fn open_impl(&self, input: &Path, restoring: bool) -> Result<Book> {
        self.upgrade()
            .context("导入旧版阅读记录失败，未更改旧副本")?;
        let manifest_path = if input.is_dir() {
            input.join("manifest.json")
        } else {
            input.to_owned()
        };
        ensure!(
            manifest_path
                .file_name()
                .is_some_and(|n| n == "manifest.json"),
            "请选择阅读包里的 manifest.json 或包目录"
        );
        let source = manifest_path.parent().context("找不到包目录")?;
        let source = if source.as_os_str().is_empty() {
            Path::new(".")
        } else {
            source
        };
        let recent_id = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|id| snapshot_key(id) && source.parent() == Some(self.snapshots().as_path()));
        if let Some(id) = recent_id {
            self.import_previous(id)
                .with_context(|| format!("无法导入旧快照 {}，旧版记录已保留", &id[2..10]))?;
        }
        checked_dir(source)?;
        let (mut m, mut indexed) =
            read_input(&manifest_path, source).context("无法读取 manifest.json")?;
        m.check()?;
        if let Some(id) = recent_id {
            ensure!(m.snapshot_id == id, "本机快照与目录不符");
        } else {
            self.import_previous(&m.snapshot_id)
                .context("无法导入同一快照的旧进度，旧版记录已保留")?;
        }
        let folder = self.snapshots().join(&m.snapshot_id);
        if present(&self.snapshots())? {
            checked_dir(&self.snapshots())?;
        }
        let existing = present(&folder)?;
        if !existing && !restoring {
            m.plan.check_incoming()?;
        }
        let local = existing && source.canonicalize()? == folder.canonicalize()?;
        if existing {
            checked_dir(&self.root)?;
            checked_dir(&self.snapshots())?;
            checked_dir(&folder)?;
            checked_file(&folder.join(".owned"))?;
            ensure!(
                read_marker(folder.join(".owned"))? == m.snapshot_id,
                "本机副本标记不符"
            );
        }
        let mut details = BTreeMap::new();
        let mut staging = None;
        for f in &m.files {
            for (s, h) in f.refs().into_iter().enumerate() {
                let Some(h) = h else {
                    continue;
                };
                if details.contains_key(h) {
                    continue;
                }
                // Reuse a previously pinned snapshot even after a checkout or an edit.
                // The same SHA-256 and file IDs must match in both forms.
                if indexed.is_some()
                    && existing
                    && let Ok(saved) = read_blob(&folder, h)
                {
                    details.insert(h.to_owned(), Metadata::from_bytes(&saved));
                    continue;
                }
                let bytes = match &mut indexed {
                    Some(index) => index.load(h),
                    None => read_blob(source, h),
                }
                .with_context(|| {
                    format!(
                        "{} · {}侧数据异常",
                        f.path(),
                        if s == 0 { "旧" } else { "新" }
                    )
                })?;
                if !local && staging.is_none() {
                    private_dir(&self.root)?;
                    private_dir(&self.snapshots())?;
                    let path = self.snapshots().join(stamp());
                    fs::DirBuilder::new().mode(0o700).create(&path)?;
                    staging = Some(Stage(path.clone()));
                    private_dir(&path.join("blobs"))?;
                }
                if let Some(tmp) = &staging {
                    create(&tmp.0.join("blobs").join(h), &bytes, false)?;
                }
                details.insert(h.to_owned(), Metadata::from_bytes(&bytes));
            }
        }
        let candidate = if existing && !local {
            let original: Manifest = read_json(&folder.join("manifest.json"))
                .context("本机快照清单损坏，先保留进度并检查副本")?;
            original.check()?;
            ensure!(
                original.snapshot_id == m.snapshot_id && original.key() == m.key(),
                "相同快照 ID 对应不同清单"
            );
            let incoming = m.plan;
            m = original;
            Some(incoming)
        } else {
            None
        };
        let snap = Snapshot::new(m, folder.clone(), details)?;
        let mut previous_state = None;
        let mut session = if existing {
            let bytes = read_metadata(&folder.join("session.json"))
                .context("无法恢复本机进度，原数据已保留")?;
            let mut saved: Session = parse(&bytes).context("无法恢复本机进度，原数据已保留")?;
            if !local {
                previous_state = Some(digest(&bytes));
            }
            saved.validate(&snap)?;
            saved
        } else {
            Session::initial(&snap)
        };
        if let Some(mut plan) = candidate {
            if plan.parent_revision == Some(session.draft.revision)
                && plan.revision > session.draft.revision
            {
                plan.check_incoming()?;
            }
            plan.validate_refs(&snap)?;
            session.receive(plan);
        }
        if let Some(tmp) = &staging {
            if existing {
                checked_dir(&folder.join("blobs"))?;
                for hash in snap.details.keys() {
                    if indexed.is_some() && !present(&tmp.0.join("blobs").join(hash))? {
                        continue;
                    }
                    if read_blob(&folder, hash).is_err() {
                        let path = folder.join("blobs").join(hash);
                        if present(&path)? {
                            checked_file(&path).context("本机内容位置异常，已停止修复")?;
                        }
                        fs::rename(tmp.0.join("blobs").join(hash), path)?;
                    }
                }
            } else {
                create(
                    &tmp.0.join(".owned"),
                    snap.manifest.snapshot_id.as_bytes(),
                    true,
                )?;
                create(
                    &tmp.0.join("manifest.json"),
                    &serde_json::to_vec(&snap.manifest)?,
                    true,
                )?;
                create(
                    &tmp.0.join("session.json"),
                    &serde_json::to_vec(&session)?,
                    true,
                )?;
                fs::rename(&tmp.0, &folder).context("建立本机快照失败，请重试")?;
            }
        }
        // Even a fully cached incoming draft can carry a revision to review.
        if let Some(before) = previous_state {
            let bytes = serde_json::to_vec(&session)?;
            if digest(&bytes) != before {
                atomic(&folder.join("session.json"), &bytes)?;
            }
        }
        self.remember(&snap.manifest)?;
        Ok(Book {
            snapshot: snap,
            session,
            ephemeral: false,
        })
    }
}

#[cfg(test)]
mod upgrade {
    use super::*;
    use std::os::unix::fs::symlink;

    fn example() -> &'static Path {
        Path::new("examples/packages/demo")
    }

    #[test]
    fn upgrade_keeps_manual_progress_without_sharing_writes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let old = Store::new(base.join("Review Reader"));
        let mut original = old.open(example())?;
        let key = original.snapshot.manifest.snapshot_id.clone();
        let id = original.snapshot.sorted[0].clone();
        original.session.read_file_ids.insert(id.clone());
        original.save()?;
        let draft = original.handoff()?;
        let old_state = original.snapshot.folder.join("session.json");
        let before = fs::read(&old_state)?;
        let new = Store::in_support(base, false);
        assert_eq!(new.root, base.join("ProUse"));
        assert_eq!(new.recent()?[0].snapshot_id, key);
        assert!(!new.root.exists());
        let mut copy = new.open(&new.path(&key)?)?;
        assert_eq!(copy.snapshot.folder, new.snapshots().join(&key));
        assert!(copy.session.read_file_ids.contains(&id));
        assert_eq!(
            fs::read(&draft)?,
            fs::read(copy.snapshot.folder.join("draft.json"))?
        );
        copy.session.read_file_ids.clear();
        copy.save()?;
        assert_eq!(fs::read(old_state)?, before);
        original.save()?;
        assert!(new.open(example())?.session.read_file_ids.is_empty());
        new.forget(&key, true)?;
        assert!(new.recent()?.is_empty());
        assert!(old.path(&key)?.exists());
        assert_eq!(old.recent()?.len(), 1);
        Ok(())
    }

    #[test]
    fn never_merge_libraries_or_resurrect_forgotten_snapshots() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let old = Store::new(base.join("Review Reader"));
        let key = old.open(example())?.snapshot.manifest.snapshot_id.clone();
        old.forget(&key, false)?;
        let new = Store::in_support(base, false);
        assert!(Store::in_support(base, true).upgrade_source()?.is_none());
        new.upgrade()?;
        assert!(new.pending(&key).is_file());
        assert!(new.recent()?.is_empty());
        old.open(example())?;
        assert!(Store::in_support(base, false).recent()?.is_empty());
        assert_eq!(old.recent()?.len(), 1);
        Ok(())
    }

    #[test]
    fn rejected_copy_leaves_legacy_files_and_no_partial_destination() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let old = Store::new(base.join("Review Reader"));
        let book = old.open(example())?;
        let session = book.snapshot.folder.join("session.json");
        fs::rename(&session, session.with_extension("saved"))?;
        symlink(session.with_extension("saved"), &session)?;
        let new = Store::in_support(base, false);
        assert!(new.open(example()).is_err());
        let key = &book.snapshot.manifest.snapshot_id;
        assert!(!new.path(key)?.exists());
        assert!(new.pending(key).is_file());
        assert_eq!(fs::read_dir(&new.root)?.count(), 2);
        assert!(session.is_symlink());
        assert_eq!(old.recent()?.len(), 1);
        Ok(())
    }

    #[test]
    fn corrupt_recent_index_cannot_hide_a_valid_progress_file_on_upgrade() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let old = Store::new(tmp.path().join("Review Reader"));
        let mut before = old.open(example())?;
        let id = before.snapshot.sorted[0].clone();
        before.session.read_file_ids.insert(id.clone());
        before.save()?;
        let index = old.root.join("recent.json");
        fs::write(&index, b"[broken")?;
        let new = Store::in_support(tmp.path(), false);
        assert!(new.recent().is_err());
        let imported = new.open(example())?;
        assert!(imported.session.read_file_ids.contains(&id));
        assert_eq!(fs::read(index)?, b"[broken");
        assert_eq!(new.recent()?.len(), 1);
        Ok(())
    }
    #[test]
    fn upgrade_rejects_dangling_and_live_symlinks() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let old = base.join("Review Reader");
        let new = Store::in_support(base, false);
        fs::create_dir(base.join("other"))?;
        fs::write(base.join("other/recent.json"), "[]")?;
        symlink(base.join("other"), &old)?;
        assert!(new.upgrade_source().is_err());
        fs::remove_file(&old)?;
        fs::create_dir(&old)?;
        symlink(base.join("other/recent.json"), old.join("recent.json"))?;
        symlink(base.join("other"), old.join("Snapshots"))?;
        assert!(new.upgrade_source().is_err());
        fs::remove_file(old.join("recent.json"))?;
        fs::write(old.join("recent.json"), "[]")?;
        assert!(new.recent().is_err());
        assert!(new.upgrade().is_err());
        assert!(!new.root.exists());
        symlink(base.join("missing"), &new.root)?;
        assert!(new.upgrade_source().is_err());
        assert!(new.root.is_symlink());
        Ok(())
    }

    #[test]
    fn legacy_index_and_snapshots_reject_dangling_links_without_publishing() -> Result<()> {
        for name in ["Snapshots", "recent.json"] {
            let tmp = tempfile::tempdir()?;
            let base = tmp.path();
            let old = base.join("Review Reader");
            fs::create_dir(&old)?;
            if name == "Snapshots" {
                fs::write(old.join("recent.json"), "[]")?;
            }
            symlink(base.join("missing"), old.join(name))?;
            let new = Store::in_support(base, false);
            assert!(new.open(example()).is_err());
            assert!(!new.root.exists());
        }
        Ok(())
    }

    #[test]
    fn a_damaged_legacy_book_can_be_retried_without_blocking_others() -> Result<()> {
        for name in [".owned", "draft.json", "session.json"] {
            let tmp = tempfile::tempdir()?;
            let base = tmp.path();
            let old = Store::new(base.join("Review Reader"));
            let book = old.open(example())?;
            book.handoff()?;
            let key = &book.snapshot.manifest.snapshot_id;
            let bad = book.snapshot.folder.join(name);
            let backup = base.join("backup");
            fs::rename(&bad, &backup)?;
            symlink(base.join("missing"), &bad)?;
            let new = Store::in_support(base, false);
            assert!(new.open(&new.path(key)?).is_err());
            assert!(new.pending(key).exists());
            assert!(!new.path(key)?.exists());
            new.forget(key, false)?;
            assert!(new.recent()?.is_empty());
            fs::remove_file(&bad)?;
            fs::rename(&backup, &bad)?;
            new.open(example())?;
            assert!(!new.pending(key).exists());
            assert_eq!(new.recent()?.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn invalid_unrelated_legacy_snapshots_do_not_block_a_healthy_book() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let old = Store::new(base.join("Review Reader"));
        let book = old.open(example())?;
        let not_a_book = format!("s-{}", "0".repeat(64));
        symlink(base.join("missing"), old.snapshots().join(&not_a_book))?;
        let new = Store::in_support(base, false);
        let id = &book.snapshot.manifest.snapshot_id;
        new.open(&new.path(id)?)?;
        assert!(new.path(id)?.is_file());
        assert!(new.pending(&not_a_book).exists());
        assert!(new.open(&new.path(&not_a_book)?).is_err());
        Ok(())
    }

    #[test]
    fn removing_from_welcome_before_opening_does_not_modify_previous_book() -> Result<()> {
        for remove in [false, true] {
            let tmp = tempfile::tempdir()?;
            let base = tmp.path();
            let old = Store::new(base.join("Review Reader"));
            let mut book = old.open(example())?;
            let key = &book.snapshot.manifest.snapshot_id;
            book.session
                .read_file_ids
                .insert(book.snapshot.sorted[0].clone());
            book.save()?;
            let new = Store::in_support(base, false);
            new.forget(key, remove)?;
            assert!(new.recent()?.is_empty());
            assert_eq!(new.pending(key).is_file(), !remove);
            assert_eq!(
                new.open(example())?.session.read_file_ids.is_empty(),
                remove
            );
            assert_eq!(old.recent()?.len(), 1);
            assert_eq!(old.open(example())?.session.read_file_ids.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn invalid_migration_marker_cannot_remove_a_local_copy() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let new = Store::in_support(tmp.path(), false);
        let book = new.open(example())?;
        let key = &book.snapshot.manifest.snapshot_id;
        let marker = new.pending(key);
        fs::write(&marker, "corrupted")?;
        assert!(new.forget(key, true).is_err());
        assert!(new.path(key)?.is_file());
        fs::remove_file(&marker)?;
        symlink(tmp.path().join("missing"), &marker)?;
        assert!(new.forget(key, true).is_err());
        assert!(new.path(key)?.is_file());
        assert_eq!(new.recent()?.len(), 1);
        Ok(())
    }

    #[test]
    fn onboarding_marker_persists_without_blocking_legacy_upgrade() -> Result<()> {
        let fresh = tempfile::tempdir()?;
        let store = Store::new(fresh.path().join("ProUse"));
        assert!(!store.is_onboarded());
        store.mark_onboarded()?;
        assert!(store.is_onboarded());

        let legacy_base = tempfile::tempdir()?;
        let old = Store::in_support(legacy_base.path(), false);
        let old_store = Store::new(old.legacy.clone().unwrap());
        let mut book = old_store.open(example())?;
        book.session
            .read_file_ids
            .insert(book.snapshot.sorted[0].clone());
        book.save()?;
        let upgraded = Store::in_support(legacy_base.path(), false);
        assert!(upgraded.is_onboarded());
        upgraded.mark_onboarded()?;
        assert!(!upgraded.root.exists());
        assert_eq!(upgraded.recent()?.len(), 1);
        Ok(())
    }

    // The language choice must outlive a restart, a damaged file must not
    // pick a language, and saving must not block the legacy migration.
    #[test]
    fn language_persists_and_ignores_damage() -> Result<()> {
        use crate::i18n::Lang;
        let fresh = tempfile::tempdir()?;
        let store = Store::new(fresh.path().join("ProUse"));
        assert_eq!(store.language(), None);
        store.set_language(Lang::En)?;
        assert_eq!(Store::new(store.root.clone()).language(), Some(Lang::En));
        store.set_language(Lang::Zh)?;
        assert_eq!(store.language(), Some(Lang::Zh));
        fs::write(store.root.join("language"), "klingon")?;
        assert_eq!(store.language(), None);

        let legacy_base = tempfile::tempdir()?;
        let old = Store::in_support(legacy_base.path(), false);
        Store::new(old.legacy.clone().unwrap())
            .open(example())?
            .save()?;
        let upgraded = Store::in_support(legacy_base.path(), false);
        upgraded.set_language(Lang::En)?;
        assert!(!upgraded.root.exists());
        Ok(())
    }
}
