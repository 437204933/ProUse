use super::explorer::{Glyph, glyph};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FormMode {
    Edit,
    New,
    Split,
    Merge,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    General,
    Look,
    Keys,
    Updates,
}
type Field = Entity<InputState>;
#[derive(Clone, Debug)]
pub(super) struct ForgetTarget {
    pub(super) snapshot_id: Option<String>,
    pub(super) title: String,
    pub(super) files: Option<usize>,
    pub(super) draft_path: Option<PathBuf>,
    pub(super) remove_draft: bool,
}
pub(super) enum Dialog {
    Forget(ForgetTarget),
    Display,
    Settings(Section),
    Tree,
    Drafts(workspace::Drafts),
    Integrations {
        source: Option<prouse::integrations::SourceApp>,
        items: Vec<prouse::integrations::ExternalWorkspace>,
        notes: Vec<String>,
        loading: bool,
    },
    Onboarding {
        step: u8,
    },
    Category {
        snapshot_id: String,
        plan_title: String,
        field: Field,
    },
    CategorySwitch {
        category: String,
        items: Vec<category::CategoryItem>,
    },
    Feature([Field; 2]),
    Rank,
    Reset,
    DeleteGroup,
    Sources,
    Candidate,
    Handoff(String),
    Mark(Vec<String>),
    Transfer(Transfer, String),
    Form {
        mode: FormMode,
        fields: [Field; 4],
        importance: String,
        keep: Ids,
    },
    Focus {
        file: String,
        question_id: Option<String>,
        fields: [Field; 4],
        side: String,
    },
    Owners(String, Field),
}

fn input(w: &mut Window, cx: &mut Context<Reader>, value: &str, hint: &'static str) -> Field {
    let initial = value.replace(['\r', '\n'], " ");
    cx.new(|cx| {
        InputState::new(w, cx)
            .validate(|text, _| !text.contains(['\n', '\r']))
            .placeholder(hint)
            .default_value(initial)
    })
}
fn text(field: &Field, cx: &App) -> String {
    field.read(cx).value().trim().to_string()
}
fn field(caption: &'static str, state: &Field, p: Palette) -> Div {
    col()
        .flex_none()
        .gap_1()
        .child(strong(caption, p.weak, 12.))
        .child(Input::new(state))
}
fn decision(yes: bool) -> Kind {
    if yes { Kind::On } else { Kind::Normal }
}
fn sentence(group: &Module) -> String {
    trf!(
        "{}  ·  重要性 {}  ·  {} 个文件",
        "{}  ·  importance {}  ·  {} file(s)",
        group.title,
        rank(&group.importance),
        group.file_ids.len()
    )
}
impl Reader {
    pub(super) fn feature_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .session()
            .plan()
            .modules
            .iter()
            .find(|m| self.merge_groups.contains(&m.id))
            .and_then(|m| m.feature.as_ref())
            .cloned()
            .unwrap_or_default();
        self.dialog(Dialog::Feature([
            input(
                w,
                cx,
                &current.title,
                tr("例如  订单支付", "e.g.  Order payment"),
            ),
            input(
                w,
                cx,
                &current.summary,
                tr(
                    "一句话描述该功能能做什么",
                    "One sentence on what this feature does",
                ),
            ),
        ]));
    }
    pub(super) fn form(&mut self, mode: FormMode, w: &mut Window, cx: &mut Context<Self>) {
        let blank = Module::default();
        let m = if mode == FormMode::Edit {
            self.session().current().unwrap_or(&blank)
        } else {
            &blank
        };
        let fields = [
            input(
                w,
                cx,
                &m.title,
                tr("用行为或结果命名", "Name it by behavior or outcome"),
            ),
            input(
                w,
                cx,
                &m.purpose,
                tr("触发条件与结果", "Trigger and outcome"),
            ),
            input(
                w,
                cx,
                &m.scope,
                tr(
                    "包含的行为和明确排除的范围",
                    "Behaviors included and explicitly excluded",
                ),
            ),
            input(
                w,
                cx,
                &m.reason,
                tr(
                    "变化的影响、风险与恢复成本",
                    "Impact, risk, and recovery cost of the change",
                ),
            ),
        ];
        let importance = m.importance.clone();
        let first = fields[0].clone();
        self.dialog(Dialog::Form {
            mode,
            fields,
            importance,
            keep: Ids::new(),
        });
        cx.on_next_frame(w, move |_, w, cx| first.update(cx, |f, cx| f.focus(w, cx)));
    }
    pub(super) fn owners(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let why = self
            .session()
            .current()
            .and_then(|g| g.shared_reasons.get(id))
            .cloned()
            .unwrap_or_default();
        self.dialog(Dialog::Owners(
            id.into(),
            input(
                w,
                cx,
                &why,
                tr("在这个模块里为什么要读它？", "Why read it in this module?"),
            ),
        ));
    }
    pub(super) fn focus_form(
        &mut self,
        id: &str,
        question_id: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.session().current();
        let q = if let Some(key) = question_id {
            let Some(q) =
                current.and_then(|m| m.focus.iter().find(|q| q.id == key && q.file_id == id))
            else {
                self.toast(
                    tr(
                        "检查点已更新，请重新打开",
                        "Checkpoint was updated. Reopen it",
                    ),
                    cx,
                );
                return;
            };
            q.clone()
        } else {
            Focus::default()
        };
        let default = if self.snap().meta(id, 1).is_none() {
            "before"
        } else {
            "after"
        };
        let fields = [
            input(
                w,
                cx,
                &q.question,
                tr("需要核对什么行为？", "What behavior needs checking?"),
            ),
            input(w, cx, &q.rationale, tr("为什么要核对？", "Why check it?")),
            input(
                w,
                cx,
                &q.line.map(|n| n.to_string()).unwrap_or_default(),
                tr(
                    "从 1 起，留空即待补充",
                    "Starts at 1; leave empty to fill in later",
                ),
            ),
            input(
                w,
                cx,
                q.symbol.as_deref().unwrap_or(""),
                tr("函数或符号名，可选", "Function or symbol name, optional"),
            ),
        ];
        self.dialog(Dialog::Focus {
            file: id.into(),
            question_id: question_id.map(str::to_string),
            fields,
            side: q.side.unwrap_or_else(|| default.into()),
        });
    }
    pub(super) fn transfer(&mut self, kind: Transfer) {
        let current = self.session().selected.clone();
        let to = self
            .session()
            .draft
            .modules
            .iter()
            .find(|g| g.id != current)
            .map(|g| g.id.clone())
            .unwrap_or_default();
        self.dialog(Dialog::Transfer(kind, to));
    }
    fn save_form(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(Dialog::Form {
            mode,
            fields,
            importance,
            keep,
        }) = &self.dialog
        else {
            return Ok(());
        };
        let [title, purpose, scope, reason] = fields.each_ref().map(|f| text(f, cx));
        let mode = *mode;
        let keep = keep.clone();
        let importance = importance.clone();
        ensure!(
            valid_title(&title),
            tr(
                "请输入 1 到 64 个字符的单行模块名称，包含文字或数字",
                "Enter a single-line module name of 1 to 64 characters containing letters or digits"
            )
        );
        ensure!(
            matches!(importance.as_str(), "high" | "medium" | "low"),
            tr("请选择重要性", "Choose an importance")
        );
        let from = self.session().selected.clone();
        let selected = self.chosen.clone();
        let merge = self.merge_groups.clone();
        let mut fresh = Module {
            title,
            purpose,
            scope,
            importance,
            reason,
            ..Default::default()
        };
        let plan = &self.session().draft;
        let mut serial = self.session().serial.saturating_add(1);
        fresh.id = if mode == FormMode::Edit {
            from.clone()
        } else {
            loop {
                let key = format!("local-{serial}");
                if plan.group(&key).is_none() {
                    break key;
                }
                serial = serial
                    .checked_add(1)
                    .context(tr("无法生成模块标识", "Cannot generate a module ID"))?;
            }
        };
        ensure!(
            !plan.modules.iter().any(|m| m.id != fresh.id
                && display_name(&m.title) == display_name(&fresh.title)
                && !(mode == FormMode::Merge && merge.contains(&m.id))),
            tr("已有同名模块", "A module with this name already exists")
        );
        let select = fresh.id.clone();
        if self.edit(cx, move |p| {
            match mode {
                FormMode::Edit => {
                    let m = p
                        .group_mut(&from)
                        .context(tr("模块不存在", "Module does not exist"))?;
                    m.title = fresh.title;
                    m.purpose = fresh.purpose;
                    m.scope = fresh.scope;
                    m.importance = fresh.importance;
                    m.reason = fresh.reason;
                    m.pending = false;
                }
                FormMode::New => p.modules.push(fresh),
                FormMode::Split => p.split(&from, fresh, &selected, &keep)?,
                FormMode::Merge => p.merge(&merge, fresh)?,
            }
            Ok(())
        }) {
            self.module(&select, cx);
        }
        Ok(())
    }
    fn save_focus(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(Dialog::Focus {
            file,
            question_id,
            fields,
            side,
        }) = &self.dialog
        else {
            return Ok(());
        };
        let [question, rationale, num, symbol] = fields.each_ref().map(|f| text(f, cx));
        ensure!(
            !question.is_empty(),
            tr("请填写核查问题", "Enter the checkpoint question")
        );
        let line = if num.is_empty() {
            None
        } else {
            Some(num.parse::<i64>().context(tr(
                "请填写原文件的正整数行号",
                "Enter a positive line number from the original file",
            ))?)
        };
        let owner = self.session().selected.clone();
        let m = self
            .session()
            .current()
            .context(tr("模块已移除", "Module was removed"))?;
        let original = question_id
            .as_ref()
            .map(|key| {
                m.focus
                    .iter()
                    .find(|q| &q.id == key && q.file_id == *file)
                    .context(tr("检查点已移除", "Checkpoint was removed"))
            })
            .transpose()?;
        let editing = original.is_some();
        let mut serial = m.focus.len() + 1;
        while m.focus.iter().any(|q| q.id == format!("q-{serial}")) {
            serial += 1;
        }
        let id = original
            .map(|q| q.id.clone())
            .unwrap_or_else(|| format!("q-{serial}"));
        let focus = Focus {
            id,
            file_id: file.clone(),
            related_file_ids: original
                .map(|q| q.related_file_ids.clone())
                .unwrap_or_default(),
            question,
            rationale,
            side: line.map(|_| side.clone()),
            line,
            symbol: (!symbol.is_empty()).then_some(symbol),
        };
        ensure!(
            line.is_none() || self.snap().valid(&focus),
            tr(
                "该侧无法定位到这一行。可清空行号并保留问题。",
                "That line cannot be located on this side. Clear the line number to keep the question."
            )
        );
        self.edit(cx, |p| {
            let m = p
                .group_mut(&owner)
                .context(tr("找不到本模块", "Module not found"))?;
            if editing {
                let old = m
                    .focus
                    .iter_mut()
                    .find(|q| q.id == focus.id)
                    .context(tr("检查点已移除", "Checkpoint was removed"))?;
                *old = focus;
            } else {
                m.focus.push(focus);
            }
            Ok(())
        });
        Ok(())
    }
    fn primary(
        &self,
        title: &'static str,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) -> Result<()> + 'static,
    ) -> Stateful<Div> {
        self.btn("proceed", title, Kind::Primary, cx, move |v, w, cx| {
            if let Err(e) = act(v, w, cx) {
                v.validation = format!("{e:#}");
            }
        })
    }
    fn render_form(
        &self,
        mode: FormMode,
        fields: &[Field; 4],
        importance: &str,
        keep: &Ids,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let mut d = col()
            .gap_3()
            .child(field(tr("名称", "Name"), &fields[0], p))
            .child(field(tr("变更目的", "Purpose"), &fields[1], p))
            .child(field(tr("阅读范围", "Scope"), &fields[2], p))
            .child(
                row()
                    .gap_2()
                    .child(strong(tr("重要性", "Importance"), p.weak, 12.))
                    .children(["high", "medium", "low"].into_iter().enumerate().map(
                        |(i, level)| {
                            self.btn(
                                ("importance", i),
                                rank(level),
                                decision(importance == level),
                                cx,
                                move |v, _, _| {
                                    if let Some(Dialog::Form { importance, .. }) = &mut v.dialog {
                                        *importance = level.into();
                                    }
                                },
                            )
                        },
                    )),
            )
            .child(field(
                tr("重要性理由", "Importance rationale"),
                &fields[3],
                p,
            ));
        if mode == FormMode::Split {
            let source = self.session().current().unwrap();
            let left = source.file_ids.len().saturating_sub(self.chosen.len()) + keep.len();
            d = d
                .child(label(
                    trf!("选中 {} 个文件，原模块还剩 {left} 个。检查点随主文件移动，跨组关联会解除。", "{} file(s) selected; {left} remain in the original module. Checkpoints move with their primary file; cross-module links are removed.",
                        self.chosen.len()
                    ),
                    p.weak,
                    13.,
                ))
                .child(strong(tr("在原模块也保留的文件", "Files also kept in the original module"), p.text, 13.));
            for (i, f) in self.chosen.iter().enumerate() {
                let file = f.clone();
                d = d.child(self.btn(
                    ("keep", i),
                    self.snap().file(f).map_or("", FileEntry::path).to_string(),
                    decision(keep.contains(f)),
                    cx,
                    move |v, _, _| {
                        if let Some(Dialog::Form { keep, .. }) = &mut v.dialog
                            && !keep.remove(&file)
                        {
                            keep.insert(file.clone());
                        }
                    },
                ));
            }
        }
        if mode == FormMode::Merge {
            let (n, repeated) = self.session().draft.union_stats(&self.merge_groups);
            d=d.child(label(trf!("将 {} 个模块合为一组，保留 {n} 个文件、去重 {repeated} 个重复文件。其它归属不变，无新增漏项。", "Merges {} modules into one, keeping {n} file(s) and dropping {repeated} duplicate(s). Other ownership is unchanged; nothing is left out.",self.merge_groups.len()),p.weak,13.));
            for m in self
                .session()
                .draft
                .modules
                .iter()
                .filter(|m| self.merge_groups.contains(&m.id))
            {
                d = d.child(label(sentence(m), p.text, 13.));
            }
        }
        d
    }
    fn transfer_detail(&self, kind: Transfer, to: &str, cx: &Context<Self>) -> Div {
        let p = self.p;
        let plan = &self.session().draft;
        let mut area = col().gap_2().child(label(
            trf!("已选 {} 个文件", "{} file(s) selected", self.chosen.len()),
            p.text,
            14.,
        ));
        if kind == Transfer::Move && !self.session().selected.is_empty() {
            area = area.child(label(
                tr(
                    "检查点随主文件移动，跨组关联会解除。",
                    "Checkpoints move with their primary file; cross-module links are removed.",
                ),
                p.weak,
                13.,
            ));
        } else if kind == Transfer::Remove
            && let Some(group) = self.session().current()
        {
            let n = group
                .focus
                .iter()
                .filter(|q| self.chosen.contains(&q.file_id))
                .count();
            let notes = group
                .shared_reasons
                .keys()
                .filter(|id| self.chosen.contains(*id))
                .count();
            area = area.child(label(
                trf!("本组将移除 {n} 个检查点和 {notes} 条共享说明，可按 ⌘Z 撤销。", "This removes {n} checkpoint(s) and {notes} shared note(s) from the module. Press ⌘Z to undo."),
                p.warn,
                13.,
            ));
        }
        if kind != Transfer::Remove {
            let mut count = 0;
            for (i, m) in plan
                .modules
                .iter()
                .enumerate()
                .filter(|(_, m)| m.id != self.session().selected)
            {
                let id = m.id.clone();
                count += 1;
                area = area.child(self.btn(
                    ("dest", i),
                    sentence(m),
                    decision(m.id == to),
                    cx,
                    move |v, _, _| {
                        if let Some(Dialog::Transfer(_, to)) = &mut v.dialog {
                            *to = id.clone();
                        }
                    },
                ));
            }
            if count == 0 {
                return area.child(label(
                    tr("请先新建一个目标模块。", "Create a target module first."),
                    p.warn,
                    13.,
                ));
            }
        }
        let mut next = plan.clone();
        let _ = next.transfer(&self.session().selected, to, &self.chosen, kind);
        let c = next.coverage(self.snap());
        area = area.child(strong(
            trf!(
                "调整后 · {} 个待归类",
                "After the change · {} unassigned",
                c.missing.len()
            ),
            if c.missing.is_empty() { p.good } else { p.warn },
            14.,
        ));
        for id in &self.chosen {
            let names = next
                .modules
                .iter()
                .filter(|m| m.contains(id))
                .map(|m| m.title.as_str())
                .collect::<Vec<_>>();
            area = area.child(label(
                format!(
                    "{} → {}",
                    self.snap().file(id).map_or("", FileEntry::path),
                    if names.is_empty() {
                        tr("待归类", "Unassigned").into()
                    } else {
                        names.join("、")
                    }
                ),
                p.weak,
                13.,
            ));
        }
        area
    }

    pub(super) fn prompt_delete_snapshot(
        &mut self,
        snapshot_id: String,
        title: String,
        files: Option<usize>,
        known_draft: Option<PathBuf>,
        default_remove_draft: bool,
        cx: &mut Context<Self>,
    ) {
        let should_lookup = known_draft.is_none();
        let active_ws = self
            .book
            .as_ref()
            .filter(|b| !b.ephemeral && b.snapshot.manifest.snapshot_id == snapshot_id)
            .and_then(|b| b.session.workspace.clone());
        let target_id = snapshot_id.clone();
        self.dialog(Dialog::Forget(ForgetTarget {
            snapshot_id: Some(snapshot_id),
            title,
            files,
            draft_path: known_draft,
            remove_draft: default_remove_draft,
        }));
        if should_lookup {
            let store = self.store.clone();
            let job = cx.background_executor().spawn(async move {
                let ws = active_ws.or_else(|| store.workspace_of(&target_id))?;
                workspace::find_draft(&ws, &target_id).map(|path| (target_id, path))
            });
            cx.spawn(async move |v, cx| {
                let Some((sid, path)) = job.await else {
                    return;
                };
                let _ = v.update(cx, |v, cx| {
                    if let Some(Dialog::Forget(target)) = &mut v.dialog
                        && target.snapshot_id.as_deref() == Some(sid.as_str())
                        && target.draft_path.is_none()
                    {
                        target.draft_path = Some(path);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn prompt_delete_draft(&mut self, draft: &workspace::Draft, cx: &mut Context<Self>) {
        if let Some(r) = self
            .recent
            .iter()
            .find(|r| r.snapshot_id == draft.snapshot_id)
            .cloned()
        {
            self.prompt_delete_snapshot(
                r.snapshot_id,
                r.title,
                Some(r.files),
                Some(draft.path.clone()),
                true,
                cx,
            );
        } else {
            self.dialog(Dialog::Forget(ForgetTarget {
                snapshot_id: None,
                title: draft.title.clone(),
                files: None,
                draft_path: Some(draft.path.clone()),
                remove_draft: true,
            }));
            cx.notify();
        }
    }

    pub(super) fn prompt_delete_current(&mut self, cx: &mut Context<Self>) {
        let Some(book) = &self.book else {
            return;
        };
        if book.ephemeral {
            return;
        }
        let sid = book.snapshot.manifest.snapshot_id.clone();
        let title = book.snapshot.manifest.title.clone();
        let files = book.snapshot.manifest.files.len();
        self.prompt_delete_snapshot(sid, title, Some(files), None, false, cx);
    }

    fn forget(
        &mut self,
        remove_copy: bool,
        delete_draft: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(Dialog::Forget(target)) = &self.dialog else {
            return Ok(());
        };
        let target = target.clone();
        let was_open = target.snapshot_id.as_deref().is_some_and(|id| {
            self.book
                .as_ref()
                .is_some_and(|b| !b.ephemeral && b.snapshot.manifest.snapshot_id == id)
        });
        let draft_to_delete = if delete_draft {
            target.draft_path.clone()
        } else {
            None
        };
        ensure!(
            target.snapshot_id.is_some() || draft_to_delete.is_some(),
            tr("找不到可删除的方案", "No plan selected to delete")
        );
        if let Some(id) = target.snapshot_id.as_deref() {
            self.store.forget(id, remove_copy)?;
            if was_open {
                self.leave_book(w, cx);
            }
        }
        let draft_err = draft_to_delete
            .as_deref()
            .and_then(|path| workspace::delete_draft(path, target.snapshot_id.as_deref()).err());
        if let Ok(r) = self.store.recent() {
            self.recent = r;
        }
        self.categories = self.store.categories().unwrap_or_default();
        if let Some(err) = draft_err {
            if target.snapshot_id.is_some() {
                self.close_dialog();
                self.toast(
                    trf!(
                        "本机记录已处理，但工作区草稿删除失败 · {err:#}",
                        "Local entry updated, but workspace draft deletion failed · {err:#}"
                    ),
                    cx,
                );
                cx.notify();
                return Ok(());
            }
            return Err(err);
        }
        self.close_dialog();
        let notice = match (target.snapshot_id.is_some(), remove_copy, draft_to_delete.is_some()) {
            (true, true, true) => tr(
                "已删除本机副本和工作区草稿",
                "Deleted local copy and workspace draft",
            ),
            (true, true, false) => tr("已删除方案本机副本", "Deleted local copy"),
            (true, false, true) => tr(
                "已移除记录并删除工作区草稿",
                "Removed entry and deleted workspace draft",
            ),
            (true, false, false) => tr("已从最近阅读移除", "Removed from Recent"),
            (false, _, true) => tr("已删除工作区草稿", "Deleted workspace draft"),
            (false, _, false) => tr("未执行删除", "Nothing deleted"),
        };
        self.toast(notice, cx);
        cx.notify();
        Ok(())
    }
    fn use_candidate(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        self.capture(cx);
        let b = self.book_mut();
        b.session.accept_candidate(&b.snapshot)?;
        self.clear_pane();
        self.chosen.clear();
        self.merge_groups.clear();
        self.clear_filter(w, cx);
        self.close_dialog();
        self.persist(cx);
        Ok(())
    }
    fn source_detail(&self) -> Div {
        let p = self.p;
        let s = self.session();
        let plan = s.plan();
        let m = &self.snap().manifest;
        let mut body = col()
            .gap_3()
            .child(strong(m.title.clone(), p.text, 15.))
            .child(label(m.source_label.clone(), p.weak, 13.))
            .child(label(
                trf!(
                    "旧版  {}    →    新版  {}",
                    "Old  {}    →    New  {}",
                    m.before_label,
                    m.after_label
                ),
                p.text,
                14.,
            ))
            .child(label(
                trf!(
                    "快照  {}\n草案修订  {}",
                    "Snapshot  {}\nDraft revision  {}",
                    m.snapshot_id,
                    plan.revision
                ),
                p.weak,
                12.,
            ));
        if plan.sources.is_empty() {
            body = body.child(label(
                tr("未提供辅助资料", "No supporting material provided"),
                p.warn,
                13.,
            ));
        }
        for info in &plan.sources {
            let linked = s.current().is_some_and(|g| g.source_ids.contains(&info.id));
            body = body.child(
                col()
                    .flex_none()
                    .gap_1()
                    .child(strong(
                        format!(
                            "{}  {}",
                            info.label,
                            if linked {
                                tr("· 当前模块", "· this module")
                            } else {
                                ""
                            }
                        ),
                        p.text,
                        14.,
                    ))
                    .child(label(
                        format!("{}  {}", info.status, info.locator),
                        p.weak,
                        13.,
                    )),
            );
        }
        for q in &plan.open_questions {
            body = body.child(label(
                trf!("待确认   {q}", "Open question   {q}"),
                p.warn,
                13.,
            ));
        }
        body
    }
    pub(super) fn render_dialog(&self, d: &Dialog, w: &mut Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let title;
        let mut body = col().gap_3();
        let mut foot = row().flex_none().gap_2().justify_end().child(self.btn(
            "dismiss",
            tr("关闭", "Close"),
            Kind::Normal,
            cx,
            |v, _, _| v.close_dialog(),
        ));
        match d {
            Dialog::Form {
                mode,
                fields,
                importance,
                keep,
            } => {
                title = match mode {
                    FormMode::Edit => tr("编辑模块", "Edit Module"),
                    FormMode::New => tr("新建模块", "New Module"),
                    FormMode::Split => tr("拆分选中文件", "Split Selected Files"),
                    FormMode::Merge => tr("合并模块", "Merge Modules"),
                };
                body = self.render_form(*mode, fields, importance, keep, cx);
                foot = foot.child(self.primary(
                    tr("保存到草案", "Save to Draft"),
                    cx,
                    |v, _, cx| v.save_form(cx),
                ));
            }
            Dialog::Focus {
                file,
                question_id,
                fields,
                side,
            } => {
                title = if question_id.is_some() {
                    tr("编辑核查点", "Edit Checkpoint")
                } else {
                    tr("添加核查点", "Add Checkpoint")
                };
                body = body
                    .child(strong(
                        self.snap()
                            .file(file)
                            .map_or("", FileEntry::path)
                            .to_owned(),
                        p.text,
                        14.,
                    ))
                    .child(field(tr("问题", "Question"), &fields[0], p))
                    .child(field(tr("原因", "Rationale"), &fields[1], p))
                    .child(
                        row().gap_2().children(
                            [("before", tr("旧版", "Old")), ("after", tr("新版", "New"))]
                                .into_iter()
                                .enumerate()
                                .map(|(i, (value, caption))| {
                                    self.btn(
                                        ("side", i),
                                        caption,
                                        decision(value == side),
                                        cx,
                                        move |v, _, _| {
                                            if let Some(Dialog::Focus { side, .. }) = &mut v.dialog
                                            {
                                                *side = value.into();
                                            }
                                        },
                                    )
                                }),
                        ),
                    )
                    .child(field(
                        tr("原文件行号", "Line in original file"),
                        &fields[2],
                        p,
                    ))
                    .child(field(tr("符号", "Symbol"), &fields[3], p));
                if let Some(key) = question_id.clone() {
                    let id = self.session().selected.clone();
                    foot = foot.child(self.btn(
                        "remove-q",
                        tr("移除核查点", "Remove Checkpoint"),
                        Kind::Danger,
                        cx,
                        move |v, _, cx| {
                            v.edit(cx, |plan| {
                                let m = plan
                                    .group_mut(&id)
                                    .context(tr("模块已移除", "Module was removed"))?;
                                m.remove_check(&key)
                            });
                        },
                    ));
                }
                foot = foot.child(self.primary(
                    tr("保存核查点", "Save Checkpoint"),
                    cx,
                    |v, _, cx| v.save_focus(cx),
                ));
            }
            Dialog::Owners(id, input) => {
                title = tr("文件归属", "File Ownership");
                let s = self.session();
                body = body.child(strong(
                    self.snap().file(id).map_or("", FileEntry::path).to_owned(),
                    p.text,
                    14.,
                ));
                for g in s.draft.modules.iter().filter(|g| g.contains(id)) {
                    body = body.child(strong(g.title.clone(), p.text, 14.));
                    if s.selected == g.id {
                        body = body.child(field(
                            tr("当前模块的阅读理由", "Why read it in this module"),
                            input,
                            p,
                        ));
                    } else {
                        body = body.child(label(
                            g.shared_reasons.get(id).cloned().unwrap_or_else(|| {
                                tr("理由待补充", "Rationale not provided").into()
                            }),
                            p.weak,
                            13.,
                        ));
                    }
                    for q in g.focus.iter().filter(|q| q.file_id == *id) {
                        body = body.child(label(
                            format!("{}  ·  {}", q.location(), q.question),
                            p.weak,
                            13.,
                        ));
                    }
                }
                let group = s.selected.clone();
                let file = id.clone();
                let input = input.clone();
                if s.current().is_some_and(|g| g.contains(id)) {
                    foot = foot.child(self.primary(
                        tr("保存理由", "Save Rationale"),
                        cx,
                        move |v, _, cx| {
                            let note = text(&input, cx);
                            v.edit(cx, |plan| {
                                let m = plan
                                    .group_mut(&group)
                                    .context(tr("模块已移除", "Module was removed"))?;
                                if note.is_empty() {
                                    m.shared_reasons.remove(&file);
                                } else {
                                    m.shared_reasons.insert(file.clone(), note);
                                }
                                Ok(())
                            });
                            Ok(())
                        },
                    ));
                }
            }
            Dialog::Transfer(kind, to) => {
                title = match kind {
                    Transfer::Move => tr("移动到模块", "Move to Module"),
                    Transfer::Share => tr("增加共享归属", "Add Shared Ownership"),
                    Transfer::Remove => tr("移除当前归属", "Remove This Ownership"),
                };
                body = self.transfer_detail(*kind, to, cx);
                let dest = to.clone();
                let op = *kind;
                foot =
                    foot.child(self.primary(tr("应用调整", "Apply"), cx, move |v, _, cx| {
                        let from = v.session().selected.clone();
                        let chosen = v.chosen.clone();
                        v.edit(cx, |plan| plan.transfer(&from, &dest, &chosen, op));
                        Ok(())
                    }));
            }
            Dialog::Reset => {
                title = tr("恢复导入时的草案", "Restore the Imported Draft");
                body=body.child(label(tr("重置当前草案的全部模块、说明、顺序与归属。已确认方案、已读和阅读位置不变。此次重置可撤销。", "Resets every module, note, order, and ownership in the current draft. The confirmed plan, read state, and reading position are unchanged. This reset can be undone."),p.text,14.));
                foot = foot.child(self.primary(
                    tr("恢复原草案", "Restore Draft"),
                    cx,
                    |v, _, cx| {
                        let original = v.snap().manifest.plan.clone();
                        v.edit(cx, |plan| {
                            *plan = original;
                            Ok(())
                        });
                        Ok(())
                    },
                ));
            }
            Dialog::DeleteGroup => {
                title = tr("移除模块", "Remove Module");
                let group = self.session().current().unwrap();
                let remove = group.id.clone();
                let mut draft = self.session().draft.clone();
                draft.modules.retain(|g| g.id != remove);
                let affected = draft.coverage(self.snap());
                body = body
                    .child(strong(sentence(group), p.text, 14.))
                    .child(label(
                        trf!("一并移除本组的 {} 个检查点和 {} 条共享说明。调整后 {} 个文件待归类，可按 ⌘Z 撤销。", "Also removes {} checkpoint(s) and {} shared note(s) from this module. Afterwards {} file(s) are unassigned. Press ⌘Z to undo.",
                            group.focus.len(),group.shared_reasons.len(),affected.missing.len()
                        ),
                        p.warn,
                        14.,
                    ));
                for id in &group.file_ids {
                    let names = draft
                        .modules
                        .iter()
                        .filter(|g| g.contains(id))
                        .map(|m| m.title.as_str())
                        .collect::<Vec<_>>();
                    body = body.child(label(
                        format!(
                            "{}  →  {}",
                            self.snap().file(id).unwrap().path(),
                            if names.is_empty() {
                                tr("待归类", "Unassigned").into()
                            } else {
                                names.join("、")
                            }
                        ),
                        p.weak,
                        13.,
                    ));
                }
                foot = foot.child(self.primary(
                    tr("移除模块", "Remove Module"),
                    cx,
                    move |v, _, cx| {
                        v.edit(cx, |plan| {
                            plan.modules.retain(|m| m.id != remove);
                            Ok(())
                        });
                        Ok(())
                    },
                ));
            }
            Dialog::Mark(files) => {
                title = tr("批量更新已读", "Batch Update Read State");
                let delta = self.session().effect(files);
                let range = if self.scope().active() {
                    trf!(
                        "仅处理 {} 个功能文件，测试和文档保持原状态。",
                        "Applies to {} feature file(s) only; tests and docs keep their state.",
                        files.len()
                    )
                } else {
                    trf!(
                        "本次按全部 {} 个文件计算。",
                        "Applies to all {} file(s).",
                        files.len()
                    )
                };
                body = body
                    .child(strong(delta.summary(), p.text, 15.))
                    .child(label(
                        trf!("{range}\n搜索和「仅未读」不影响范围。共享文件同步更新，可按 ⌘Z 撤销。", "{range}\nSearch and \"Unread only\" do not change the range. Shared files update together. Press ⌘Z to undo."
                        ),
                        p.weak,
                        13.,
                    ));
                for file in &delta.ids {
                    body = body.child(label(
                        self.snap().file(file).unwrap().path().to_string(),
                        p.text,
                        13.,
                    ));
                }
                let ids = files.clone();
                foot = foot.child(self.primary(
                    if delta.new_value {
                        tr("标记已读", "Mark Read")
                    } else {
                        tr("标记未读", "Mark Unread")
                    },
                    cx,
                    move |v, _, cx| {
                        let change = v.state().toggle(&ids);
                        v.close_dialog();
                        v.nav = None;
                        v.explorer.invalidate();
                        if change.new_value && !change.ids.is_empty() {
                            v.auto_collapse_for(&change.ids);
                        }
                        v.persist(cx);
                        v.toast(change.summary(), cx);
                        Ok(())
                    },
                ));
            }
            Dialog::Candidate => {
                title = tr("查看候选修订", "Review Candidate Revision");
                let s = self.session();
                let candidate = s.candidate.as_ref().unwrap();
                if self.scope().active() {
                    body = body.child(label(
                        tr("此处显示完整候选，包含阅读时隐藏的测试和文档。", "Shows the full candidate, including tests and docs hidden while reading."),
                        p.weak,
                        13.,
                    ));
                }
                body = body.child(strong(
                    trf!(
                        "当前草案 v{}  →  候选 v{}",
                        "Current draft v{}  →  candidate v{}",
                        s.draft.revision,
                        candidate.revision
                    ),
                    p.text,
                    15.,
                ));
                if s.candidate_is_stale() {
                    body = body.child(label(tr("仅供预览。候选未基于当前草案，不能覆盖你的修改。需要补充时请用最新草案再次调用 Skill。", "Preview only. The candidate is not based on the current draft and cannot overwrite your edits. To add more, call the Skill again with the latest draft."),p.warn,14.));
                } else {
                    body = body.child(label(
                        tr("采用后仅替换草案，可撤销。已确认方案与已读不受影响。", "Accepting replaces only the draft and can be undone. The confirmed plan and read state are unaffected."),
                        p.weak,
                        14.,
                    ));
                }
                for g in &candidate.modules {
                    body = body.child(strong(sentence(g), p.text, 14.)).child(label(
                        format!("{} · {}\n{}", g.purpose, g.scope, g.reason),
                        p.weak,
                        13.,
                    ));
                    for id in &g.file_ids {
                        body = body.child(label(
                            self.snap().file(id).unwrap().path().to_owned(),
                            p.weak,
                            12.,
                        ));
                    }
                    for q in &g.focus {
                        body = body.child(label(
                            format!("{}  {}", q.location(), q.question),
                            p.accent,
                            13.,
                        ));
                    }
                }
                foot = foot.child(self.btn(
                    "decline",
                    tr("忽略候选", "Dismiss Candidate"),
                    Kind::Quiet,
                    cx,
                    |v, _, cx| {
                        v.state().candidate = None;
                        v.close_dialog();
                        v.persist(cx);
                    },
                ));
                if !s.candidate_is_stale() {
                    foot = foot.child(self.primary(
                        tr("用候选替换草案", "Replace Draft with Candidate"),
                        cx,
                        |v, w, cx| v.use_candidate(w, cx),
                    ));
                }
            }
            Dialog::Sources => {
                title = tr("来源与待确认事项", "Sources and Open Questions");
                body = self.source_detail();
            }
            Dialog::Handoff(path) => {
                title = tr("在原对话中补充", "Continue in the Original Chat");
                let call = trf!(
                    "$prouse 请读取本地草案「{path}」，保留我调整过的模块、顺序和归属，只补充有证据的提示，另存为候选修订。",
                    "$prouse Read the local draft \"{path}\", keep the modules, order, and ownership I adjusted, add only evidence-backed hints, and save the result as a candidate revision."
                );
                body = body
                    .child(label(
                        tr("已将完整草案写入本机副本。复制下面的内容，在原对话中明确调用后才会处理。", "The full draft was written to the local copy. Copy the text below; it is processed only when you explicitly call it in the original chat."),
                        p.weak,
                        14.,
                    ))
                    .child(label(call.clone(), p.text, 14.).line_height(px(23.)));
                foot = foot.child(self.primary(
                    tr("复制调用语句", "Copy Prompt"),
                    cx,
                    move |v, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(call.clone()));
                        v.close_dialog();
                        Ok(())
                    },
                ));
            }
            Dialog::Forget(target) => {
                title = tr("删除方案", "Delete Plan");
                let has_snapshot = target.snapshot_id.is_some();
                let draft_rel = target.draft_path.as_deref().map(workspace::draft_label);
                let meta = match (target.files, target.snapshot_id.as_deref()) {
                    (Some(n), Some(id)) => trf!(
                        "{n} 个文件  ·  {}",
                        "{n} file(s)  ·  {}",
                        id.get(2..10).unwrap_or_default()
                    ),
                    (_, Some(id)) => id.get(2..10).unwrap_or_default().to_string(),
                    (_, None) => tr("工作区草稿（未导入本机记录）", "Workspace draft (not yet imported)").into(),
                };
                body = body
                    .child(strong(target.title.clone(), p.text, 15.))
                    .child(label(meta, p.weak, 12.5).font_family("Menlo"));
                if has_snapshot {
                    body = body.child(
                        label(
                            tr(
                                "仅移除记录可保留本机副本与已读进度。删除本机副本会同时删除该方案的草案、已读记录、归类与阅读位置，无法撤销。",
                                "Removing the entry keeps local files and progress. Deleting the local copy also removes this plan's draft, read state, category, and reading position, and cannot be undone.",
                            ),
                            p.text,
                            14.,
                        )
                        .line_height(px(22.)),
                    );
                    if let Some(rel) = draft_rel {
                        let checked = target.remove_draft;
                        body = body.child(
                            col()
                                .gap_1()
                                .pt_1()
                                .child(
                                    row().child(self.btn(
                                        "toggle-delete-draft",
                                        if checked {
                                            tr("☑ 同时删除工作区草稿", "☑ Also delete workspace draft")
                                        } else {
                                            tr("☐ 同时删除工作区草稿", "☐ Also delete workspace draft")
                                        },
                                        if checked { Kind::On } else { Kind::Normal },
                                        cx,
                                        |v, _, _| {
                                            if let Some(Dialog::Forget(t)) = &mut v.dialog {
                                                t.remove_draft = !t.remove_draft;
                                            }
                                        },
                                    )),
                                )
                                .child(
                                    label(
                                        trf!(
                                            "{rel}（不会改动业务源码）",
                                            "{rel} (never touches source files)"
                                        ),
                                        p.faint,
                                        12.,
                                    )
                                    .font_family("Menlo"),
                                ),
                        );
                    }
                    let delete_draft = target.remove_draft && target.draft_path.is_some();
                    foot = row()
                        .flex_none()
                        .gap_2()
                        .justify_end()
                        .child(self.btn(
                            "dismiss",
                            tr("取消", "Cancel"),
                            Kind::Normal,
                            cx,
                            |v, _, _| v.close_dialog(),
                        ))
                        .child(self.btn(
                            "remove-entry",
                            tr("仅移除记录", "Remove Entry Only"),
                            Kind::Quiet,
                            cx,
                            move |v, w, cx| {
                                if let Err(e) = v.forget(false, false, w, cx) {
                                    v.validation = format!("{e:#}");
                                }
                            },
                        ))
                        .child(self.btn(
                            "delete-copy",
                            if delete_draft {
                                tr("删除副本和草稿", "Delete Copy and Draft")
                            } else {
                                tr("删除本机副本", "Delete Local Copy")
                            },
                            Kind::Danger,
                            cx,
                            move |v, w, cx| {
                                if let Err(e) = v.forget(true, delete_draft, w, cx) {
                                    v.validation = format!("{e:#}");
                                }
                            },
                        ));
                } else {
                    let rel = draft_rel.unwrap_or_default();
                    body = body
                        .child(
                            label(
                                tr(
                                    "将从工作区 .prouse/ 目录删除该草稿文件夹，无法撤销，不会改动你的业务源码。",
                                    "Deletes this draft folder inside the workspace .prouse/ directory. This cannot be undone and never touches your source files.",
                                ),
                                p.text,
                                14.,
                            )
                            .line_height(px(22.)),
                        )
                        .child(label(rel, p.weak, 12.5).font_family("Menlo"));
                    foot = row()
                        .flex_none()
                        .gap_2()
                        .justify_end()
                        .child(self.btn(
                            "dismiss",
                            tr("取消", "Cancel"),
                            Kind::Normal,
                            cx,
                            |v, _, _| v.close_dialog(),
                        ))
                        .child(self.btn(
                            "delete-draft",
                            tr("删除工作区草稿", "Delete Workspace Draft"),
                            Kind::Danger,
                            cx,
                            |v, w, cx| {
                                if let Err(e) = v.forget(false, true, w, cx) {
                                    v.validation = format!("{e:#}");
                                }
                            },
                        ));
                }
            }
            Dialog::Feature(fields) => {
                title = tr("归入同一功能", "Group into One Feature");
                body = body
                    .child(label(
                        trf!(
                            "已选 {} 个模块。检查点和文件归属保持不变。",
                            "{} module(s) selected. Checkpoints and file ownership are unchanged.",
                            self.merge_groups.len()
                        ),
                        p.weak,
                        14.,
                    ))
                    .child(field(tr("功能名称", "Feature name"), &fields[0], p))
                    .child(field(tr("功能描述", "Feature description"), &fields[1], p));
                let names = self.merge_groups.clone();
                foot = foot.child(self.btn(
                    "unset-feature",
                    tr("取消归组", "Ungroup"),
                    Kind::Quiet,
                    cx,
                    move |v, _, cx| {
                        v.edit(cx, |plan| {
                            for m in &mut plan.modules {
                                if names.contains(&m.id) {
                                    m.feature = None;
                                }
                            }
                            Ok(())
                        });
                    },
                ));
                let [a, b] = fields.clone();
                foot = foot.child(self.primary(tr("保存到草案", "Save to Draft"), cx, move |v, _, cx| {
                    let feature = Feature {
                        title: text(&a, cx),
                        summary: text(&b, cx),
                    };
                    ensure!(
                        valid_title(&feature.title)
                            && feature.summary.chars().count() <= 160
                            && feature.summary.chars().any(char::is_alphanumeric)
                            && printable_line(&feature.summary),
                        tr("名称限 64 个字符，描述限 160 个字符，均须包含文字或数字且不换行", "Name up to 64 characters, description up to 160; both need letters or digits and no line breaks")
                    );
                    let names = v.merge_groups.clone();
                    v.edit(cx, |plan| {
                        for m in &mut plan.modules {
                            if names.contains(&m.id) {
                                m.feature = Some(feature.clone());
                            }
                        }
                        Ok(())
                    });
                    Ok(())
                }));
            }
            Dialog::Drafts(drafts) => {
                title = tr("工作区草稿", "Workspace Drafts");
                body = body.child(strong(
                    drafts
                        .root
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    p.weak,
                    13.,
                ));
                if drafts.entries.is_empty() {
                    body = body.child(
                        label(
                            tr("这里还没有 .prouse/ 阅读草稿。你可以直接打开此文件夹浏览代码、搜索和跳转 TypeScript 定义；如需按功能评审改动，也可让 Agent 运行 $prouse 生成草稿。", "There are no .prouse/ review drafts here yet. You can open this folder directly to browse code, search, and jump to TypeScript definitions; to review changes by feature, ask your Agent to run $prouse to generate a draft."),
                            p.text,
                            14.,
                        )
                        .line_height(px(23.)),
                    );
                }
                for (i, draft) in drafts.entries.iter().enumerate() {
                    let path = draft.path.clone();
                    let draft_for_delete = draft.clone();
                    let cat_badge = draft.category.clone();
                    body = body.child(
                        row()
                            .w(px(526.))
                            .flex_none()
                            .p_2()
                            .gap_2()
                            .rounded_md()
                            .hover(move |s| s.bg(p.raised))
                            .child(
                                col()
                                    .id(("draft", i))
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.import(path.clone(), cx)
                                    }))
                                    .child(
                                        row()
                                            .w_full()
                                            .min_w_0()
                                            .gap_2()
                                            .child(
                                                strong(draft.title.clone(), p.text, 15.)
                                                    .min_w_0()
                                                    .whitespace_nowrap()
                                                    .overflow_hidden(),
                                            )
                                            .when_some(cat_badge, |el, c| {
                                                el.child(badge(c, p.accent))
                                            }),
                                    )
                                    .child(
                                        label(
                                            format!(
                                                "{}   ·   {}",
                                                draft.version,
                                                draft
                                                    .path
                                                    .file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy()
                                            ),
                                            p.weak,
                                            12.,
                                        )
                                        .w_full()
                                        .whitespace_nowrap()
                                        .overflow_hidden(),
                                    ),
                            )
                            .child(self.btn(
                                ("draft-delete", i),
                                tr("删除", "Delete"),
                                Kind::Quiet,
                                cx,
                                move |v, _, cx| v.prompt_delete_draft(&draft_for_delete, cx),
                            )),
                    );
                }
                if drafts.invalid > 0 {
                    body = body.child(label(
                        trf!(
                            "跳过 {} 份不完整的草稿。",
                            "Skipped {} incomplete draft(s).",
                            drafts.invalid
                        ),
                        p.warn,
                        13.,
                    ));
                }
                let root = drafts.root.clone();
                let open_root = drafts.root.clone();
                let empty = drafts.entries.is_empty();
                foot = foot
                    .child(self.btn(
                        "refresh-drafts",
                        tr("刷新", "Refresh"),
                        Kind::Normal,
                        cx,
                        move |v, _, cx| v.import(root.clone(), cx),
                    ))
                    .child(self.btn(
                        "open-folder",
                        if empty {
                            tr("直接打开工作区", "Open Workspace Directly")
                        } else {
                            tr("直接浏览文件夹", "Browse Folder Directly")
                        },
                        if empty { Kind::Primary } else { Kind::Normal },
                        cx,
                        move |v, _, cx| v.open_folder(open_root.clone(), cx),
                    ));
            }
            Dialog::Tree => {
                title = tr("文件树", "File Tree");
                body = body.child(
                    row()
                        .gap_2()
                        .child(self.btn(
                            "unread",
                            if self.only_unread {
                                tr("✓ 仅未读", "✓ Unread only")
                            } else {
                                tr("仅未读", "Unread only")
                            },
                            decision(self.only_unread),
                            cx,
                            |v, _, _| {
                                v.only_unread = !v.only_unread;
                                v.explorer.invalidate();
                                v.nav = None;
                                v.close_dialog();
                            },
                        ))
                        .child(self.btn(
                            "mark-all",
                            tr("批量标记", "Batch Mark"),
                            Kind::Normal,
                            cx,
                            |v, _, _| {
                                let files = v.visible_ids();
                                if !files.is_empty() {
                                    v.dialog(Dialog::Mark(files));
                                }
                            },
                        ))
                        .child(self.btn(
                            "rank",
                            tr("按重要性筛选", "Filter by Importance"),
                            Kind::Normal,
                            cx,
                            |v, _, _| v.dialog(Dialog::Rank),
                        ))
                        .child(self.btn(
                            "toggle-left",
                            if self.session().hidden {
                                tr("显示功能点", "Show Features")
                            } else {
                                tr("隐藏功能点", "Hide Features")
                            },
                            Kind::Normal,
                            cx,
                            |v, _, cx| {
                                v.state().hidden = !v.session().hidden;
                                v.close_dialog();
                                v.persist(cx);
                            },
                        )),
                );
                if let Some(index) = &self.browse.catalog.workspace {
                    body = body.child(label(
                        trf!(
                            "工作区共 {} 个文件，跳过 {} 个无法索引的条目。",
                            "Workspace has {} file(s); {} unindexable entries skipped.",
                            index.paths.len(),
                            index.skipped
                        ),
                        p.weak,
                        13.,
                    ));
                }
                body = body.child(self.btn(
                    "bind",
                    tr("关联工作区…", "Bind Workspace…"),
                    Kind::Link,
                    cx,
                    |v, _, cx| v.bind_workspace(cx),
                ));
            }
            Dialog::Display => {
                title = tr("更多", "More");
                let s = self.session();
                let draft = s.mode == Mode::Draft;
                let mut actions = row()
                    .gap_2()
                    .child(self.btn(
                        "undo",
                        tr("撤销", "Undo"),
                        if s.can_undo_in(self.scope()) {
                            Kind::Normal
                        } else {
                            Kind::Disabled
                        },
                        cx,
                        |v, _, cx| {
                            v.close_dialog();
                            v.undo(false, cx);
                        },
                    ))
                    .when(draft, |el| {
                        el.child(self.btn(
                            "redo",
                            tr("重做", "Redo"),
                            if !self.scope().active() && s.can_redo() {
                                Kind::Normal
                            } else {
                                Kind::Disabled
                            },
                            cx,
                            |v, _, cx| {
                                v.close_dialog();
                                v.undo(true, cx);
                            },
                        ))
                    })
                    .when(!draft, |el| {
                        el.child(self.btn(
                            "edit-plan",
                            tr("调整方案", "Edit Plan"),
                            Kind::Normal,
                            cx,
                            |v, w, cx| {
                                v.switch(w, cx, Session::adjust);
                                v.editing = true;
                            },
                        ))
                    })
                    .child(self.btn(
                        "open",
                        tr("打开其他草案", "Open Another Draft"),
                        Kind::Normal,
                        cx,
                        |v, _, cx| {
                            v.close_dialog();
                            v.choose(cx);
                        },
                    ))
                    .when(!self.book().ephemeral, |el| {
                        el.child(self.btn(
                            "delete-plan",
                            tr("删除方案…", "Delete Plan…"),
                            Kind::Danger,
                            cx,
                            |v, _, cx| v.prompt_delete_current(cx),
                        ))
                    });
                if !draft && s.mode == Mode::Flat && s.confirmed.is_some() {
                    actions = actions.child(self.btn(
                        "back-modules",
                        tr("返回功能", "Back to Features"),
                        Kind::Link,
                        cx,
                        |v, w, cx| v.switch(w, cx, Session::modules),
                    ));
                }
                body = body.child(actions);
                let bound = s.workspace.clone();
                body = body
                    .child(
                        row()
                            .gap_2()
                            .child(
                                label(
                                    bound.as_ref().and_then(|r| r.file_name()).map_or_else(
                                        || tr("尚未关联工作区", "No workspace bound").to_string(),
                                        |n| n.to_string_lossy().into_owned(),
                                    ),
                                    p.weak,
                                    13.,
                                )
                                .flex_1()
                                .truncate(),
                            )
                            .when_some(bound, |el, root| {
                                el.child(self.btn(
                                    "drafts",
                                    tr("工作区草稿", "Workspace Drafts"),
                                    Kind::Quiet,
                                    cx,
                                    move |v, _, cx| v.import(root.clone(), cx),
                                ))
                                .child(self.btn(
                                    "unbind",
                                    tr("解除关联", "Unbind"),
                                    Kind::Quiet,
                                    cx,
                                    |v, _, cx| v.set_workspace(None, cx),
                                ))
                            })
                            .child(self.btn(
                                "choose-workspace",
                                tr("关联工作区…", "Bind Workspace…"),
                                Kind::Normal,
                                cx,
                                |v, _, cx| v.bind_workspace(cx),
                            )),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(self.btn(
                                "import-integrations",
                                tr("从 Orca / Herdr 导入…", "Import from Orca / Herdr…"),
                                Kind::Normal,
                                cx,
                                |v, _, cx| v.open_integrations(cx),
                            ))
                            .child(self.btn(
                                "open-onboarding",
                                tr("新手引导", "Onboarding"),
                                Kind::Quiet,
                                cx,
                                |v, _, _| v.open_onboarding(),
                            ))
                            .child(self.btn(
                                "open-settings",
                                tr("设置…", "Settings…"),
                                Kind::Quiet,
                                cx,
                                |v, _, _| v.dialog(Dialog::Settings(Section::General)),
                            )),
                    );
                body = body.child(
                    label(
                        tr(
                            "⌘⇧P 命令面板（重开 / 终端 / 快捷操作）   ·   ⌘F 文件内查找   ·   ⌘⇧F 全局搜索\n⌘B 收起功能点   ·   ⌘⇧↩ 禅模式   ·   单击选中高亮   ·   ⌘ 悬停预览   ·   ⌘ 点击跳转",
                            "⌘⇧P Command palette (relaunch / terminal / quick actions)   ·   ⌘F Find in file   ·   ⌘⇧F Global search\n⌘B Hide features   ·   ⌘⇧↩ Zen mode   ·   Click to highlight   ·   ⌘-hover to peek   ·   ⌘-click to jump",
                        ),
                        p.weak,
                        13.,
                    )
                    .line_height(px(22.)),
                );
            }
            Dialog::Settings(section) => {
                title = tr("设置", "Settings");
                let section = *section;
                let nav = col()
                    .w(px(148.))
                    .flex_none()
                    .gap_1()
                    .pr_3()
                    .border_r_1()
                    .border_color(p.line)
                    .children(
                        [
                            (Section::General, Glyph::Globe, tr("通用", "General")),
                            (Section::Look, Glyph::Look, tr("外观", "Appearance")),
                            (Section::Keys, Glyph::Keyboard, tr("快捷键", "Keyboard")),
                            (Section::Updates, Glyph::Refresh, tr("更新", "Updates")),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (target, icon, name))| {
                            let on = section == target;
                            row()
                                .id(("settings-section", i))
                                .flex_none()
                                .gap_2()
                                .h(px(32.))
                                .px_2()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .when(on, |el| el.bg(p.raised))
                                .hover(move |s| s.bg(p.raised))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.dialog = Some(Dialog::Settings(target));
                                    cx.notify();
                                }))
                                .child(glyph(icon, if on { p.accent } else { p.weak }))
                                .child(label(name, if on { p.text } else { p.weak }, 13.5))
                        }),
                    );
                let mut pane = col().flex_1().gap_3().min_h(px(236.));
                match section {
                    Section::General => {
                        let current = i18n::lang();
                        pane = pane
                            .child(strong(tr("语言", "Language"), p.weak, 13.))
                            .child(
                                row().gap_2().children(
                                    [(Lang::Zh, "中文"), (Lang::En, "English")]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, (lang, name))| {
                                            self.btn(
                                                ("lang", i),
                                                name,
                                                decision(current == lang),
                                                cx,
                                                move |v, w, cx| v.set_lang(lang, w, cx),
                                            )
                                        }),
                                ),
                            );
                        if self.scope_state().is_some() {
                            pane = pane
                                .child(strong(tr("阅读范围", "Reading scope"), p.weak, 13.).pt_2())
                                .child(row().child(self.scope_button(cx)))
                                .child(
                                    label(
                                        tr(
                                            "自动过滤测试、快照与纯文档，保留已有进度。",
                                            "Filters out tests, snapshots, and pure docs; progress is kept.",
                                        ),
                                        p.faint,
                                        12.5,
                                    )
                                    .line_height(px(20.)),
                                );
                        }
                    }
                    Section::Look => {
                        if let Some(book) = &self.book {
                            let (font, dark) = (book.session.font, book.session.dark);
                            pane = pane
                                .child(strong(tr("主题", "Theme"), p.weak, 13.))
                                .child(
                                    row().gap_2().children(
                                        [
                                            (None, tr("跟随系统", "System")),
                                            (Some(false), tr("浅色", "Light")),
                                            (Some(true), tr("深色", "Dark")),
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(
                                            |(i, (mode, name))| {
                                                self.btn(
                                                    ("theme", i),
                                                    name,
                                                    decision(dark == mode),
                                                    cx,
                                                    move |v, w, cx| v.style(font, mode, w, cx),
                                                )
                                            },
                                        ),
                                    ),
                                )
                                .child(strong(tr("代码字号", "Code font size"), p.weak, 13.))
                                .child(
                                    row()
                                        .gap_3()
                                        .child(self.btn(
                                            "smaller",
                                            "−",
                                            Kind::Normal,
                                            cx,
                                            move |v, w, cx| {
                                                v.style(font.saturating_sub(1).max(10), dark, w, cx)
                                            },
                                        ))
                                        .child(label(format!("{font} px"), p.text, 14.))
                                        .child(self.btn(
                                            "larger",
                                            "＋",
                                            Kind::Normal,
                                            cx,
                                            move |v, w, cx| {
                                                v.style((font + 1).min(24), dark, w, cx)
                                            },
                                        ))
                                        .child(self.btn(
                                            "default",
                                            tr("重置", "Reset"),
                                            Kind::Quiet,
                                            cx,
                                            move |v, w, cx| v.style(13, dark, w, cx),
                                        )),
                                );
                        } else {
                            pane = pane.child(
                                label(
                                    tr(
                                        "主题与代码字号随每份阅读记录保存，打开后可在这里调整。",
                                        "Theme and code font size are saved with each review. Open one to adjust them here.",
                                    ),
                                    p.weak,
                                    13.,
                                )
                                .line_height(px(21.)),
                            );
                        }
                    }
                    Section::Keys => {
                        for (key, desc) in onboarding::shortcuts() {
                            pane = pane.child(onboarding::shortcut_row(key, desc, p));
                        }
                    }
                    Section::Updates => {
                        // After the swap this process still reports the old version, so a new check would offer the same update again.
                        let busy = !matches!(
                            self.upgrade,
                            Upgrade::Idle
                                | Upgrade::Latest
                                | Upgrade::Found(_)
                                | Upgrade::Failed(_)
                        );
                        pane = pane
                            .child(strong(tr("当前版本", "Current version"), p.weak, 13.))
                            .child(label(format!("ProUse {}", update::CURRENT), p.text, 14.))
                            .child(row().child(self.btn(
                                "check-update",
                                if matches!(self.upgrade, Upgrade::Checking) {
                                    tr("正在检查…", "Checking…")
                                } else {
                                    tr("检查更新", "Check for Updates")
                                },
                                if busy { Kind::Disabled } else { Kind::Normal },
                                cx,
                                |v, _, cx| v.check_update(cx),
                            )));
                        let page = |v: &Self, cx: &Context<Self>| {
                            v.btn(
                                "update-page",
                                tr("打开下载页", "Open Download Page"),
                                Kind::Normal,
                                cx,
                                |_, _, cx| cx.open_url(update::PAGE),
                            )
                        };
                        match &self.upgrade {
                            Upgrade::Idle | Upgrade::Checking => {}
                            Upgrade::Latest => {
                                pane = pane.child(label(
                                    tr("已是最新版本", "You're up to date"),
                                    p.good,
                                    13.,
                                ));
                            }
                            Upgrade::Found(release) => {
                                pane = pane.child(
                                    row()
                                        .gap_3()
                                        .child(strong(
                                            trf!(
                                                "发现新版本 {}",
                                                "Version {} is available",
                                                release.version
                                            ),
                                            p.accent,
                                            13.,
                                        ))
                                        .child(if release.asset.is_some() {
                                            self.btn(
                                                "install-update",
                                                tr("下载并安装", "Download and Install"),
                                                Kind::Primary,
                                                cx,
                                                |v, _, cx| v.install_update(cx),
                                            )
                                        } else {
                                            page(self, cx)
                                        }),
                                );
                            }
                            Upgrade::Installing => {
                                pane = pane.child(label(
                                    tr("正在下载并安装…", "Downloading and installing…"),
                                    p.weak,
                                    13.,
                                ));
                            }
                            Upgrade::Ready => {
                                pane = pane.child(
                                    row()
                                        .gap_3()
                                        .child(strong(
                                            tr("新版本已安装", "The new version is installed"),
                                            p.good,
                                            13.,
                                        ))
                                        .child(self.btn(
                                            "restart-update",
                                            tr("重启以完成更新", "Restart to Update"),
                                            Kind::Primary,
                                            cx,
                                            |v, _, cx| v.relaunch(cx),
                                        )),
                                );
                            }
                            Upgrade::Failed(error) => {
                                pane = pane
                                    .child(
                                        label(
                                            trf!("更新失败 · {}", "Update failed · {}", error),
                                            p.danger,
                                            13.,
                                        )
                                        .line_height(px(20.)),
                                    )
                                    .child(row().child(page(self, cx)));
                            }
                        }
                        pane = pane.child(
                            label(
                                tr(
                                    "仅在点击时访问 GitHub，不发送任何本机数据。安装包校验通过后替换当前应用，重启后生效。",
                                    "Contacts GitHub only when you click, and sends no local data. A verified installer replaces this app; restart to finish.",
                                ),
                                p.faint,
                                12.5,
                            )
                            .line_height(px(20.)),
                        );
                    }
                }
                // No cross-axis alignment: the nav rule spans the pane height.
                body = body.child(div().flex().gap_4().min_w_0().child(nav).child(pane));
            }
            Dialog::Integrations {
                source,
                items,
                notes,
                loading,
            } => {
                let (t, b, f) = self.render_integrations(*source, items, notes, *loading, cx);
                title = t;
                body = b;
                foot = f;
            }
            Dialog::Onboarding { step } => {
                let (t, b, f) = self.render_onboarding(*step, cx);
                title = t;
                body = b;
                foot = f;
            }
            Dialog::Category {
                snapshot_id,
                plan_title,
                field,
            } => {
                let (t, b, f) = self.render_category_editor(snapshot_id, plan_title, field, cx);
                title = t;
                body = b;
                foot = f;
            }
            Dialog::CategorySwitch { category, items } => {
                let (t, b, f) = self.render_category_switcher(category, items, cx);
                title = t;
                body = b;
                foot = f;
            }
            Dialog::Rank => {
                title = tr("按重要性筛选", "Filter by Importance");
                body = body.child(
                    row().gap_2().children(
                        ["", "high", "medium", "low"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, level)| {
                                self.btn(
                                    ("rank", i),
                                    if level.is_empty() {
                                        tr("全部", "All")
                                    } else {
                                        rank(level)
                                    },
                                    decision(self.importance == level),
                                    cx,
                                    move |v, _, _| {
                                        v.importance = level.into();
                                        v.nav = None;
                                        v.tree_handle.set_offset(point(px(0.), px(0.)));
                                        v.close_dialog();
                                    },
                                )
                            }),
                    ),
                );
            }
        }
        let max = (f32::from(w.viewport_size().height) - 206.).max(180.);
        row()
            .absolute()
            .inset_0()
            .occlude()
            .justify_center()
            .bg(color(0x0b1320).opacity(0.43))
            .child(
                col()
                    .w(px(if matches!(d, Dialog::Settings(_)) {
                        680.
                    } else {
                        580.
                    }))
                    .rounded_xl()
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.line)
                    .shadow_lg()
                    .p_5()
                    .gap_4()
                    .child(strong(title, p.text, 19.).flex_none())
                    .child(
                        body.id("dialog-body")
                            .max_h(px(max))
                            .overflow_y_scroll()
                            .pr_1(),
                    )
                    .when(!self.validation.is_empty(), |el| {
                        el.child(label(self.validation.clone(), p.danger, 13.))
                    })
                    .child(foot),
            )
    }
}
