//! All user decisions are local. A plan never owns code or read flags.
use crate::{i18n::tr, model::*, scope::Scope, trf};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const FLAT: &str = "@all";
const DEFAULT_SIDEBAR: u16 = 210;
fn default_explorer() -> u16 {
    286
}
fn default_split() -> u16 {
    500
}

fn default_features_only() -> bool {
    true
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Draft,
    Modules,
    Flat,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    All,
}
impl Mark {
    pub fn of(ids: &[String], read: &Ids) -> Self {
        let n = ids.iter().filter(|id| read.contains(*id)).count();
        Self::of_counts(n, ids.len())
    }
    /// The checkbox represents completion only. Partial progress stays in the file count.
    pub fn of_counts(n: usize, total: usize) -> Self {
        if total > 0 && n == total {
            Self::All
        } else {
            Self::None
        }
    }
    pub fn symbol(self) -> &'static str {
        match self {
            Self::None => "",
            Self::All => "✓",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Delta {
    pub ids: Vec<String>,
    pub new_value: bool,
    pub affected: Vec<String>,
}
impl Delta {
    pub fn summary(&self) -> String {
        let groups = if self.affected.is_empty() {
            tr("按文件", "by file").to_owned()
        } else {
            self.affected.join(tr("、", ", "))
        };
        trf!(
            "{} {} 个文件 · {}",
            "{} {} file(s) · {}",
            if self.new_value {
                tr("标为已读", "Marked read")
            } else {
                tr("取消已读", "Marked unread")
            },
            self.ids.len(),
            groups
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub snapshot_id: String,
    pub draft: Plan,
    pub confirmed: Option<Plan>,
    pub mode: Mode,
    #[serde(default = "default_features_only")]
    pub features_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hidden_module: Option<String>,
    pub selected: String,
    pub last_module: String,
    pub collapsed: Ids,
    pub read_file_ids: Ids,
    pub positions: BTreeMap<String, BTreeMap<String, usize>>,
    pub candidate: Option<Plan>,
    pub known: Ids,
    pub serial: u64,
    pub sidebar: u16,
    #[serde(default)]
    pub sidebar_sized: bool,
    #[serde(default)]
    pub explorer_sized: bool,
    #[serde(default = "default_explorer")]
    pub explorer: u16,
    #[serde(default = "default_split")]
    pub split: u16,
    // Local selection only. Never imported from a package or its plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<std::path::PathBuf>,
    pub hidden: bool,
    pub font: u8,
    pub dark: Option<bool>,
    resume: Option<Mode>,
    backup: Option<Plan>,
    undo: Vec<Plan>,
    redo: Vec<Plan>,
    read_undo: Vec<Delta>,
}
fn push_bounded<T>(to: &mut Vec<T>, v: T) {
    if to.len() >= 48 {
        to.remove(0);
    }
    to.push(v);
}
impl Session {
    pub fn initial(s: &Snapshot) -> Self {
        let draft = s.manifest.plan.clone();
        let selected = draft
            .modules
            .first()
            .map(|g| g.id.clone())
            .unwrap_or_default();
        let serial = draft.revision;
        let mut session = Self {
            snapshot_id: s.manifest.snapshot_id.clone(),
            known: Ids::from([fingerprint(&draft)]),
            last_module: selected.clone(),
            selected,
            draft,
            confirmed: None,
            mode: Mode::Draft,
            features_only: default_features_only(),
            hidden_module: None,
            collapsed: Ids::new(),
            read_file_ids: Ids::new(),
            positions: BTreeMap::new(),
            candidate: None,
            resume: None,
            backup: None,
            undo: vec![],
            redo: vec![],
            read_undo: vec![],
            serial,
            sidebar: DEFAULT_SIDEBAR,
            sidebar_sized: false,
            explorer_sized: false,
            explorer: default_explorer(),
            split: default_split(),
            workspace: None,
            hidden: false,
            font: 13,
            dark: None,
        };
        session.align_scope(s);
        session.hidden_module = None; // The initial selection was automatic.
        session
    }

    pub fn scope<'a>(&self, snap: &'a Snapshot) -> &'a Scope {
        if self.features_only {
            &snap.features
        } else {
            &crate::scope::ALL
        }
    }

    /// Keep a valid module or the intentional unassigned-files view. Never auto-open code.
    pub fn align_scope(&mut self, snap: &Snapshot) {
        if self.mode == Mode::Flat {
            return;
        }
        let scope = self.scope(snap);
        if !scope.active()
            && let Some(previous) = self.hidden_module.take()
            && self.plan().group(&previous).is_some()
        {
            self.select(&previous);
            return;
        }
        if self.current().is_some_and(|m| scope.show_group(m))
            || (self.mode == Mode::Draft
                && self.selected.is_empty()
                && !self.draft.coverage_in(snap, scope).missing.is_empty())
        {
            return;
        }
        let id = self
            .plan()
            .modules
            .iter()
            .find(|m| scope.show_group(m))
            .map(|m| m.id.clone())
            .unwrap_or_default();
        if self.selected != id {
            let hidden = self.current().map(|m| m.id.clone());
            self.select(&id);
            self.hidden_module = hidden;
        }
    }

    /// The reading scope sets the batch boundary. Search and unread-only only narrow navigation.
    pub fn mark_targets(&self, snap: &Snapshot, key: &str) -> Vec<String> {
        let files = match self.mode {
            Mode::Flat if key == FLAT => &snap.sorted,
            Mode::Modules => match self.plan().group(key) {
                Some(m) => &m.file_ids,
                None => return vec![],
            },
            _ => return vec![],
        };
        self.scope(snap).files(files).into_owned()
    }

    pub fn reset_sidebar(&mut self, right: bool) {
        if right {
            self.explorer = default_explorer();
            self.explorer_sized = false;
        } else {
            self.sidebar = DEFAULT_SIDEBAR;
            self.sidebar_sized = false;
        }
    }
    pub fn can_undo_in(&self, scope: &Scope) -> bool {
        if !scope.active() {
            return self.can_undo();
        }
        self.mode != Mode::Draft
            && self
                .read_undo
                .last()
                .is_some_and(|delta| delta.ids.iter().all(|id| scope.includes(id)))
    }

    pub fn validate(&mut self, s: &Snapshot) -> Result<()> {
        ensure!(
            self.snapshot_id == s.manifest.snapshot_id,
            "进度与快照不匹配"
        );
        ensure!(
            self.read_file_ids.iter().all(|id| s.file(id).is_some()),
            "进度含未知文件 ID"
        );
        self.draft.validate_refs(s)?;
        // Reject invalid entries before a later undo can reintroduce them.
        for p in self
            .undo
            .iter_mut()
            .chain(&mut self.redo)
            .chain(&mut self.backup)
        {
            p.validate_refs(s)?;
        }
        self.read_undo
            .retain(|d| d.ids.iter().all(|id| s.file(id).is_some()));
        if let Some(p) = &mut self.confirmed {
            p.validate_refs(s)?;
            ensure!(p.readable(s), "已确认方案不完整");
        }
        if let Some(p) = &mut self.candidate {
            p.validate_refs(s)?;
        }
        ensure!(
            (self.mode != Mode::Modules && self.resume != Some(Mode::Modules))
                || self.confirmed.is_some(),
            "找不到已确认版本"
        );
        ensure!((10..=24).contains(&self.font), "无效字号");
        self.sidebar = self.sidebar.clamp(158, 400);
        self.explorer = self.explorer.clamp(198, 520);
        self.split = self.split.clamp(150, 850);
        self.align_scope(s);
        Ok(())
    }
    pub fn plan(&self) -> &Plan {
        if self.mode == Mode::Draft {
            &self.draft
        } else {
            self.confirmed.as_ref().unwrap_or(&self.draft)
        }
    }
    pub fn current(&self) -> Option<&Module> {
        self.plan().group(&self.selected)
    }
    pub fn key(&self) -> &str {
        if self.mode == Mode::Flat {
            FLAT
        } else {
            &self.selected
        }
    }
    pub fn position(&self, file: &str) -> Option<usize> {
        self.positions.get(self.key())?.get(file).copied()
    }
    pub fn save_position(&mut self, file: &str, row: usize) {
        self.positions
            .entry(self.key().into())
            .or_default()
            .insert(file.into(), row);
    }
    pub fn select(&mut self, id: &str) {
        // A deliberate navigation supersedes an automatic fallback from a hidden group.
        self.hidden_module = None;
        self.selected = id.into();
        if self.mode == Mode::Modules {
            self.last_module = id.into();
            self.collapsed.remove(id);
        }
    }
    pub fn select_valid(&mut self) {
        self.hidden_module = None;
        // Empty selection is also the explicit unassigned-files pane.
        // align_scope has the snapshot needed to check if anything remains.
        if self.mode == Mode::Draft && self.selected.is_empty() {
            return;
        }
        if self.current().is_none() {
            self.selected = self
                .plan()
                .modules
                .first()
                .map(|m| m.id.clone())
                .unwrap_or_default();
        }
    }
    pub fn candidate_is_stale(&self) -> bool {
        self.candidate.as_ref().is_some_and(|c| {
            c.revision <= self.draft.revision || c.parent_revision != Some(self.draft.revision)
        })
    }
    pub fn receive(&mut self, plan: Plan) {
        let stale = plan.revision <= self.draft.revision
            || plan.parent_revision != Some(self.draft.revision);
        if let Some(current) = &self.candidate
            && !self.candidate_is_stale()
            && (stale || plan.revision <= current.revision)
        {
            return;
        }
        if self.known.insert(fingerprint(&plan))
            && plan != self.draft
            && self.confirmed.as_ref() != Some(&plan)
        {
            self.candidate = Some(plan);
        }
    }
    pub fn accept_candidate(&mut self, s: &Snapshot) -> Result<()> {
        ensure!(!self.candidate_is_stale(), "候选未基于当前草案，只能预览");
        // Keep both versions intact even if applying a new revision fails.
        let mut next = self.clone();
        let plan = next.candidate.take().context("没有新候选")?;
        if next.mode != Mode::Draft {
            next.adjust();
        }
        next.change(s, |draft| {
            *draft = plan;
            Ok(())
        })?;
        *self = next;
        Ok(())
    }
    pub fn change(&mut self, s: &Snapshot, f: impl FnOnce(&mut Plan) -> Result<()>) -> Result<()> {
        ensure!(self.mode == Mode::Draft, "先进入调整方案");
        let mut next = self.draft.clone();
        f(&mut next)?;
        if !next.modules.is_empty() {
            next.prefer_flat = false;
        }
        next.validate_refs(s)?;
        if next == self.draft {
            return Ok(());
        }
        self.serial = self
            .serial
            .max(next.revision)
            .checked_add(1)
            .context("修订号过大")?;
        next.parent_revision = Some(self.draft.revision);
        next.revision = self.serial;
        push_bounded(&mut self.undo, std::mem::replace(&mut self.draft, next));
        self.redo.clear();
        self.select_valid();
        self.align_scope(s);
        // An automatically selected group in a replacement plan is not a user choice.
        self.hidden_module = None;
        Ok(())
    }
    pub fn can_undo(&self) -> bool {
        if self.mode == Mode::Draft {
            !self.undo.is_empty()
        } else {
            !self.read_undo.is_empty()
        }
    }
    pub fn can_redo(&self) -> bool {
        self.mode == Mode::Draft && !self.redo.is_empty()
    }
    pub fn undo(&mut self) {
        if self.mode == Mode::Draft {
            if let Some(old) = self.undo.pop() {
                push_bounded(&mut self.redo, std::mem::replace(&mut self.draft, old));
                self.select_valid();
            }
        } else if let Some(delta) = self.read_undo.pop() {
            for id in delta.ids {
                if delta.new_value {
                    self.read_file_ids.remove(&id);
                } else {
                    self.read_file_ids.insert(id);
                }
            }
        }
    }
    pub fn redo(&mut self) {
        if self.mode == Mode::Draft
            && let Some(next) = self.redo.pop()
        {
            push_bounded(&mut self.undo, std::mem::replace(&mut self.draft, next));
            self.select_valid();
        }
    }
    pub fn confirm(&mut self, s: &Snapshot) -> Result<()> {
        self.draft.validate_refs(s)?;
        if let Some((_, error)) = self.draft.errors(s).first() {
            anyhow::bail!("{error}");
        }
        ensure!(!self.draft.modules.is_empty(), "当前没有模块");
        self.confirmed = Some(self.draft.clone());
        self.resume = None;
        self.backup = None;
        self.mode = Mode::Modules;
        self.undo.clear();
        self.redo.clear();
        let id = self
            .draft
            .modules
            .iter()
            .find(|m| self.scope(s).show_group(m))
            .map(|m| m.id.clone())
            .unwrap_or_default();
        self.select(&id);
        Ok(())
    }
    pub fn flat(&mut self) {
        // Keep the edited draft and last confirmation separately. A later
        // adjustment must return to this view, never a stale editor backup.
        self.resume = None;
        self.backup = None;
        self.undo.clear();
        self.redo.clear();
        self.hidden_module = None;
        self.mode = Mode::Flat;
    }
    pub fn modules(&mut self) {
        if self.confirmed.is_some() {
            self.mode = Mode::Modules;
            self.selected = self.last_module.clone();
            self.select_valid();
        }
    }
    pub fn adjust(&mut self) {
        if self.mode == Mode::Draft {
            return;
        }
        if self.resume.is_none() {
            self.resume = Some(self.mode);
            self.backup = Some(self.draft.clone());
        }
        self.mode = Mode::Draft;
        self.select_valid();
    }
    pub fn cancel_available(&self) -> bool {
        self.resume.is_some()
    }
    pub fn cancel(&mut self) {
        if let Some(previous) = self.resume.take() {
            self.mode = previous;
            if let Some(backup) = self.backup.take() {
                self.draft = backup;
            }
            self.selected = self.last_module.clone();
            self.select_valid();
            self.undo.clear();
            self.redo.clear();
        }
    }
    pub fn effect(&self, files: &[String]) -> Delta {
        let new_value = Mark::of(files, &self.read_file_ids) != Mark::All;
        let ids: Vec<_> = files
            .iter()
            .filter(|f| self.read_file_ids.contains(*f) != new_value)
            .cloned()
            .collect();
        let affected = self
            .plan()
            .modules
            .iter()
            .filter(|m| ids.iter().any(|f| m.contains(f)))
            .map(|m| m.title.clone())
            .collect();
        Delta {
            new_value,
            ids,
            affected,
        }
    }
    pub fn toggle(&mut self, files: &[String]) -> Delta {
        let d = self.effect(files);
        if !d.ids.is_empty() && self.mode != Mode::Draft {
            for f in &d.ids {
                if d.new_value {
                    self.read_file_ids.insert(f.clone());
                } else {
                    self.read_file_ids.remove(f);
                }
            }
            push_bounded(&mut self.read_undo, d.clone());
        }
        d
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Move,
    Share,
    Remove,
}
impl Plan {
    // When moving a file, keep checks anchored on that file and retain
    // secondary links only to files present in the new scope.
    fn move_guidance(from: &Module, to: &mut Module, moved: &Ids) {
        for check in from.focus.iter().filter(|q| moved.contains(&q.file_id)) {
            let mut item = check.clone();
            item.related_file_ids.retain(|id| to.contains(id));
            if let Some(other) = to.focus.iter_mut().find(|q| {
                q.file_id == item.file_id
                    && q.target() == item.target()
                    && q.question == item.question
                    && q.rationale == item.rationale
                    && q.symbol == item.symbol
            }) {
                for linked in item.related_file_ids {
                    if !other.related_file_ids.contains(&linked) {
                        other.related_file_ids.push(linked);
                    }
                }
                continue;
            }
            let mut i = to.focus.len();
            while to.focus.iter().any(|q| q.id == item.id) {
                i += 1;
                item.id = format!("q-{i}");
            }
            to.focus.push(item);
        }
        for id in moved {
            if let Some(why) = from.shared_reasons.get(id) {
                to.shared_reasons
                    .entry(id.clone())
                    .and_modify(|s| {
                        for part in why.split(" / ").filter(|part| !part.trim().is_empty()) {
                            if !s.split(" / ").any(|old| old == part) {
                                if !s.is_empty() {
                                    s.push_str(" / ");
                                }
                                s.push_str(part);
                            }
                        }
                    })
                    .or_insert(why.clone());
            }
        }
    }
    pub fn transfer(&mut self, from: &str, to: &str, files: &Ids, kind: Transfer) -> Result<()> {
        ensure!(!files.is_empty(), "请先选择文件");
        if kind != Transfer::Remove {
            ensure!(from != to, "请选择不同的目标模块");
            let source = if kind == Transfer::Move && !from.is_empty() {
                self.group(from).cloned()
            } else {
                None
            };
            let target = self.group_mut(to).context("找不到目标模块")?;
            for f in files {
                target.add(f);
            }
            if let Some(src) = source {
                Self::move_guidance(&src, target, files);
            }
        }
        if !from.is_empty() && kind != Transfer::Share {
            let src = self.group_mut(from).context("找不到原模块")?;
            for f in files {
                src.remove(f);
            }
        }
        Ok(())
    }
    pub fn split(&mut self, from: &str, mut fresh: Module, files: &Ids, keep: &Ids) -> Result<()> {
        ensure!(!files.is_empty(), "拆分至少需要一个文件");
        ensure!(keep.is_subset(files), "共享引用不在所选范围内");
        let i = self
            .modules
            .iter()
            .position(|m| m.id == from)
            .context("找不到原模块")?;
        let src = &mut self.modules[i];
        ensure!(
            files.iter().all(|f| src.contains(f)),
            "拆分文件不属于原模块"
        );
        fresh.file_ids = src
            .file_ids
            .iter()
            .filter(|id| files.contains(*id))
            .cloned()
            .collect();
        fresh.source_ids = src.source_ids.clone();
        Self::move_guidance(src, &mut fresh, &files.difference(keep).cloned().collect());
        fresh.pending = true;
        for f in files.difference(keep) {
            src.remove(f);
        }
        self.modules.insert(i + 1, fresh);
        Ok(())
    }
    pub fn union_stats(&self, ids: &Ids) -> (usize, usize) {
        let mut seen = HashSet::new();
        let mut duplicate = HashSet::new();
        for f in self
            .modules
            .iter()
            .filter(|m| ids.contains(&m.id))
            .flat_map(|m| &m.file_ids)
        {
            if !seen.insert(f) {
                duplicate.insert(f);
            }
        }
        (seen.len(), duplicate.len())
    }
    pub fn merge(&mut self, ids: &Ids, mut fresh: Module) -> Result<()> {
        ensure!(
            ids.len() >= 2 && ids.iter().all(|id| self.group(id).is_some()),
            "请选择至少两个模块"
        );
        let first = self
            .modules
            .iter()
            .position(|m| ids.contains(&m.id))
            .context("找不到要合并的模块")?;
        for g in self.modules.iter().filter(|m| ids.contains(&m.id)) {
            for f in &g.file_ids {
                fresh.add(f);
            }
            for s in &g.source_ids {
                if !fresh.source_ids.contains(s) {
                    fresh.source_ids.push(s.clone());
                }
            }
            Self::move_guidance(g, &mut fresh, &g.file_ids.iter().cloned().collect());
        }
        fresh.pending = true;
        self.modules.retain(|m| !ids.contains(&m.id));
        self.modules.insert(first, fresh);
        Ok(())
    }
    pub fn shift(&mut self, id: &str, dir: isize) -> Result<()> {
        let at = self
            .modules
            .iter()
            .position(|m| m.id == id)
            .context("模块已移除")?;
        let next = at.saturating_add_signed(dir).min(self.modules.len() - 1);
        self.modules.swap(at, next);
        Ok(())
    }
}

/// UI holds only the latest selection. Any module change invalidates in-flight file loads.
#[derive(Default, Debug, Clone)]
pub struct Selection {
    pub file: Option<String>,
    generation: u64,
}
impl Selection {
    pub fn set(&mut self, file: Option<String>) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.file = file;
        self.generation
    }
    pub fn accepts(&self, request: u64) -> bool {
        self.file.is_some() && self.generation == request
    }
}
