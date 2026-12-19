use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FormMode {
    Edit,
    New,
    Split,
    Merge,
}
type Field = Entity<InputState>;
pub(super) enum Dialog {
    Forget(String),
    Display,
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
        lang: onboarding::Lang,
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
    format!(
        "{}  ·  重要性 {}  ·  {} 个文件",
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
            input(w, cx, &current.title, "例如  订单支付"),
            input(w, cx, &current.summary, "一句话描述该功能能做什么"),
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
            input(w, cx, &m.title, "用行为或结果命名"),
            input(w, cx, &m.purpose, "触发条件与结果"),
            input(w, cx, &m.scope, "包含的行为和明确排除的范围"),
            input(w, cx, &m.reason, "变化的影响、风险与恢复成本"),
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
            input(w, cx, &why, "在这个模块里为什么要读它？"),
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
                self.toast("检查点已更新，请重新打开", cx);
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
            input(w, cx, &q.question, "需要核对什么行为？"),
            input(w, cx, &q.rationale, "为什么要核对？"),
            input(
                w,
                cx,
                &q.line.map(|n| n.to_string()).unwrap_or_default(),
                "从 1 起，留空即待补充",
            ),
            input(
                w,
                cx,
                q.symbol.as_deref().unwrap_or(""),
                "函数或符号名，可选",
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
            "请输入 1 到 64 个字符的单行模块名称，包含文字或数字"
        );
        ensure!(rank(&importance) != "未选", "请选择重要性");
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
                serial = serial.checked_add(1).context("无法生成模块标识")?;
            }
        };
        ensure!(
            !plan.modules.iter().any(|m| m.id != fresh.id
                && display_name(&m.title) == display_name(&fresh.title)
                && !(mode == FormMode::Merge && merge.contains(&m.id))),
            "已有同名模块"
        );
        let select = fresh.id.clone();
        if self.edit(cx, move |p| {
            match mode {
                FormMode::Edit => {
                    let m = p.group_mut(&from).context("模块不存在")?;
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
        ensure!(!question.is_empty(), "请填写核查问题");
        let line = if num.is_empty() {
            None
        } else {
            Some(num.parse::<i64>().context("请填写原文件的正整数行号")?)
        };
        let owner = self.session().selected.clone();
        let m = self.session().current().context("模块已移除")?;
        let original = question_id
            .as_ref()
            .map(|key| {
                m.focus
                    .iter()
                    .find(|q| &q.id == key && q.file_id == *file)
                    .context("检查点已移除")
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
            "该侧无法定位到这一行。可清空行号并保留问题。"
        );
        self.edit(cx, |p| {
            let m = p.group_mut(&owner).context("找不到本模块")?;
            if editing {
                let old = m
                    .focus
                    .iter_mut()
                    .find(|q| q.id == focus.id)
                    .context("检查点已移除")?;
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
            .child(field("名称", &fields[0], p))
            .child(field("变更目的", &fields[1], p))
            .child(field("阅读范围", &fields[2], p))
            .child(
                row().gap_2().child(strong("重要性", p.weak, 12.)).children(
                    ["high", "medium", "low"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, level)| {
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
                        }),
                ),
            )
            .child(field("重要性理由", &fields[3], p));
        if mode == FormMode::Split {
            let source = self.session().current().unwrap();
            let left = source.file_ids.len().saturating_sub(self.chosen.len()) + keep.len();
            d = d
                .child(label(
                    format!(
                        "选中 {} 个文件，原模块还剩 {left} 个。检查点随主文件移动，跨组关联会解除。",
                        self.chosen.len()
                    ),
                    p.weak,
                    13.,
                ))
                .child(strong("在原模块也保留的文件", p.text, 13.));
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
            d=d.child(label(format!("将 {} 个模块合为一组，保留 {n} 个文件、去重 {repeated} 个重复文件。其它归属不变，无新增漏项。",self.merge_groups.len()),p.weak,13.));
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
            format!("已选 {} 个文件", self.chosen.len()),
            p.text,
            14.,
        ));
        if kind == Transfer::Move && !self.session().selected.is_empty() {
            area = area.child(label("检查点随主文件移动，跨组关联会解除。", p.weak, 13.));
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
                format!("本组将移除 {n} 个检查点和 {notes} 条共享说明，可按 ⌘Z 撤销。"),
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
                return area.child(label("请先新建一个目标模块。", p.warn, 13.));
            }
        }
        let mut next = plan.clone();
        let _ = next.transfer(&self.session().selected, to, &self.chosen, kind);
        let c = next.coverage(self.snap());
        area = area.child(strong(
            format!("调整后 · {} 个待归类", c.missing.len()),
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
                        "待归类".into()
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

    fn forget(&mut self, key: &str, remove: bool) -> Result<()> {
        self.store.forget(key, remove)?;
        self.recent = self.store.recent()?;
        self.close_dialog();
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
                format!("旧版  {}    →    新版  {}", m.before_label, m.after_label),
                p.text,
                14.,
            ))
            .child(label(
                format!("快照  {}\n草案修订  {}", m.snapshot_id, plan.revision),
                p.weak,
                12.,
            ));
        if plan.sources.is_empty() {
            body = body.child(label("未提供辅助资料", p.warn, 13.));
        }
        for info in &plan.sources {
            let linked = s.current().is_some_and(|g| g.source_ids.contains(&info.id));
            body = body.child(
                col()
                    .flex_none()
                    .gap_1()
                    .child(strong(
                        format!("{}  {}", info.label, if linked { "· 当前模块" } else { "" }),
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
            body = body.child(label(format!("待确认   {q}"), p.warn, 13.));
        }
        body
    }
    pub(super) fn render_dialog(&self, d: &Dialog, w: &mut Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let title;
        let mut body = col().gap_3();
        let mut foot = row().flex_none().gap_2().justify_end().child(self.btn(
            "dismiss",
            "关闭",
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
                    FormMode::Edit => "编辑模块",
                    FormMode::New => "新建模块",
                    FormMode::Split => "拆分选中文件",
                    FormMode::Merge => "合并模块",
                };
                body = self.render_form(*mode, fields, importance, keep, cx);
                foot = foot.child(self.primary("保存到草案", cx, |v, _, cx| v.save_form(cx)));
            }
            Dialog::Focus {
                file,
                question_id,
                fields,
                side,
            } => {
                title = if question_id.is_some() {
                    "编辑核查点"
                } else {
                    "添加核查点"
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
                    .child(field("问题", &fields[0], p))
                    .child(field("原因", &fields[1], p))
                    .child(
                        row().gap_2().children(
                            [("before", "旧版"), ("after", "新版")]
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
                    .child(field("原文件行号", &fields[2], p))
                    .child(field("符号", &fields[3], p));
                if let Some(key) = question_id.clone() {
                    let id = self.session().selected.clone();
                    foot = foot.child(self.btn(
                        "remove-q",
                        "移除核查点",
                        Kind::Danger,
                        cx,
                        move |v, _, cx| {
                            v.edit(cx, |plan| {
                                let m = plan.group_mut(&id).context("模块已移除")?;
                                m.remove_check(&key)
                            });
                        },
                    ));
                }
                foot = foot.child(self.primary("保存核查点", cx, |v, _, cx| v.save_focus(cx)));
            }
            Dialog::Owners(id, input) => {
                title = "文件归属";
                let s = self.session();
                body = body.child(strong(
                    self.snap().file(id).map_or("", FileEntry::path).to_owned(),
                    p.text,
                    14.,
                ));
                for g in s.draft.modules.iter().filter(|g| g.contains(id)) {
                    body = body.child(strong(g.title.clone(), p.text, 14.));
                    if s.selected == g.id {
                        body = body.child(field("当前模块的阅读理由", input, p));
                    } else {
                        body = body.child(label(
                            g.shared_reasons
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| "理由待补充".into()),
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
                    foot = foot.child(self.primary("保存理由", cx, move |v, _, cx| {
                        let note = text(&input, cx);
                        v.edit(cx, |plan| {
                            let m = plan.group_mut(&group).context("模块已移除")?;
                            if note.is_empty() {
                                m.shared_reasons.remove(&file);
                            } else {
                                m.shared_reasons.insert(file.clone(), note);
                            }
                            Ok(())
                        });
                        Ok(())
                    }));
                }
            }
            Dialog::Transfer(kind, to) => {
                title = match kind {
                    Transfer::Move => "移动到模块",
                    Transfer::Share => "增加共享归属",
                    Transfer::Remove => "移除当前归属",
                };
                body = self.transfer_detail(*kind, to, cx);
                let dest = to.clone();
                let op = *kind;
                foot = foot.child(self.primary("应用调整", cx, move |v, _, cx| {
                    let from = v.session().selected.clone();
                    let chosen = v.chosen.clone();
                    v.edit(cx, |plan| plan.transfer(&from, &dest, &chosen, op));
                    Ok(())
                }));
            }
            Dialog::Reset => {
                title = "恢复导入时的草案";
                body=body.child(label("重置当前草案的全部模块、说明、顺序与归属。已确认方案、已读和阅读位置不变。此次重置可撤销。",p.text,14.));
                foot = foot.child(self.primary("恢复原草案", cx, |v, _, cx| {
                    let original = v.snap().manifest.plan.clone();
                    v.edit(cx, |plan| {
                        *plan = original;
                        Ok(())
                    });
                    Ok(())
                }));
            }
            Dialog::DeleteGroup => {
                title = "移除模块";
                let group = self.session().current().unwrap();
                let remove = group.id.clone();
                let mut draft = self.session().draft.clone();
                draft.modules.retain(|g| g.id != remove);
                let affected = draft.coverage(self.snap());
                body = body
                    .child(strong(sentence(group), p.text, 14.))
                    .child(label(
                        format!(
                            "一并移除本组的 {} 个检查点和 {} 条共享说明。调整后 {} 个文件待归类，可按 ⌘Z 撤销。",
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
                                "待归类".into()
                            } else {
                                names.join("、")
                            }
                        ),
                        p.weak,
                        13.,
                    ));
                }
                foot = foot.child(self.primary("移除模块", cx, move |v, _, cx| {
                    v.edit(cx, |plan| {
                        plan.modules.retain(|m| m.id != remove);
                        Ok(())
                    });
                    Ok(())
                }));
            }
            Dialog::Mark(files) => {
                title = "批量更新已读";
                let delta = self.session().effect(files);
                let range = if self.scope().active() {
                    format!("仅处理 {} 个功能文件，测试和文档保持原状态。", files.len())
                } else {
                    format!("本次按全部 {} 个文件计算。", files.len())
                };
                body = body
                    .child(strong(delta.summary(), p.text, 15.))
                    .child(label(
                        format!(
                            "{range}\n搜索和「仅未读」不影响范围。共享文件同步更新，可按 ⌘Z 撤销。"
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
                        "标记已读"
                    } else {
                        "标记未读"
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
                title = "查看候选修订";
                let s = self.session();
                let candidate = s.candidate.as_ref().unwrap();
                if self.scope().active() {
                    body = body.child(label(
                        "此处显示完整候选，包含阅读时隐藏的测试和文档。",
                        p.weak,
                        13.,
                    ));
                }
                body = body.child(strong(
                    format!(
                        "当前草案 v{}  →  候选 v{}",
                        s.draft.revision, candidate.revision
                    ),
                    p.text,
                    15.,
                ));
                if s.candidate_is_stale() {
                    body = body.child(label("仅供预览。候选未基于当前草案，不能覆盖你的修改。需要补充时请用最新草案再次调用 Skill。",p.warn,14.));
                } else {
                    body = body.child(label(
                        "采用后仅替换草案，可撤销。已确认方案与已读不受影响。",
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
                foot =
                    foot.child(
                        self.btn("decline", "忽略候选", Kind::Quiet, cx, |v, _, cx| {
                            v.state().candidate = None;
                            v.close_dialog();
                            v.persist(cx);
                        }),
                    );
                if !s.candidate_is_stale() {
                    foot = foot.child(self.primary("用候选替换草案", cx, |v, w, cx| {
                        v.use_candidate(w, cx)
                    }));
                }
            }
            Dialog::Sources => {
                title = "来源与待确认事项";
                body = self.source_detail();
            }
            Dialog::Handoff(path) => {
                title = "在原对话中补充";
                let call = format!(
                    "$prouse 请读取本地草案「{path}」，保留我调整过的模块、顺序和归属，只补充有证据的提示，另存为候选修订。"
                );
                body = body
                    .child(label(
                        "已将完整草案写入本机副本。复制下面的内容，在原对话中明确调用后才会处理。",
                        p.weak,
                        14.,
                    ))
                    .child(label(call.clone(), p.text, 14.).line_height(px(23.)));
                foot = foot.child(self.primary("复制调用语句", cx, move |v, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(call.clone()));
                    v.close_dialog();
                    v.toast("已复制，回到原对话粘贴即可", cx);
                    Ok(())
                }));
            }
            Dialog::Forget(id) => {
                title = "从最近阅读移除";
                body=body.child(label("仅移除记录可保留本机的文件和进度。删除副本会同时删除这个快照的本机草案、已读与位置，无法撤销。原始阅读包始终保留。",p.text,14.));
                let a = id.clone();
                let b = id.clone();
                foot = foot
                    .child(self.btn(
                        "delete-copy",
                        "移除并删除本机副本",
                        Kind::Danger,
                        cx,
                        move |v, _, _| {
                            if let Err(e) = v.forget(&a, true) {
                                v.validation = format!("{e:#}");
                            }
                        },
                    ))
                    .child(self.primary("仅移除记录", cx, move |v, _, _| v.forget(&b, false)));
            }
            Dialog::Feature(fields) => {
                title = "归入同一功能";
                body = body
                    .child(label(
                        format!(
                            "已选 {} 个模块。检查点和文件归属保持不变。",
                            self.merge_groups.len()
                        ),
                        p.weak,
                        14.,
                    ))
                    .child(field("功能名称", &fields[0], p))
                    .child(field("功能描述", &fields[1], p));
                let names = self.merge_groups.clone();
                foot = foot.child(self.btn(
                    "unset-feature",
                    "取消归组",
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
                foot = foot.child(self.primary("保存到草案", cx, move |v, _, cx| {
                    let feature = Feature {
                        title: text(&a, cx),
                        summary: text(&b, cx),
                    };
                    ensure!(
                        valid_title(&feature.title)
                            && feature.summary.chars().count() <= 160
                            && feature.summary.chars().any(char::is_alphanumeric)
                            && printable_line(&feature.summary),
                        "名称限 64 个字符，描述限 160 个字符，均须包含文字或数字且不换行"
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
                title = "工作区草稿";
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
                            "这里还没有 .prouse/ 阅读草稿。你可以直接打开此文件夹浏览代码、搜索和跳转 TypeScript 定义；如需按功能评审改动，也可让 Agent 运行 $prouse 生成草稿。",
                            p.text,
                            14.,
                        )
                        .line_height(px(23.)),
                    );
                }
                for (i, draft) in drafts.entries.iter().enumerate() {
                    let path = draft.path.clone();
                    body = body.child(
                        col()
                            .id(("draft", i))
                            .w(px(526.))
                            .flex_none()
                            .p_2()
                            .rounded_md()
                            .gap_1()
                            .child(
                                strong(draft.title.clone(), p.text, 15.)
                                    .w(px(508.))
                                    .whitespace_nowrap()
                                    .overflow_hidden(),
                            )
                            .child(
                                label(
                                    format!(
                                        "{}   ·   {}",
                                        draft.version,
                                        path.file_name().unwrap_or_default().to_string_lossy()
                                    ),
                                    p.weak,
                                    12.,
                                )
                                .w(px(508.))
                                .whitespace_nowrap()
                                .overflow_hidden(),
                            )
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.raised))
                            .on_click(cx.listener(move |v, _, _, cx| v.import(path.clone(), cx))),
                    );
                }
                if drafts.invalid > 0 {
                    body = body.child(label(
                        format!("跳过 {} 份不完整的草稿。", drafts.invalid),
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
                        "刷新",
                        Kind::Normal,
                        cx,
                        move |v, _, cx| v.import(root.clone(), cx),
                    ))
                    .child(self.btn(
                        "open-folder",
                        if empty {
                            "直接打开工作区"
                        } else {
                            "直接浏览文件夹"
                        },
                        if empty { Kind::Primary } else { Kind::Normal },
                        cx,
                        move |v, _, cx| v.open_folder(open_root.clone(), cx),
                    ));
            }
            Dialog::Tree => {
                title = "文件树";
                body = body.child(
                    row()
                        .gap_2()
                        .child(self.btn(
                            "unread",
                            if self.only_unread {
                                "✓ 仅未读"
                            } else {
                                "仅未读"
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
                        .child(
                            self.btn("mark-all", "批量标记", Kind::Normal, cx, |v, _, _| {
                                let files = v.visible_ids();
                                if !files.is_empty() {
                                    v.dialog(Dialog::Mark(files));
                                }
                            }),
                        )
                        .child(self.btn(
                            "rank",
                            "按重要性筛选",
                            Kind::Normal,
                            cx,
                            |v, _, _| v.dialog(Dialog::Rank),
                        ))
                        .child(self.btn(
                            "toggle-left",
                            if self.session().hidden {
                                "显示功能点"
                            } else {
                                "隐藏功能点"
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
                        format!(
                            "工作区共 {} 个文件，跳过 {} 个无法索引的条目。",
                            index.paths.len(),
                            index.skipped
                        ),
                        p.weak,
                        13.,
                    ));
                }
                body = body.child(self.btn(
                    "bind",
                    "关联工作区…",
                    Kind::Link,
                    cx,
                    |v, _, cx| v.bind_workspace(cx),
                ));
            }
            Dialog::Display => {
                title = "更多";
                let s = self.session();
                let draft = s.mode == Mode::Draft;
                let mut actions = row()
                    .gap_2()
                    .child(self.btn(
                        "undo",
                        "撤销",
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
                            "重做",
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
                            "调整方案",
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
                        "打开其他草案",
                        Kind::Normal,
                        cx,
                        |v, _, cx| {
                            v.close_dialog();
                            v.choose(cx);
                        },
                    ));
                if !draft && s.mode == Mode::Flat && s.confirmed.is_some() {
                    actions = actions.child(self.btn(
                        "back-modules",
                        "返回功能",
                        Kind::Link,
                        cx,
                        |v, w, cx| v.switch(w, cx, Session::modules),
                    ));
                }
                body = body.child(actions);
                let bound = s.workspace.clone();
                body = body.child(
                    row()
                        .gap_2()
                        .child(
                            label(
                                bound.as_ref().and_then(|r| r.file_name()).map_or_else(
                                    || "尚未关联工作区".to_string(),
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
                                "工作区草稿",
                                Kind::Quiet,
                                cx,
                                move |v, _, cx| v.import(root.clone(), cx),
                            ))
                            .child(self.btn(
                                "unbind",
                                "解除关联",
                                Kind::Quiet,
                                cx,
                                |v, _, cx| v.set_workspace(None, cx),
                            ))
                        })
                        .child(self.btn(
                            "choose-workspace",
                            "关联工作区…",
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
                            "从 Orca / Herdr 导入…",
                            Kind::Normal,
                            cx,
                            |v, _, cx| v.open_integrations(cx),
                        ))
                        .child(self.btn(
                            "open-onboarding",
                            "新手引导",
                            Kind::Quiet,
                            cx,
                            |v, _, _| v.open_onboarding(onboarding::Lang::Zh),
                        )),
                );
                let font = s.font;
                let dark = s.dark;
                body=body.child(strong("外观",p.weak,13.))
                    .child(row().gap_2().children([(None,"跟随系统"),(Some(false),"浅色"),(Some(true),"深色")].into_iter().enumerate().map(|(i,(mode,name))|
                        self.btn(("theme",i),name,decision(dark==mode),cx,move|v,w,cx|v.style(font,mode,w,cx)))))
                    .child(strong("代码字号",p.weak,13.))
                    .child(row().gap_3().child(self.btn("smaller","−",Kind::Normal,cx,move|v,w,cx|v.style(font.saturating_sub(1).max(10),dark,w,cx)))
                        .child(label(format!("{font} px"),p.text,14.)).child(self.btn("larger","＋",Kind::Normal,cx,move|v,w,cx|v.style((font+1).min(24),dark,w,cx)))
                        .child(self.btn("default","重置",Kind::Quiet,cx,move|v,w,cx|v.style(13,dark,w,cx))))
                    .child(label("⌘⇧P 命令面板（重开 / 终端 / 快捷操作）   ·   ⌘F 文件内查找   ·   ⌘⇧F 全局搜索\n⌘B 收起功能点   ·   ⌘⇧↩ 禅模式   ·   单击选中高亮   ·   ⌘ 悬停预览   ·   ⌘ 点击跳转",p.weak,13.).line_height(px(22.)));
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
            Dialog::Onboarding { step, lang } => {
                let (t, b, f) = self.render_onboarding(*step, *lang, cx);
                title = t;
                body = b;
                foot = f;
            }
            Dialog::Rank => {
                title = "按重要性筛选";
                body = body.child(
                    row().gap_2().children(
                        ["", "high", "medium", "low"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, level)| {
                                self.btn(
                                    ("rank", i),
                                    if level.is_empty() {
                                        "全部"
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
                    .w(px(580.))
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
