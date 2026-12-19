//! Version 2 is a transport format only. Recover the original file IDs
//! before checking plans, so a path draft resumes the same private snapshot.
use crate::{model::*, workspace};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LocalDraft {
    schema_version: u32,
    snapshot_id: String,
    title: String,
    source_label: String,
    before_label: String,
    after_label: String,
    files: Vec<Row>,
    plan: Plan,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    path: String,
    old_path: Option<String>,
    before: Option<(String, Option<u64>)>,
    after: Option<(String, Option<u64>)>,
}

enum Backing {
    Project(String),
    Stored { start: u64, len: u64 },
}
impl Backing {
    fn size(&self) -> Option<u64> {
        match self {
            Self::Project(_) => None,
            Self::Stored { len, .. } => Some(*len),
        }
    }
}
// A draft with larger historical content is emitted as a regular v1
// package instead. Bound individual allocations and aggregate import work.
const MAX_SEGMENT: u64 = 64 * 1024 * 1024;
const MAX_BASIS: u64 = 256 * 1024 * 1024;

pub(crate) struct Sources {
    root: File,
    package: File,
    total: u64,
    basis: Option<File>,
    spans: BTreeMap<String, Backing>,
}

fn link(value: &str, files: &[FileEntry]) -> Result<String> {
    let i = value.parse::<usize>().context("本地草稿文件序号无效")?;
    ensure!(i.to_string() == value, "文件序号格式错误");
    Ok(files.get(i).context("草稿引用了不存在的文件")?.id.clone())
}

impl LocalDraft {
    pub(crate) fn expand(self, package: &Path) -> Result<(Manifest, Sources)> {
        ensure!(self.schema_version == 2, "工作区草稿版本无效");
        ensure!(
            !package
                .components()
                .any(|p| p == std::path::Component::ParentDir),
            "草稿路径不能包含 .."
        );
        let package = std::path::absolute(package)?;
        let container = package.parent().context("缺少工作区目录")?;
        ensure!(
            container.file_name().is_some_and(|n| n == ".prouse")
                && package
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.starts_with('.') && relative(n)),
            "请在原项目的 .prouse 目录中打开轻量草稿"
        );
        let root = workspace::container_root(container)?;
        let mut plan = self.plan;
        // Lower bound for a valid row, counting only the file ID, one SHA
        // and the fixed field names. Check the exact JSON after normalization.
        let links: usize = plan
            .modules
            .iter()
            .map(|m| {
                m.file_ids.len()
                    + m.shared_reasons.len()
                    + m.focus
                        .iter()
                        .map(|q| 1 + q.related_file_ids.len())
                        .sum::<usize>()
            })
            .sum();
        let minimum = self
            .files
            .len()
            .saturating_mul(200)
            .saturating_add(links.saturating_mul(66));
        ensure!(minimum <= MAX_MANIFEST_BYTES, "草稿展开后超过 32 MiB");
        let mut spans: BTreeMap<String, Backing> = BTreeMap::new();
        let mut files = Vec::with_capacity(self.files.len());
        let mut total = 0u64;
        for row in self.files {
            ensure!(relative(&row.path), "工作区路径无效");
            ensure!(
                row.old_path.as_ref().is_none_or(|old| old != &row.path
                    && row.before.is_some()
                    && row.after.is_some()),
                "原路径仅用于重命名"
            );
            let old_path = row
                .before
                .as_ref()
                .map(|_| row.old_path.unwrap_or_else(|| row.path.clone()));
            let new_path = row.after.as_ref().map(|_| row.path);
            let kind = match (&old_path, &new_path) {
                (None, None) => anyhow::bail!("缺少文件的两个版本"),
                (None, Some(_)) => "added",
                (Some(_), None) => "deleted",
                (Some(a), Some(b)) if a == b => "modified",
                _ => "renamed",
            };
            let before_source = if row.before == row.after {
                &new_path
            } else {
                &old_path
            };
            for (pair, path) in [(&row.before, before_source), (&row.after, &new_path)] {
                let Some((h, size)) = pair else { continue };
                if let Some(prior) = spans.get(h) {
                    ensure!(prior.size() == *size, "同一内容的来源不一致");
                    continue;
                }
                let span = if let Some(n) = size {
                    ensure!(*n <= MAX_SEGMENT, "补充数据段过大，请使用完整包");
                    let start = total;
                    total = total.checked_add(*n).context("补充数据过大")?;
                    ensure!(total <= MAX_BASIS, "补充数据过大，请使用完整包");
                    Backing::Stored { start, len: *n }
                } else {
                    let relative = path.as_ref().context("文件路径缺失")?;
                    ensure!(workspace::path_source(relative), "不允许引用此工作区路径");
                    Backing::Project(relative.clone())
                };
                spans.insert(h.clone(), span);
            }
            let mut f = FileEntry {
                id: String::new(),
                old_path,
                new_path,
                kind: kind.into(),
                before_ref: row.before.map(|(h, _)| h),
                after_ref: row.after.map(|(h, _)| h),
            };
            f.id = f.key();
            files.push(f);
        }
        if !spans.values().any(|s| s.size().is_some()) {
            // A zero-byte stored version still needs an explicit empty supplement.
            ensure!(
                matches!(
                    package.join("basis.bin").symlink_metadata(),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound
                ),
                "轻量草稿存在未引用的补充文件"
            );
        }
        for m in &mut plan.modules {
            for key in &mut m.file_ids {
                *key = link(key, &files)?;
            }
            m.shared_reasons = std::mem::take(&mut m.shared_reasons)
                .into_iter()
                .map(|(k, v)| Ok((link(&k, &files)?, v)))
                .collect::<Result<_>>()?;
            for q in &mut m.focus {
                q.file_id = link(&q.file_id, &files)?;
                for key in &mut q.related_file_ids {
                    *key = link(key, &files)?;
                }
            }
        }
        let manifest = Manifest {
            schema_version: 1,
            snapshot_id: self.snapshot_id,
            title: self.title,
            source_label: self.source_label,
            before_label: self.before_label,
            after_label: self.after_label,
            files,
            plan,
        };
        ensure!(
            serde_json::to_vec(&manifest)?.len() <= MAX_MANIFEST_BYTES,
            "草稿展开后超过 32 MiB，无法保存"
        );
        Ok((
            manifest,
            Sources {
                root: open_dir(&root)?,
                package: open_dir(&package)?,
                total,
                basis: None,
                spans,
            },
        ))
    }
}

impl Sources {
    // As in the index, repeated hashes are resolved at their first occurrence.
    // The importer pins all validated bytes in its private library exactly once.
    pub(crate) fn load(&mut self, h: &str) -> Result<Vec<u8>> {
        let bytes = match self.spans.get(h).context("缺少文件来源")? {
            Backing::Stored { start, len: n } => {
                // Open the supplement only if a verified private copy is missing.
                if self.basis.is_none() {
                    let file = open_regular(&self.package, "basis.bin")
                        .context("缺少草稿的补充数据，请重新生成草稿")?;
                    ensure!(
                        file.metadata()?.len() == self.total,
                        "补充数据长度错误，请重新生成草稿"
                    );
                    self.basis = Some(file);
                }
                let f = self.basis.as_mut().context("补充数据缺失")?;
                f.seek(SeekFrom::Start(*start))?;
                let mut bytes = vec![0; *n as usize];
                f.read_exact(&mut bytes).context("补充数据已截断")?;
                bytes
            }
            Backing::Project(path) => workspace::read_relative(&self.root, path)
                .context("无法读取工作区文件，请在原项目中重新生成草稿")?,
        };
        ensure!(digest(&bytes) == h, "文件与生成时不一致，请重新生成草稿");
        Ok(bytes)
    }
}
