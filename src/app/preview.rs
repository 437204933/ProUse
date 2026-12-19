use super::*;
use dialog::FormMode;

fn toggle(set: &mut Ids, key: &str) {
    if !set.remove(key) {
        set.insert(key.to_string());
    }
}
fn check(y: bool) -> &'static str {
    if y { "☑" } else { "□" }
}

impl Reader {
    fn sidebar(&self, c: &Coverage, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let plan = &s.draft;
        let scope = self.scope();
        let editable = !scope.active();
        let groups = plan.modules.iter().filter(|m| scope.show_group(m));
        let flat = plan.prefer_flat && plan.modules.is_empty();
        let mut list = col()
            .id("draft-groups")
            .flex_1()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.tree_handle);
        for (i, m) in groups.clone().enumerate() {
            let ids = scope.files(&m.file_ids);
            let is_current = m.id == s.selected;
            let (a, b, up, down) = (m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone());
            let shared = ids.iter().filter(|id| c.is_shared(id)).count();
            let hit = self.query.is_empty()
                || m.title.to_lowercase().contains(&self.query)
                || ids
                    .iter()
                    .any(|id| self.snap().file(id).is_some_and(|f| f.matches(&self.query)));
            if !hit {
                continue;
            }
            let incomplete = m.missing() || m.file_ids.is_empty();
            let mut info = row()
                .gap_1()
                .when(editable, |el| {
                    el.child(self.btn(
                        ("pick-group", i),
                        check(self.merge_groups.contains(&m.id)),
                        Kind::Quiet,
                        cx,
                        move |v, _, _| toggle(&mut v.merge_groups, &a),
                    ))
                })
                .child(
                    strong(
                        if m.title.trim().is_empty() {
                            "未命名".into()
                        } else {
                            m.title.clone()
                        },
                        if is_current { p.accent } else { p.text },
                        14.,
                    )
                    .flex_1()
                    .truncate(),
                )
                .child(level(p, &m.importance));
            if is_current && editable {
                info = info
                    .child(self.btn(
                        ("up", i),
                        "↑",
                        if i == 0 { Kind::Disabled } else { Kind::Quiet },
                        cx,
                        move |v, _, cx| {
                            v.edit(cx, |plan| plan.shift(&up, -1));
                        },
                    ))
                    .child(self.btn(
                        ("down", i),
                        "↓",
                        if i + 1 == plan.modules.len() {
                            Kind::Disabled
                        } else {
                            Kind::Quiet
                        },
                        cx,
                        move |v, _, cx| {
                            v.edit(cx, |plan| plan.shift(&down, 1));
                        },
                    ));
            }
            list = list.child(
                col()
                    .id(("group", i))
                    .flex_none()
                    .rounded_lg()
                    .p_2()
                    .gap_1()
                    .cursor_pointer()
                    .bg(if is_current { p.accent_bg } else { p.panel })
                    .hover(move |s| s.bg(if is_current { p.accent_bg } else { p.raised }))
                    .child(info)
                    .child(
                        label(
                            if m.purpose.is_empty() {
                                "待补充阅读目的".into()
                            } else {
                                m.purpose.clone()
                            },
                            p.weak,
                            12.,
                        )
                        .ml(px(if editable { 30. } else { 0. }))
                        .w(px(if self.short { 202. } else { 246. }))
                        .truncate(),
                    )
                    .child(
                        label(
                            format!(
                                "{} 文件 · {shared} 共享{}",
                                ids.len(),
                                if incomplete { " · 待补充" } else { "" }
                            ),
                            p.faint,
                            12.,
                        )
                        .pl(px(if editable { 30. } else { 0. })),
                    )
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.focus.focus(w);
                        v.module(&b, cx);
                        cx.notify();
                    })),
            );
        }
        if flat {
            list = list.child(
                col()
                    .gap_2()
                    .p_3()
                    .child(strong("按文件阅读", p.text, 15.))
                    .child(label(
                        "已按你的选择保留一份文件清单。确认后可逐个查看完整变更。",
                        p.weak,
                        13.,
                    ))
                    .when(editable, |el| {
                        el.child(label("也可以先新建模块，调整文件归属。", p.weak, 13.))
                    }),
            );
        }
        let count = self.merge_groups.len();
        col()
            .w(px(if self.short { 280. } else { 324. }))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .border_r_1()
            .border_color(p.line)
            .child(
                row()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .child(strong(format!("功能模块  {}", groups.count()), p.weak, 13.))
                    .child(spacer())
                    .child(self.btn(
                        "missing",
                        format!(
                            "{} {}",
                            if !flat {
                                "待归类"
                            } else if editable {
                                "全部文件"
                            } else {
                                "功能文件"
                            },
                            c.missing.len()
                        ),
                        if flat || c.missing.is_empty() {
                            Kind::Quiet
                        } else {
                            Kind::Danger
                        },
                        cx,
                        |v, _, cx| v.module("", cx),
                    )),
            )
            .child(list)
            .when(!editable, |el| {
                el.child(
                    col()
                        .flex_none()
                        .gap_2()
                        .p_3()
                        .border_t_1()
                        .border_color(p.line)
                        .child(label("只筛选阅读内容，确认时保留完整分组。", p.weak, 12.))
                        .child(self.btn(
                            "edit-all",
                            "显示全部文件以编辑",
                            Kind::Normal,
                            cx,
                            |v, _, cx| v.toggle_scope(cx),
                        )),
                )
            })
            .when(editable, |el| {
                el.child(
                    col()
                        .flex_none()
                        .gap_2()
                        .p_3()
                        .border_t_1()
                        .border_color(p.line)
                        .child(
                            row()
                                .child(label("选择模块后归入同一功能", p.faint, 12.))
                                .child(spacer())
                                .child(self.btn(
                                    "feature-editor",
                                    "归入功能",
                                    if count > 0 {
                                        Kind::Link
                                    } else {
                                        Kind::Disabled
                                    },
                                    cx,
                                    |v, w, cx| v.feature_form(w, cx),
                                )),
                        )
                        .child(
                            row()
                                .gap_2()
                                .child(self.btn(
                                    "new",
                                    "＋ 新建",
                                    Kind::Normal,
                                    cx,
                                    |v, w, cx| v.form(FormMode::New, w, cx),
                                ))
                                .child(self.btn(
                                    "merge",
                                    format!("合并 ({count})"),
                                    if count > 1 {
                                        Kind::Normal
                                    } else {
                                        Kind::Disabled
                                    },
                                    cx,
                                    |v, w, cx| v.form(FormMode::Merge, w, cx),
                                ))
                                .child(spacer())
                                .child(self.btn(
                                    "reset",
                                    "恢复草案",
                                    Kind::Quiet,
                                    cx,
                                    |v, _, _| v.dialog(Dialog::Reset),
                                )),
                        ),
                )
            })
    }

    fn draft_files(&self, ids: &[String], c: &Coverage, cx: &Context<Self>) -> Div {
        let p = self.p;
        let editable = !self.scope().active();
        let ids = self.scope().files(ids);
        let missing = self.session().current().is_none();
        let module_hit = self
            .session()
            .current()
            .is_some_and(|m| m.title.to_lowercase().contains(&self.query));
        let files: Vec<_> = ids
            .iter()
            .filter_map(|id| self.snap().file(id))
            .filter(|f| module_hit || f.matches(&self.query))
            .collect();
        let filtered: Ids = files.iter().map(|f| f.id.clone()).collect();
        let all = !filtered.is_empty() && filtered.is_subset(&self.chosen);
        let n = self.chosen.len();
        let choose = if n > 0 { Kind::Normal } else { Kind::Disabled };
        let mut bar = row()
            .gap_1()
            .flex_none()
            .child(self.btn(
                "select-all",
                if all { "取消全选" } else { "全选可见" },
                Kind::Quiet,
                cx,
                move |v, _, _| {
                    if all {
                        v.chosen.retain(|f| !filtered.contains(f));
                    } else {
                        v.chosen.extend(filtered.iter().cloned());
                    }
                },
            ))
            .child(label(format!("已选 {n} / {}", ids.len()), p.weak, 12.))
            .child(spacer())
            .child(self.btn(
                "move",
                if missing {
                    "分配到…"
                } else {
                    "移动到…"
                },
                choose,
                cx,
                |v, _, _| v.transfer(Transfer::Move),
            ));
        if !missing {
            bar = bar
                .child(self.btn("share", "增加共享", choose, cx, |v, _, _| {
                    v.transfer(Transfer::Share)
                }))
                .child(self.btn("split", "拆分…", choose, cx, |v, w, cx| {
                    v.form(FormMode::Split, w, cx)
                }))
                .child(self.btn(
                    "remove",
                    "移除归属",
                    if n > 0 { Kind::Danger } else { Kind::Disabled },
                    cx,
                    |v, _, _| v.transfer(Transfer::Remove),
                ));
        }
        let mut items = col()
            .flex_none()
            .rounded_lg()
            .border_1()
            .border_color(p.line)
            .when(editable, |el| el.child(bar.px_2().py_2().bg(p.panel)))
            .when(!editable, |el| {
                el.child(
                    strong(format!("功能文件  {}", files.len()), p.weak, 13.)
                        .px_3()
                        .py_2(),
                )
            })
            .when(files.is_empty(), |el| {
                el.child(
                    label(
                        if ids.is_empty() {
                            "这里没有文件"
                        } else {
                            "当前模块没有匹配的文件"
                        },
                        p.weak,
                        13.,
                    )
                    .p_4(),
                )
            });
        for (i, f) in files.into_iter().enumerate() {
            let selected = self.chosen.contains(&f.id);
            let (key, focus, owners) = (f.id.clone(), f.id.clone(), f.id.clone());
            items = items.child(
                row()
                    .id(("item", i))
                    .flex_none()
                    .min_h(px(47.))
                    .px_3()
                    .gap_2()
                    .bg(if selected { p.accent_bg } else { p.canvas })
                    .border_t_1()
                    .border_color(p.line)
                    .when(editable, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(if selected { p.accent_bg } else { p.panel }))
                            .child(
                                label(
                                    check(selected),
                                    if selected { p.accent } else { p.weak },
                                    18.,
                                )
                                .flex_none(),
                            )
                    })
                    .child(
                        col()
                            .flex_1()
                            .py_2()
                            .child(strong(f.path().to_owned(), p.text, 13.))
                            .when(f.kind == "renamed", |el| {
                                el.child(label(
                                    format!("原路径  {}", f.old_path.as_deref().unwrap_or("")),
                                    p.weak,
                                    12.,
                                ))
                            }),
                    )
                    .child(label(f.status(), p.weak, 12.).flex_none())
                    .when(c.is_shared(&f.id), |el| el.child(badge("共享", p.shared)))
                    .when(editable && !missing, |el| {
                        el.child(self.btn(
                            ("owners", i),
                            "归属",
                            Kind::Link,
                            cx,
                            move |v, w, cx| v.owners(&owners, w, cx),
                        ))
                        .child(self.btn(
                            ("focus", i),
                            "＋ 核查点",
                            Kind::Quiet,
                            cx,
                            move |v, w, cx| v.focus_form(&focus, None, w, cx),
                        ))
                    })
                    .when(editable, |el| {
                        el.on_click(cx.listener(move |v, _, w, cx| {
                            v.focus.focus(w);
                            toggle(&mut v.chosen, &key);
                            cx.notify();
                        }))
                    }),
            );
        }
        items
    }

    fn draft_detail(&self, c: &Coverage, cx: &Context<Self>) -> impl IntoElement {
        let p = self.p;
        let s = self.session();
        let editable = !self.scope().active();
        let mut body = col()
            .id("draft-details")
            .flex_1()
            .h_full()
            .p_5()
            .gap_4()
            .overflow_y_scroll()
            .track_scroll(&self.detail_handle);
        if let Some(m) = s.current() {
            body = body
                .child(
                    row()
                        .flex_none()
                        .gap_2()
                        .child(strong(m.title.clone(), p.text, 21.).truncate())
                        .child(level(p, &m.importance))
                        .when(m.missing(), |el| el.child(badge("待补充", p.warn)))
                        .child(spacer())
                        .when(editable, |el| {
                            el.child(self.btn(
                                "edit",
                                "编辑模块",
                                Kind::Normal,
                                cx,
                                |v, w, cx| v.form(FormMode::Edit, w, cx),
                            ))
                            .child(self.btn(
                                "delete-group",
                                "移除模块",
                                Kind::Quiet,
                                cx,
                                |v, _, _| v.dialog(Dialog::DeleteGroup),
                            ))
                        }),
                )
                .child(
                    col()
                        .flex_none()
                        .gap_2()
                        .child(
                            label(
                                if m.purpose.is_empty() {
                                    "待补充目的".into()
                                } else {
                                    m.purpose.clone()
                                },
                                p.text,
                                15.,
                            )
                            .line_height(px(22.)),
                        )
                        .child(
                            label(format!("范围   {}", m.scope), p.weak, 13.).line_height(px(20.)),
                        )
                        .child(
                            label(format!("重要性理由   {}", m.reason), p.weak, 13.)
                                .line_height(px(20.)),
                        ),
                )
                .child(self.draft_files(&m.file_ids, c, cx))
                .child(strong("核查点", p.text, 15.).flex_none());
            let focus = m
                .focus
                .iter()
                .enumerate()
                .filter(|(_, q)| self.scope().includes(&q.file_id));
            if focus.clone().next().is_none() {
                body = body.child(
                    label(
                        if editable {
                            "待补充 · 可在文件行添加核查点，不影响开始阅读。"
                        } else {
                            "当前功能文件没有核查点，可确认后从文件树阅读。"
                        },
                        p.weak,
                        13.,
                    )
                    .flex_none(),
                );
            }
            for (i, q) in focus {
                let id = q.file_id.clone();
                let edit_key = q.id.clone();
                let delete_key = q.id.clone();
                let name = self.snap().file(&id).map_or("", FileEntry::path);
                body = body.child(
                    row()
                        .gap_2()
                        .flex_none()
                        .child(
                            col()
                                .gap_1()
                                .flex_1()
                                .child(strong(q.question.clone(), p.text, 14.))
                                .child(label(
                                    format!("{name} · {}     {}", q.location(), q.rationale),
                                    p.weak,
                                    12.,
                                )),
                        )
                        .when(editable, |el| {
                            el.child(self.btn(
                                ("edit-hint", i),
                                "修改",
                                Kind::Link,
                                cx,
                                move |v, w, cx| v.focus_form(&id, Some(&edit_key), w, cx),
                            ))
                            .child(self.btn(
                                ("delete-hint", i),
                                "删除",
                                Kind::Quiet,
                                cx,
                                move |v, _, cx| {
                                    let m = v.session().selected.clone();
                                    v.edit(cx, |p| {
                                        let group = p.group_mut(&m).context("找不到该模块")?;
                                        group.remove_check(&delete_key)
                                    });
                                },
                            ))
                        }),
                );
            }
        } else if s.draft.prefer_flat && s.draft.modules.is_empty() {
            body = body
                .child(strong("文件清单", p.text, 21.).flex_none())
                .child(
                    label(
                        if editable {
                            "每个文件仅列一次。确认前可以检查范围或新建分组。"
                        } else {
                            "每个功能文件仅列一次，可直接按文件阅读。"
                        },
                        p.weak,
                        14.,
                    )
                    .flex_none(),
                )
                .child(self.draft_files(&self.snap().sorted, c, cx));
        } else {
            body = body
                .child(strong("待归类", p.text, 21.).flex_none())
                .child(
                    label(
                        if editable {
                            "选中文件后分配到已有模块，或先新建模块。也可直接按文件阅读。"
                        } else {
                            "显示全部文件后可调整归属，也可直接按文件阅读。"
                        },
                        p.weak,
                        14.,
                    )
                    .flex_none(),
                )
                .child(self.draft_files(&c.missing, c, cx));
        }
        body
    }

    pub(super) fn preview(&self, cx: &Context<Self>) -> Div {
        if self.editing {
            return self.editor(cx);
        }
        let p = self.p;
        let s = self.session();
        let list = features(&s.draft, self.scope());
        let flat = list.is_empty() && s.draft.prefer_flat;
        let ready = !list.is_empty() && s.draft.errors(self.snap()).is_empty();
        let mut content = col()
            .w_full()
            .max_w(px(780.))
            .px_6()
            .py_5()
            .flex_none()
            .child(
                row()
                    .gap_3()
                    .mb_3()
                    .child(strong("方案预览", p.text, 23.))
                    .child(label(format!("{} 个功能点", list.len()), p.weak, 13.))
                    .child(spacer())
                    .when(!s.draft.open_questions.is_empty(), |el| {
                        el.child(self.btn(
                            "questions",
                            "待确认事项",
                            Kind::Link,
                            cx,
                            |v, _, _| v.dialog(Dialog::Sources),
                        ))
                    }),
            );
        for (index, item) in list.iter().enumerate() {
            content = content.child(
                row()
                    .items_start()
                    .py_3()
                    .gap_3()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        strong(format!("{:02}", index + 1), p.accent, 13.)
                            .font_family("Menlo")
                            .line_height(px(23.))
                            .flex_none(),
                    )
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(strong(item.title.clone(), p.text, 16.).line_height(px(23.)))
                            .when(
                                item.summary.chars().any(char::is_alphanumeric)
                                    && item.summary.trim_end_matches('。') != item.title,
                                |el| {
                                    el.child(
                                        label(item.summary.clone(), p.weak, 14.)
                                            .line_height(px(21.)),
                                    )
                                },
                            ),
                    ),
            );
        }
        if !ready {
            content = content.child(
                label(
                    if flat {
                        "此草案未拆分功能，可直接开始阅读。"
                    } else {
                        "方案还有待补充的内容。可以调整方案或直接按文件阅读。"
                    },
                    p.weak,
                    14.,
                )
                .mt_3(),
            );
        }
        col()
            .flex_1()
            .child(
                col()
                    .id("plan-preview")
                    .flex_1()
                    .items_center()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(
                row()
                    .flex_none()
                    .h(px(64.))
                    .justify_center()
                    .border_t_1()
                    .border_color(p.line)
                    .child(
                        row()
                            .w_full()
                            .max_w(px(780.))
                            .px_6()
                            .gap_3()
                            .child(self.btn(
                                "editor",
                                "调整方案",
                                Kind::Quiet,
                                cx,
                                |v, _, _| v.editing = true,
                            ))
                            .when(s.cancel_available(), |el| {
                                el.child(self.btn(
                                    "cancel-edit",
                                    "取消调整",
                                    Kind::Quiet,
                                    cx,
                                    |v, w, cx| v.switch(w, cx, Session::cancel),
                                ))
                            })
                            .child(spacer())
                            .child(self.btn(
                                "flat",
                                "按文件阅读",
                                if ready { Kind::Quiet } else { Kind::Primary },
                                cx,
                                |v, w, cx| v.switch(w, cx, Session::flat),
                            ))
                            .when(ready, |el| {
                                el.child(self.btn(
                                    "confirm",
                                    "开始阅读",
                                    Kind::Primary,
                                    cx,
                                    |v, w, cx| v.confirm(w, cx),
                                ))
                            }),
                    ),
            )
    }
    fn editor(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let scope = self.scope();
        let c = s.draft.coverage_in(self.snap(), scope);
        let total = self.snap().sorted.len() - scope.count();
        let flat = s.draft.prefer_flat && s.draft.modules.is_empty();
        let errors = s.draft.errors(self.snap());
        let pending = s
            .draft
            .modules
            .iter()
            .filter(|m| scope.show_group(m) && m.missing())
            .count();
        let mut top = row()
            .gap_3()
            .px_4()
            .h(px(52.))
            .flex_none()
            .border_b_1()
            .border_color(p.line)
            .child(strong(
                if flat {
                    format!("已收录 {total} 个文件")
                } else {
                    format!("已覆盖 {} / {total}", c.owners.len())
                },
                if flat || c.missing.is_empty() {
                    p.good
                } else {
                    p.danger
                },
                14.,
            ))
            .child(label(
                if flat {
                    "保留文件列表 · 暂不拆分".into()
                } else {
                    format!(
                        "{} 次引用   ·   {} 个共享文件   ·   待归类 {}",
                        c.references,
                        c.shared,
                        c.missing.len()
                    )
                },
                p.weak,
                13.,
            ))
            .child(spacer())
            .child(self.btn("sources", "查看依据", Kind::Quiet, cx, |v, _, _| {
                v.dialog(Dialog::Sources)
            }))
            .child(div().w(px(216.)).child(Input::new(&self.search)));
        if !s.draft.open_questions.is_empty() {
            top = top.child(
                self.btn("questions", "待确认", Kind::Danger, cx, |v, _, _| {
                    v.dialog(Dialog::Sources)
                }),
            );
        }
        let mut foot = row()
            .flex_none()
            .gap_2()
            .px_4()
            .h(px(62.))
            .border_t_1()
            .border_color(p.line)
            .child(
                self.btn(
                    "revise",
                    "请 Skill 补充",
                    Kind::Quiet,
                    cx,
                    |v, _, cx| match v.book().handoff() {
                        Ok(path) => v.dialog(Dialog::Handoff(path.display().to_string())),
                        Err(e) => v.toast(format!("{e:#}"), cx),
                    },
                ),
            );
        if flat {
            foot = foot.child(
                label("清单已就绪，可按文件阅读", p.weak, 12.)
                    .flex_1()
                    .truncate(),
            );
        } else if let Some((key, error)) = errors.first() {
            let id = key.clone();
            let error = if scope.active() {
                format!("完整草案需调整 · {error}，查看全部")
            } else {
                error.clone()
            };
            foot = foot.child(
                row()
                    .id("show-error")
                    .cursor_pointer()
                    .flex_1()
                    .child(label(format!("{error}  ›"), p.danger, 13.).truncate())
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if v.scope().active() {
                            v.toggle_scope(cx);
                        }
                        v.clear_filter(w, cx);
                        v.module(&id, cx);
                        cx.notify();
                    })),
            );
        } else {
            foot = foot.child(
                label(
                    if pending == 0 {
                        format!("草案 v{}  ·  可确认", s.draft.revision)
                    } else {
                        format!("{pending} 个模块引导待补充，可继续阅读")
                    },
                    p.weak,
                    12.,
                )
                .flex_1()
                .truncate(),
            );
        }
        foot = foot
            .when(s.cancel_available(), |el| {
                el.child(self.btn(
                    "cancel-edit",
                    "取消调整",
                    Kind::Normal,
                    cx,
                    |v, w, cx| v.switch(w, cx, Session::cancel),
                ))
            })
            .child(self.btn(
                "flat",
                "不拆分，按文件看",
                if flat { Kind::Primary } else { Kind::Normal },
                cx,
                |v, w, cx| v.switch(w, cx, Session::flat),
            ))
            .when(!flat, |el| {
                el.child(self.btn(
                    "confirm",
                    "确认并开始阅读",
                    if errors.is_empty() {
                        Kind::Primary
                    } else {
                        Kind::Disabled
                    },
                    cx,
                    |v, w, cx| v.confirm(w, cx),
                ))
            });
        col()
            .flex_1()
            .child(top)
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.sidebar(&c, cx))
                    .child(self.draft_detail(&c, cx)),
            )
            .child(foot)
    }
}
