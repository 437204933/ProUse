use super::*;

fn truncate_path(path: &str, columns: usize) -> String {
    let count = path.chars().count();
    if count <= columns {
        return path.into();
    }
    format!(
        "…{}",
        path.chars().skip(count - columns + 1).collect::<String>()
    )
}
impl Reader {
    pub(super) fn open_file(
        &mut self,
        module: &str,
        id: &str,
        target: Option<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = self.snap().file(id).cloned() else {
            self.toast(tr("文件不在快照中", "File is not in the snapshot"), cx);
            return;
        };
        if self.session().mode == Mode::Draft || !self.scope().includes(id) {
            return;
        }
        if self.session().mode == Mode::Modules
            && !self
                .session()
                .plan()
                .group(module)
                .is_some_and(|m| m.contains(id))
        {
            self.toast(
                tr(
                    "文件归属已变化，请返回概览",
                    "File ownership changed. Go back to the overview",
                ),
                cx,
            );
            return;
        }
        self.browse.clear();
        self.explorer.reveal(f.path().to_string());
        if self.session().key() == module
            && self.selection.file.as_deref() == Some(id)
            && let Pane::Code(view) = &self.pane
        {
            if let Some((side, line)) = target
                && !view.update(cx, |v, cx| v.goto(side, line, cx))
            {
                self.toast(
                    tr(
                        "定位已失效，文件仍保持打开",
                        "The location is stale; the file stays open",
                    ),
                    cx,
                );
            }
            return;
        }
        self.reset_pane(cx);
        if module != FLAT {
            self.state().select(module);
        }
        let request = self.selection.set(Some(id.into()));
        self.nav = None;
        self.pane = Pane::Loading;
        let saved = self.session().position(id);
        let folder = self.snap().folder.clone();
        let paths = f.paths();
        self.persist(cx);
        #[cfg(feature = "qa")]
        let release = self.hold_file.take();
        let job = cx.background_executor().spawn(async move {
            #[cfg(feature = "qa")]
            if let Some(release) = release {
                let _ = release.recv().await;
            }
            load_content(&folder, &f)
        });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = v.update(cx, |v, cx| {
                if !v.selection.accepts(request) {
                    #[cfg(feature = "qa")]
                    {
                        v.ignored_files += 1;
                    }
                    return;
                }
                v.pane = match result {
                    Ok(Content::Text(diff)) => {
                        let font = v.session().font as f32;
                        let dark = v.session().dark;
                        if target.is_some_and(|(s, line)| diff.locate(s, line).is_none()) {
                            v.toast(
                                tr(
                                    "定位已失效，已打开完整文件",
                                    "The location is stale; opened the full file",
                                ),
                                cx,
                            );
                        }
                        let view =
                            cx.new(|cx| CodeView::new(diff, paths, saved, target, font, dark, cx));
                        view.update(cx, |code, _| code.split = v.session().split);
                        v.watch_code(&view, cx);
                        cx.subscribe(&view, move |v, _, _: &Scrolled, cx| {
                            if !v.selection.accepts(request) {
                                return;
                            }
                            v.scroll_generation += 1;
                            let seq = v.scroll_generation;
                            cx.spawn(async move |v, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(280))
                                    .await;
                                let _ = v.update(cx, |v, cx| {
                                    if v.scroll_generation == seq && v.selection.accepts(request) {
                                        v.persist(cx);
                                    }
                                });
                            })
                            .detach();
                        })
                        .detach();
                        Pane::Code(view)
                    }
                    Ok(Content::Binary) => Pane::Binary,
                    Err(e) => Pane::Failed(format!("{e:#}")),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn toggle_one(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.scope().includes(id) || self.snap().file(id).is_none() {
            return;
        }
        let delta = self.state().toggle(&[id.to_owned()]);
        if delta.new_value && !delta.ids.is_empty() {
            self.auto_collapse_for(&delta.ids);
        }
        if self.only_unread {
            self.nav = None;
            self.explorer.invalidate();
        }
        self.persist(cx);
        cx.notify();
    }
    fn review_order(&self) -> Vec<String> {
        let mut ids = self.visible_ids();
        ids.sort_by(|a, b| {
            let pa = self.snap().file(a).map_or("", FileEntry::path);
            let pb = self.snap().file(b).map_or("", FileEntry::path);
            pa.cmp(pb).then_with(|| a.cmp(b))
        });
        ids.dedup();
        ids
    }
    fn module_for_file(&self, id: &str) -> String {
        if self.session().mode == Mode::Flat {
            return FLAT.into();
        }
        let plan = self.session().plan();
        if plan
            .group(self.session().key())
            .is_some_and(|m| m.contains(id))
        {
            return self.session().key().into();
        }
        self.active_feature()
            .and_then(|f| f.groups(plan).find(|m| m.contains(id)).map(|m| m.id.clone()))
            .unwrap_or_else(|| self.session().key().into())
    }
    pub(super) fn review_state(&self) -> Option<bool> {
        if self.book.is_none()
            || self.book().ephemeral
            || self.session().mode == Mode::Draft
            || self.selection.file.is_none()
            || !self.browse.history.is_empty()
        {
            return None;
        }
        let ids = self.review_order();
        let read = &self.session().read_file_ids;
        Some(!ids.is_empty() && ids.iter().all(|id| read.contains(id)))
    }
    pub(super) fn complete_review(&mut self, cx: &mut Context<Self>) {
        let Some(all_read) = self.review_state() else {
            return;
        };
        if all_read {
            self.zen = false;
            self.state().hidden = false;
            self.persist(cx);
            cx.notify();
            return;
        }
        let Some(current_id) = self.selection.file.clone() else {
            return;
        };
        if !self.session().read_file_ids.contains(&current_id)
            && self.scope().includes(&current_id)
        {
            self.toggle_one(&current_id, cx);
        }
        let ids = self.review_order();
        let read = &self.session().read_file_ids;
        let start = ids
            .iter()
            .position(|id| id == &current_id)
            .map_or(0, |i| i + 1);
        let next = ids
            .iter()
            .skip(start)
            .chain(ids.iter().take(start))
            .find(|id| *id != &current_id && !read.contains(*id))
            .cloned();
        if let Some(next_id) = next {
            let module = self.module_for_file(&next_id);
            self.open_file(&module, &next_id, None, cx);
        } else {
            cx.notify();
        }
    }
    pub(super) fn reading_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if matches!(key, "home" | "end" | "pageup" | "pagedown")
            || key == "space" && self.nav.is_none()
        {
            if let Some(view) = self.active_code() {
                view.update(cx, |v, cx| v.page(key, cx));
            }
            return;
        }
        self.tree_key(key, cx);
    }
    pub(super) fn read_checkbox(
        &self,
        id: impl Into<ElementId>,
        state: Mark,
        cx: &Context<Self>,
        on_change: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.p;
        let fill = match state {
            Mark::None => transparent_black(),
            Mark::All => color(0x0e7c5c),
        };
        row()
            .id(id)
            .flex_none()
            .size(px(24.))
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(p.raised))
            .child(
                row()
                    .justify_center()
                    .size(px(13.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if state == Mark::None { p.faint } else { fill })
                    .bg(fill)
                    .child(strong(state.symbol(), color(0xffffff), 11.).line_height(px(14.))),
            )
            .on_click(cx.listener(move |v, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                v.focus.focus(w);
                v.validation.clear();
                on_change(v, cx);
                cx.notify();
            }))
    }

    pub(super) fn exit_zen_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.btn(
            "exit-zen",
            tr("退出禅模式  ⌘⇧↩", "Exit Zen  ⌘⇧↩"),
            Kind::On,
            cx,
            |v, _, cx| v.toggle_zen(cx),
        )
        .h(px(26.))
    }

    fn features_sidebar(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let flat = s.mode == Mode::Flat;
        let list = features(s.plan(), self.scope());
        let mut bar = col()
            .flex_none()
            .h_full()
            .w(px(width))
            .bg(p.panel)
            .overflow_hidden()
            .child(
                row()
                    .pl_3()
                    .pr_1()
                    .gap_1()
                    .flex_none()
                    .h(px(40.))
                    .child(strong(tr("功能点", "Features"), p.weak, 12.))
                    .child(spacer())
                    .when(!self.importance.is_empty(), |el| {
                        el.child(self.btn(
                            "reset-rank",
                            format!("{}  ×", rank(&self.importance)),
                            Kind::Link,
                            cx,
                            |v, _, _| v.importance.clear(),
                        ))
                    })
                    .child(
                        row()
                            .id("collapse-left")
                            .flex_none()
                            .size(px(26.))
                            .rounded_md()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.raised))
                            .child(explorer::glyph(explorer::Glyph::CollapseLeft, p.weak))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new(tr(
                                    "收起功能点  ⌘B",
                                    "Hide features  ⌘B",
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.focus.focus(w);
                                v.toggle_sidebar(cx);
                            })),
                    ),
            )
            .child(
                row()
                    .id("all-files")
                    .mx_2()
                    .px_2()
                    .gap_2()
                    .flex_none()
                    .h(px(34.))
                    .rounded_md()
                    .when(flat, |e| e.bg(p.accent_bg))
                    .when(!flat, |e| e.hover(move |s| s.bg(p.raised)))
                    .cursor_pointer()
                    .child(strong(
                        tr("全部文件", "All files"),
                        if flat { p.accent } else { p.text },
                        14.,
                    ))
                    .on_click(cx.listener(|v, _, w, cx| {
                        v.focus.focus(w);
                        v.switch(w, cx, Session::flat);
                        cx.notify();
                    })),
            )
            .child(div().h(px(1.)).bg(p.line).mx_3().my_2().flex_none());
        if s.confirmed.is_none() {
            if self.book().ephemeral {
                return bar;
            }
            return bar.child(self.btn(
                "to-plan",
                tr("返回方案预览", "Back to Plan Preview"),
                Kind::Link,
                cx,
                |v, w, cx| v.switch(w, cx, Session::adjust),
            ));
        }
        let mut col = col()
            .flex_1()
            .id("feature-list")
            .overflow_y_scroll()
            .px_2()
            .gap_1();
        for (i, feature) in list.iter().enumerate() {
            if !self.importance.is_empty()
                && !feature
                    .groups(s.plan())
                    .any(|m| m.importance == self.importance)
            {
                continue;
            }
            let Some(first) = feature.groups(s.plan()).next() else {
                continue;
            };
            let key = first.id.clone();
            let active = !flat && feature.contains(s.plan(), s.key());
            let (n, total) = self.scope().progress(&feature.files, &s.read_file_ids);
            let state = Mark::of_counts(n, total);
            let ids = feature.files.clone();
            col = col.child(
                col_item(i, p, active)
                    .child(
                        strong(
                            feature.title.clone(),
                            if active { p.accent } else { p.text },
                            14.,
                        )
                        .line_height(px(20.)),
                    )
                    .child(
                        row()
                            .gap_1()
                            .mt(px(2.))
                            .child(
                                self.read_checkbox(("mark-group", i), state, cx, move |v, _| {
                                    v.dialog(Dialog::Mark(ids.clone()))
                                }),
                            )
                            .child(label(
                                format!("{n} / {total}"),
                                if state == Mark::All { p.good } else { p.weak },
                                12.,
                            )),
                    )
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.focus.focus(w);
                        let rank = std::mem::take(&mut v.importance);
                        if v.session().mode == Mode::Flat {
                            v.switch(w, cx, Session::modules);
                        }
                        v.clear_filter(w, cx);
                        v.importance = rank;
                        v.module(&key, cx);
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(col);
        bar
    }
    pub(super) fn all_filtered(&self) -> bool {
        self.scope().active() && self.scope().count() == self.snap().sorted.len()
    }
    fn overview(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let inner = col()
            .w_full()
            .max_w(px(748.))
            .flex_none()
            .p(px(if self.short { 18. } else { 30. }))
            .gap_3();
        if self.all_filtered() {
            return inner
                .child(strong(tr("没有功能文件", "No feature files"), p.text, 21.))
                .child(label(
                    tr(
                        "这次改动仅包含测试或文档，已读状态保持不变。",
                        "This change only contains tests or docs. Read state is unchanged.",
                    ),
                    p.weak,
                    14.,
                ))
                .child(row().child(self.btn(
                    "show-all",
                    trf!(
                        "查看全部 {} 个文件",
                        "View all {} file(s)",
                        self.scope().count()
                    ),
                    Kind::Primary,
                    cx,
                    |v, _, cx| v.toggle_scope(cx),
                )));
        }
        let Some(feature) = self.active_feature() else {
            let folder_mode = self.book().ephemeral;
            let heading = if folder_mode {
                self.snap().manifest.title.clone()
            } else {
                tr("全部文件", "All files").into()
            };
            let description = if folder_mode {
                tr(
                    "从右侧文件树打开源码。单击变量预览定义，双击或 ⌘ 点击跨文件跳转，按 ⌘⇧F 搜索整个工作区。",
                    "Open source from the file tree on the right. Click a symbol to peek its definition, double-click or ⌘-click to jump across files, and press ⌘⇧F to search the whole workspace.",
                )
            } else if self.browse.catalog.workspace.is_some() {
                tr(
                    "从右侧打开文件。改动文件可对比新旧版本，其他文件直接预览工作区源码。",
                    "Open a file on the right. Changed files show an old/new comparison; other files preview workspace source.",
                )
            } else {
                tr(
                    "从右侧选择改动文件，或关联项目查看完整工作区。",
                    "Choose a changed file on the right, or bind a project to see the whole workspace.",
                )
            };
            return inner
                .child(
                    row()
                        .gap_2()
                        .child(strong(heading, p.text, 23.).flex_1())
                        .when(self.zen, |el| el.child(self.exit_zen_button(cx))),
                )
                .child(label(description, p.weak, 14.).line_height(px(23.)))
                .when(folder_mode, |el| {
                    el.child(
                        label(
                            tr("如需按功能评审改动，可在 Agent 对话中运行 $prouse 生成 .prouse/ 草稿。", "To review changes by feature, run $prouse in an Agent chat to generate a .prouse/ draft."),
                            p.faint,
                            13.,
                        )
                        .line_height(px(21.)),
                    )
                })
                .when(self.session().workspace.is_none(), |el| {
                    el.child(row().child(self.btn(
                        "connect-all",
                        tr("关联工作区", "Bind Workspace"),
                        Kind::Link,
                        cx,
                        |v, _, cx| v.bind_workspace(cx),
                    )))
                });
        };
        let mut content = inner
            .child(
                row()
                    .gap_2()
                    .child(
                        strong(feature.title.clone(), p.text, 23.)
                            .line_height(px(32.))
                            .flex_1(),
                    )
                    .when(self.zen, |el| el.child(self.exit_zen_button(cx))),
            )
            .when(!feature.summary.is_empty(), |el| {
                el.child(label(feature.summary.clone(), p.weak, 14.).line_height(px(23.)))
            });
        let mut checks = col().flex_none().mt_2();
        let mut number: usize = 0;
        let mut related = Ids::new();
        for m in feature.groups(s.plan()) {
            let hints = m
                .focus
                .iter()
                .filter(|q| self.scope().includes(&q.file_id))
                .collect::<Vec<_>>();
            if feature.members.len() > 1 && !hints.is_empty() {
                checks = checks.child(strong(m.title.clone(), p.weak, 13.).mt_3().mb_1());
            }
            for q in hints {
                let key = m.id.clone();
                let hint = q.clone();
                let ids: Vec<_> = std::iter::once(&q.file_id)
                    .chain(&q.related_file_ids)
                    .filter(|id| self.scope().includes(id))
                    .cloned()
                    .collect();
                related.extend(ids.iter().cloned());
                let done = Mark::of(&ids, &s.read_file_ids) == Mark::All;
                number += 1;
                let note = q.rationale.trim().to_string();
                checks = checks.child(
                    row()
                        .id(("check", number))
                        .flex_none()
                        .w_full()
                        .gap_3()
                        .py_3()
                        .px_2()
                        .rounded_md()
                        .hover(move |s| s.bg(p.panel))
                        .cursor_pointer()
                        .child(
                            strong(
                                if done {
                                    "✓".into()
                                } else {
                                    format!("{number:02}")
                                },
                                if done { p.good } else { p.accent },
                                12.,
                            )
                            .w(px(20.))
                            .flex_none(),
                        )
                        .child(
                            col()
                                .flex_1()
                                .gap_1()
                                .child(strong(q.question.clone(), p.text, 14.).line_height(px(21.)))
                                .when(!note.is_empty(), |el| {
                                    el.child(label(note, p.weak, 13.).line_height(px(20.)))
                                }),
                        )
                        .child(
                            label(
                                if ids.len() > 1 {
                                    trf!("{} 个文件  ›", "{} file(s)  ›", ids.len())
                                } else {
                                    "›".into()
                                },
                                p.faint,
                                13.,
                            )
                            .flex_none(),
                        )
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.focus.focus(w);
                            v.only_unread = false;
                            v.clear_path(w, cx);
                            v.explorer.reset();
                            v.explorer.expand_check();
                            v.explorer.checkpoint = Some((key.clone(), hint.clone()));
                            v.open_file(&key, &hint.file_id, hint.target(), cx);
                        })),
                );
            }
        }
        if number > 0 {
            content = content
                .child(
                    row()
                        .mt_3()
                        .gap_2()
                        .child(strong(tr("检查点", "Checkpoints"), p.text, 16.))
                        .child(label(number.to_string(), p.weak, 13.)),
                )
                .child(checks);
        }
        let extra = feature.files.len().saturating_sub(related.len());
        if extra > 0 {
            content = content.child(label(
                if number > 0 {
                    trf!(
                        "还有 {extra} 个改动文件可从右侧打开。",
                        "{extra} more changed file(s) can be opened on the right."
                    )
                } else {
                    tr(
                        "从右侧选择文件开始对比。",
                        "Choose a file on the right to start comparing.",
                    )
                    .into()
                },
                p.weak,
                13.,
            ));
        }
        col().flex_1().child(
            col()
                .flex_1()
                .items_center()
                .id("overview-detail")
                .track_scroll(&self.detail_handle)
                .overflow_y_scroll()
                .child(content),
        )
    }
    fn file_panel(&self, id: &str, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let Some(f) = self.snap().file(id) else {
            return col().child(tr("找不到该文件", "File not found"));
        };
        let paths = if f.kind == "renamed" {
            format!("{} → {}", f.old_path.as_deref().unwrap_or(""), f.path())
        } else {
            f.path().to_string()
        };
        let key = s.key().to_string();
        let path_hint = trf!("{paths}  ·  点击复制", "{paths}  ·  click to copy");
        let read = s.read_file_ids.contains(id);
        let (a, b) = (id.to_string(), id.to_string());
        let top = row()
            .flex_none()
            .h(px(42.))
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(p.line)
            .child(self.btn(
                "overview",
                tr("‹ 概览", "‹ Overview"),
                Kind::Quiet,
                cx,
                |v, _, cx| {
                    v.reset_pane(cx);
                    v.explorer.reset();
                    v.nav = None;
                    v.persist(cx);
                },
            ))
            .child(
                strong(
                    truncate_path(&paths, if self.short { 26 } else { 54 }),
                    p.text,
                    13.,
                )
                .flex_1()
                .truncate()
                .id("copy-path")
                .cursor_pointer()
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(path_hint.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(paths.clone()));
                })),
            )
            .child(badge(f.status(), p.weak))
            .child(self.btn(
                "read",
                if read {
                    tr("✓ 已读", "✓ Read")
                } else {
                    tr("标为已读", "Mark Read")
                },
                if read { Kind::On } else { Kind::Quiet },
                cx,
                move |v, _, cx| v.toggle_one(&a, cx),
            ))
            .when(self.zen, |el| el.child(self.exit_zen_button(cx)));
        let mut panel = col().flex_1().child(top);
        if let Some((_, q)) = &self.explorer.checkpoint {
            panel = panel.child(
                row().px_3().py_2().flex_none().child(
                    label(q.question.clone(), p.weak, 13.)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .id("checkpoint-label")
                        .tooltip({
                            let text = q.question.clone();
                            move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                            }
                        }),
                ),
            );
        }
        match &self.pane {
            Pane::Overview => panel,
            Pane::Loading => panel.child(row().flex_1().justify_center().child(label(
                tr("正在加载当前文件…", "Loading the current file…"),
                p.weak,
                14.,
            ))),
            Pane::Code(entity) => panel.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .size_full()
                            .capture_any_mouse_down(cx.listener(|v, _, w, _| v.focus.focus(w)))
                            .child(entity.clone()),
                    )
                    .when(self.in_find_open, |el| el.child(self.find_bar(entity, cx))),
            ),
            Pane::Failed(err) => panel.child(
                col()
                    .flex_1()
                    .p_5()
                    .gap_4()
                    .child(strong(tr("当前文件无法读取", "Cannot read the current file"), p.danger, 16.))
                    .child(label(
                        trf!("{err}。请重新打开完整阅读包，或让 Agent 重新获取该快照。", "{err}. Reopen the full review package, or ask your Agent to fetch this snapshot again."),
                        p.weak,
                        14.,
                    ))
                    .child(
                        row()
                            .gap_2()
                            .child(self.btn(
                                "retry-file",
                                tr("重试", "Retry"),
                                Kind::Primary,
                                cx,
                                move |v, _, cx| v.open_file(&key, &b, None, cx),
                            ))
                            .child(self.btn(
                                "repair",
                                tr("重新打开包", "Reopen Package"),
                                Kind::Normal,
                                cx,
                                |v, _, cx| v.choose(cx),
                            )),
                    ),
            ),
            Pane::Binary => {
                let metadata = |side: usize| {
                    let name = f.paths()[side]
                        .clone()
                        .unwrap_or_else(|| tr("此侧不存在", "Not present on this side").into());
                    let detail = self
                        .snap()
                        .meta(id, side)
                        .map(|info| {
                            trf!("{} · {} 字节", "{} · {} bytes",
                                if info.lines.is_none() {
                                    tr("二进制或无法解码", "Binary or undecodable")
                                } else {
                                    tr("UTF-8 文本", "UTF-8 text")
                                },
                                info.size
                            )
                        })
                        .unwrap_or_default();
                    col()
                        .flex_1()
                        .p_4()
                        .gap_2()
                        .child(strong(
                            if side == 0 { tr("变更前", "Before") } else { tr("变更后", "After") },
                            p.weak,
                            14.,
                        ))
                        .child(label(name, p.text, 14.))
                        .child(label(detail, p.weak, 13.))
                };
                panel = panel.child(
                    col()
                        .p_5()
                        .gap_4()
                        .child(strong(tr("二进制或无法解码，保留两侧元数据", "Binary or undecodable; metadata for both sides is kept"), p.text, 16.))
                        .child(
                            row()
                                .rounded_lg()
                                .bg(p.panel)
                                .child(metadata(0))
                                .child(metadata(1)),
                        )
                        .child(label(
                            if f.before_ref == f.after_ref {
                                tr("内容未变", "Content unchanged")
                            } else {
                                tr("两侧内容不同，无法按文本逐行比较。", "The two sides differ and cannot be compared line by line as text.")
                            },
                            p.weak,
                            14.,
                        )),
                );
                if let Some(all_read) = self.review_state() {
                    panel = panel.child(spacer()).child(
                        row()
                            .flex_none()
                            .px_3()
                            .h(px(34.))
                            .justify_center()
                            .border_t_1()
                            .border_color(p.line)
                            .child(
                                self.btn(
                                    "review-complete",
                                    if all_read {
                                        tr("✓ 全部已阅读", "✓ All read")
                                    } else {
                                        tr("已阅读完成", "Done reading")
                                    },
                                    if all_read { Kind::On } else { Kind::Primary },
                                    cx,
                                    |v, _, cx| v.complete_review(cx),
                                )
                                .h(px(24.))
                                .px_3(),
                            ),
                    );
                }
                panel
            }
        }
    }
    pub(super) fn reading(&mut self, w: &Window, cx: &Context<Self>) -> Div {
        self.prepare_tree();
        let width = f32::from(w.viewport_size().width);
        let content = self.browse_panel(cx).unwrap_or_else(|| {
            if let Some(id) = &self.selection.file {
                self.file_panel(id, cx)
            } else {
                self.overview(cx)
            }
        });
        row()
            .flex_1()
            .min_h_0()
            .items_start()
            .when(!self.zen && !self.session().hidden, |el| {
                el.child(self.features_sidebar(self.sidebar_width(width), cx))
                    .child(self.sash(false, cx))
            })
            .child(col().flex_1().h_full().overflow_hidden().child(content))
            .when(!self.zen, |el| {
                el.child(self.sash(true, cx))
                    .child(self.explorer(self.explorer_width(width), cx))
            })
    }
}
fn col_item(i: usize, p: Palette, active: bool) -> Stateful<Div> {
    col()
        .id(("feature", i))
        .flex_none()
        .rounded_md()
        .px_2()
        .pt_2()
        .pb_1()
        .cursor_pointer()
        .when(active, |s| s.bg(p.accent_bg))
        .when(!active, |el| el.hover(move |s| s.bg(p.raised)))
}
