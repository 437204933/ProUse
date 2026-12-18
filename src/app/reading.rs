use super::*;

#[derive(Clone, PartialEq, Eq)]
enum Node {
    Group(String),
    File(String, String),
}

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
    fn nodes(&self) -> Vec<Node> {
        let mut nodes = vec![];
        let s = self.session();
        let visible = |id: &String, matched: bool| {
            self.scope().includes(id)
                && (!self.only_unread || !s.read_file_ids.contains(id))
                && (matched || self.snap().file(id).is_some_and(|f| f.matches(&self.query)))
        };
        if s.mode == Mode::Flat {
            for id in &self.snap().sorted {
                if visible(id, false) {
                    nodes.push(Node::File(FLAT.into(), id.clone()));
                }
            }
            return nodes;
        }
        for g in &s.plan().modules {
            if !self.importance.is_empty() && g.importance != self.importance {
                continue;
            }
            let matched = !self.query.is_empty() && g.title.to_lowercase().contains(&self.query);
            let files = g
                .file_ids
                .iter()
                .filter(|id| visible(id, matched))
                .collect::<Vec<_>>();
            if files.is_empty() {
                continue;
            }
            nodes.push(Node::Group(g.id.clone()));
            if !s.collapsed.contains(&g.id) || !self.query.is_empty() {
                for id in files {
                    nodes.push(Node::File(g.id.clone(), id.clone()));
                }
            }
        }
        nodes
    }
    pub(super) fn open_file(
        &mut self,
        module: &str,
        id: &str,
        target: Option<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = self.snap().file(id).cloned() else {
            self.toast("文件不在快照中", cx);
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
            self.toast("文件归属已变化，请返回概览", cx);
            return;
        }
        if self.session().key() == module
            && self.selection.file.as_deref() == Some(id)
            && let Pane::Code(view) = &self.pane
        {
            if let Some((side, line)) = target
                && !view.update(cx, |v, cx| v.goto(side, line, cx))
            {
                self.toast("定位已失效，文件仍保持打开", cx);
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
                            v.toast("定位已失效，已打开完整文件", cx);
                        }
                        let view =
                            cx.new(|cx| CodeView::new(diff, paths, saved, target, font, dark, cx));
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
        self.state().toggle(&[id.to_owned()]);
        if self.only_unread {
            self.nav = None; // The row at this index may now be a different file.
        }
        self.persist(cx);
        cx.notify();
    }
    pub(super) fn ask_mark(&mut self, key: &str) {
        let ids = self.session().mark_targets(self.snap(), key);
        if !ids.is_empty() {
            self.dialog(Dialog::Mark(ids));
        }
    }
    pub(super) fn reading_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if matches!(key, "end" | "home" | "pageup" | "pagedown")
            || key == "space" && self.nav.is_none()
        {
            if let Pane::Code(view) = &self.pane {
                view.update(cx, |v, cx| v.page(key, cx));
            }
            return;
        }
        if self.session().hidden {
            return;
        }
        let list = self.nodes();
        if list.is_empty() {
            self.nav = None;
            return;
        }
        match key {
            "down" | "up" => {
                let next = self
                    .nav
                    .map(|n| {
                        if key == "down" {
                            n + 1
                        } else {
                            n.saturating_sub(1)
                        }
                    })
                    .unwrap_or_default()
                    .min(list.len() - 1);
                self.nav = Some(next);
                self.tree_handle.scroll_to_item(next);
            }
            "enter" | "space" => {
                if let Some(node) = self.nav.and_then(|n| list.get(n)) {
                    match (key, node) {
                        ("enter", Node::Group(m)) => self.module(m, cx),
                        ("enter", Node::File(m, f)) => self.open_file(m, f, None, cx),
                        (_, Node::Group(m)) => self.ask_mark(m),
                        (_, Node::File(_, f)) => self.toggle_one(f, cx),
                    }
                }
            }
            _ => (),
        }
    }
    fn read_checkbox(
        &self,
        id: impl Into<ElementId>,
        state: Mark,
        cx: &Context<Self>,
        on_change: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.p;
        let fill = match state {
            Mark::None => p.canvas,
            Mark::Some => p.action,
            Mark::All => color(0x0e7c5c),
        };
        row()
            .id(id)
            .flex_none()
            .size(px(28.))
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(p.raised))
            .child(
                row()
                    .justify_center()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if state == Mark::None { p.faint } else { fill })
                    .bg(fill)
                    .child(strong(state.symbol(), color(0xffffff), 13.).line_height(px(14.))),
            )
            .on_click(cx.listener(move |v, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                v.focus.focus(w);
                v.validation.clear();
                on_change(v, cx);
                cx.notify();
            }))
    }

    fn read_tree(&self, list: &[Node], cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let flat = s.mode == Mode::Flat;
        let coverage = s.plan().coverage_in(self.snap(), self.scope());
        let width = if self.short {
            s.sidebar.min(300)
        } else {
            s.sidebar
        };
        let mut tools = col()
            .flex_none()
            .gap_2()
            .px_3()
            .py_3()
            .child(Input::new(&self.search))
            .child(
                row()
                    .gap_1()
                    .child(self.btn(
                        "unread",
                        if self.only_unread {
                            "✓ 仅未读"
                        } else {
                            "仅未读"
                        },
                        if self.only_unread {
                            Kind::On
                        } else {
                            Kind::Quiet
                        },
                        cx,
                        |v, _, _| {
                            v.only_unread = !v.only_unread;
                            v.nav = None;
                        },
                    ))
                    .when(!flat, |el| {
                        el.child(self.btn(
                            "rank",
                            if self.importance.is_empty() {
                                "全部重要性 ▾".into()
                            } else {
                                format!("{}重要性 ▾", rank(&self.importance))
                            },
                            if self.importance.is_empty() {
                                Kind::Quiet
                            } else {
                                Kind::On
                            },
                            cx,
                            |v, _, _| v.dialog(Dialog::Rank),
                        ))
                    })
                    .when(flat, |el| {
                        let (read, total) =
                            self.scope().progress(&self.snap().sorted, &s.read_file_ids);
                        let action = if read == total {
                            "全部未读"
                        } else {
                            "全部已读"
                        };
                        el.child(
                            self.btn("all", action, Kind::Quiet, cx, |v, _, _| v.ask_mark(FLAT)),
                        )
                    })
                    .child(spacer())
                    .child(self.btn("hide", "收起", Kind::Quiet, cx, |v, _, cx| {
                        v.state().hidden = true;
                        v.nav = None;
                        v.persist(cx);
                    })),
            );
        if !self.query.is_empty() || self.only_unread || !self.importance.is_empty() {
            tools = tools.child(
                row()
                    .child(
                        label(
                            if self.scope().active() {
                                "整组勾选包含被筛选的功能文件"
                            } else {
                                "勾选整组仍影响全部文件"
                            },
                            p.weak,
                            11.,
                        )
                        .flex_1()
                        .truncate(),
                    )
                    .child(
                        self.btn("reset-filter", "清除", Kind::Link, cx, |v, w, cx| {
                            v.clear_filter(w, cx)
                        }),
                    ),
            );
        }
        let mut tree = col()
            .id("reader-tree")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.tree_handle)
            .p_1()
            .gap_0p5();
        if list.is_empty() {
            tree = tree.child(label("当前筛选下没有文件", p.weak, 13.).p_4());
        }
        for (i, node) in list.iter().enumerate() {
            let keyboard = self.nav == Some(i);
            let selected = match node {
                Node::Group(g) => self.selection.file.is_none() && s.selected == *g,
                Node::File(g, f) => s.key() == g && self.selection.file.as_deref() == Some(f),
            };
            let base = row()
                .flex_none()
                .gap_1()
                .rounded_md()
                .px_1()
                .border_1()
                .border_color(if keyboard {
                    p.accent
                } else {
                    color(0).opacity(0.)
                })
                .bg(if selected { p.accent_bg } else { p.panel })
                .hover(move |s| s.bg(if selected { p.accent_bg } else { p.raised }));
            match node {
                Node::Group(g) => {
                    let Some(m) = s.plan().group(g) else {
                        continue;
                    };
                    let (a, b, c) = (g.clone(), g.clone(), g.clone());
                    let (n, total) = self.scope().progress(&m.file_ids, &s.read_file_ids);
                    let mark = Mark::of_counts(n, total);
                    tree = tree.child(
                        base.h(px(42.))
                            .child(self.btn(
                                ("expand", i),
                                if s.collapsed.contains(g) && self.query.is_empty() {
                                    "▸"
                                } else {
                                    "▾"
                                },
                                Kind::Quiet,
                                cx,
                                move |v, _, cx| {
                                    if !v.state().collapsed.remove(&a) {
                                        v.state().collapsed.insert(a.clone());
                                    }
                                    v.nav = None;
                                    v.persist(cx);
                                },
                            ))
                            .child(
                                self.read_checkbox(("group-mark", i), mark, cx, move |v, _| {
                                    v.ask_mark(&b)
                                }),
                            )
                            .child(
                                row()
                                    .id(("open-group", i))
                                    .h_full()
                                    .flex_1()
                                    .gap_1()
                                    .cursor_pointer()
                                    .child(
                                        strong(
                                            m.title.clone(),
                                            if selected { p.accent } else { p.text },
                                            13.,
                                        )
                                        .flex_1()
                                        .truncate(),
                                    )
                                    .child(
                                        label(
                                            rank(&m.importance),
                                            match m.importance.as_str() {
                                                "high" => p.danger,
                                                "low" => p.good,
                                                _ => p.warn,
                                            },
                                            11.,
                                        )
                                        .flex_none(),
                                    )
                                    .child(label(format!("{n}/{total}"), p.weak, 12.).flex_none())
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.focus.focus(w);
                                        v.module(&c, cx);
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                Node::File(g, f) => {
                    let (a, b, c) = (g.clone(), f.clone(), f.clone());
                    let Some(file) = self.snap().file(f) else {
                        continue;
                    };
                    let read = s.read_file_ids.contains(f);
                    let shared = !flat && coverage.is_shared(f);
                    let path = file.path();
                    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
                    let path_hint = if parent.is_empty() {
                        String::new()
                    } else {
                        truncate_path(parent, (width as usize / 8).saturating_sub(9))
                    };
                    tree = tree.child(
                        base.pl(px(if flat { 4. } else { 24. }))
                            .h(px(if parent.is_empty() { 34. } else { 49. }))
                            .child(self.read_checkbox(
                                ("mark", i),
                                if read { Mark::All } else { Mark::None },
                                cx,
                                move |v, cx| v.toggle_one(&c, cx),
                            ))
                            .child(
                                row()
                                    .id(("open-file", i))
                                    .flex_1()
                                    .h_full()
                                    .gap_1()
                                    .cursor_pointer()
                                    .child(
                                        col()
                                            .flex_1()
                                            .child(
                                                label(
                                                    name.to_string(),
                                                    if selected {
                                                        p.accent
                                                    } else if read {
                                                        p.weak
                                                    } else {
                                                        p.text
                                                    },
                                                    13.,
                                                )
                                                .truncate(),
                                            )
                                            .when(!parent.is_empty(), |d| {
                                                d.child(label(path_hint, p.faint, 11.).truncate())
                                            }),
                                    )
                                    .when(shared, |d| d.child(badge("共享", p.shared)))
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.focus.focus(w);
                                        v.open_file(&a, &b, None, cx);
                                    })),
                            ),
                    );
                }
            }
        }
        col()
            .w(px(width as f32))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .child(tools)
            .child(tree)
    }

    fn overview(&self, cx: &Context<Self>) -> AnyElement {
        let p = self.p;
        let s = self.session();
        if s.mode == Mode::Flat || s.current().is_none() {
            return col()
                .items_center()
                .justify_center()
                .size_full()
                .gap_3()
                .child(logo(76.))
                .child(strong("选择一个文件开始阅读", p.text, 20.))
                .child(label(
                    "只显示当前文件的完整差异。勾选后才计为已读。",
                    p.weak,
                    14.,
                ))
                .into_any_element();
        }
        let m = s.current().unwrap();
        let coverage = s.plan().coverage_in(self.snap(), self.scope());
        let (n, total) = self.scope().progress(&m.file_ids, &s.read_file_ids);
        let key = m.id.clone();
        let mut body = col()
            .flex_none()
            .w_full()
            .max_w(px(720.))
            .gap_4()
            .child(
                row()
                    .flex_none()
                    .gap_2()
                    .child(strong(m.title.clone(), p.text, 24.).truncate())
                    .child(level(p, &m.importance))
                    .when(m.missing(), |el| el.child(badge("待补充", p.warn)))
                    .child(spacer())
                    .child(label(format!("已读 {n} / {total}"), p.weak, 12.).flex_none())
                    .child(self.btn(
                        "whole",
                        if n == total {
                            "整组未读"
                        } else {
                            "整组已读"
                        },
                        Kind::Normal,
                        cx,
                        move |v, _, _| v.ask_mark(&key),
                    )),
            )
            .child(
                label(
                    if m.purpose.is_empty() {
                        "待补充目的".into()
                    } else {
                        m.purpose.clone()
                    },
                    p.text,
                    16.,
                )
                .line_height(px(25.))
                .flex_none(),
            )
            .child(
                row()
                    .flex_none()
                    .gap_3()
                    .bg(p.panel)
                    .rounded_lg()
                    .px_4()
                    .py_3()
                    .child(strong("重要原因", p.weak, 13.).flex_none())
                    .child(
                        label(
                            if m.reason.is_empty() {
                                "待补充".into()
                            } else {
                                m.reason.clone()
                            },
                            p.text,
                            14.,
                        )
                        .line_height(px(21.))
                        .flex_1(),
                    ),
            )
            .child(strong("建议先核查", p.text, 16.).flex_none());
        let focus = m.focus.iter().filter(|q| self.scope().includes(&q.file_id));
        if focus.clone().next().is_none() {
            let hint = if m.focus.is_empty() {
                "核查点待补充，可直接从文件树阅读。"
            } else {
                "本组核查点均在测试或文档中，可从文件树阅读功能改动。"
            };
            body = body.child(label(hint, p.weak, 14.));
        }
        for (i, q) in focus.enumerate() {
            let (g, id) = (m.id.clone(), q.file_id.clone());
            let Some(f) = self.snap().file(&id) else {
                continue;
            };
            let target = q.target();
            let stripe = if target.is_none() { p.warn } else { p.accent };
            let name = truncate_path(f.path(), if self.short { 44 } else { 70 });
            body = body.child(
                row()
                    .flex_none()
                    .items_start()
                    .gap_3()
                    .bg(p.panel)
                    .rounded_md()
                    .border_l(px(3.))
                    .border_color(stripe)
                    .px_3()
                    .py_2()
                    .child(badge(format!("{:02}", i + 1), stripe))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(strong(q.question.clone(), p.text, 15.).line_height(px(23.)))
                            .child(label(q.rationale.clone(), p.weak, 13.).line_height(px(20.)))
                            .child(
                                row()
                                    .when_some(target, |el, _| {
                                        el.child(self.btn(
                                            ("go", i),
                                            format!("打开 {name} · {}  ↗", q.location()),
                                            Kind::Link,
                                            cx,
                                            move |v, _, cx| v.open_file(&g, &id, target, cx),
                                        ))
                                    })
                                    .when(target.is_none(), |el| {
                                        el.child(label(format!("{name} · 定位待补充"), p.warn, 13.))
                                    }),
                            ),
                    ),
            );
        }
        let mut details = col()
            .flex_none()
            .gap_2()
            .pt_4()
            .border_t_1()
            .border_color(p.line)
            .child(strong("阅读范围", p.text, 15.))
            .child(
                label(
                    if m.scope.is_empty() {
                        "待补充".into()
                    } else {
                        m.scope.clone()
                    },
                    p.weak,
                    14.,
                )
                .line_height(px(22.)),
            );
        for id in &m.file_ids {
            if !coverage.is_shared(id) {
                continue;
            }
            let others = coverage.owners[id]
                .iter()
                .filter(|k| **k != m.id)
                .filter_map(|k| s.plan().group(k))
                .map(|g| g.title.as_str())
                .collect::<Vec<_>>()
                .join("、");
            let why = m.shared_reasons.get(id).map_or("待补充", String::as_str);
            if let Some(f) = self.snap().file(id) {
                details = details.child(
                    label(
                        format!("共享  {}  ·  {others}  ·  {why}", f.path()),
                        p.shared,
                        13.,
                    )
                    .line_height(px(21.)),
                );
            }
        }
        for src in s
            .plan()
            .sources
            .iter()
            .filter(|src| m.source_ids.contains(&src.id))
        {
            details = details.child(label(
                format!("{}  ·  {}  ·  {}", src.status, src.label, src.locator),
                p.weak,
                12.,
            ));
        }
        col()
            .id("overview")
            .size_full()
            .items_center()
            .overflow_y_scroll()
            .track_scroll(&self.detail_handle)
            .p(px(if self.short { 22. } else { 30. }))
            .child(body.child(details).child(row().flex_none().child(self.btn(
                "sources",
                "查看依据",
                Kind::Normal,
                cx,
                |v, _, _| v.dialog(Dialog::Sources),
            ))))
            .into_any_element()
    }

    fn file_panel(&self, id: &str, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let Some(f) = self.snap().file(id) else {
            return col().child("找不到该文件");
        };
        let paths = if f.kind == "renamed" {
            format!("{} → {}", f.old_path.as_deref().unwrap_or(""), f.path())
        } else {
            f.path().to_string()
        };
        let flat = s.mode == Mode::Flat;
        let group = (!flat).then(|| s.current()).flatten();
        let read = s.read_file_ids.contains(id);
        let (a, b) = (id.to_owned(), id.to_owned());
        let (path, key) = (paths.clone(), s.key().to_owned());
        let mut bar = row()
            .flex_none()
            .gap_2()
            .child(self.btn(
                "overview",
                if flat {
                    "‹ 文件列表"
                } else {
                    "‹ 返回概览"
                },
                Kind::Quiet,
                cx,
                |v, _, cx| {
                    v.reset_pane(cx);
                    v.persist(cx);
                },
            ))
            .when_some(group, |el, m| el.child(level(p, &m.importance)))
            .child(
                strong(
                    format!(
                        "{}  /  {}",
                        group.map_or(
                            if self.scope().active() {
                                "功能文件"
                            } else {
                                "全部文件"
                            },
                            |m| &m.title
                        ),
                        truncate_path(&paths, 65)
                    ),
                    p.text,
                    14.,
                )
                .flex_1()
                .truncate(),
            )
            .child(badge(f.status(), p.weak))
            .child(self.btn(
                "copy-path",
                "复制路径",
                Kind::Quiet,
                cx,
                move |v, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                    v.toast("已复制完整相对路径", cx);
                },
            ))
            .child(self.btn(
                "read",
                if read {
                    "✓ 已读"
                } else {
                    "□ 标记已读"
                },
                if read { Kind::On } else { Kind::Normal },
                cx,
                move |v, _, cx| v.toggle_one(&a, cx),
            ));
        if self.short {
            bar = bar.gap_1();
        }
        let mut top = col()
            .px_3()
            .py_2()
            .gap_1()
            .flex_none()
            .border_b_1()
            .border_color(p.line)
            .child(bar);
        if let Some(m) = group {
            let mut notes = col()
                .id("file-focus")
                .max_h(px(118.))
                .overflow_y_scroll()
                .gap_1();
            let mut any = false;
            for (i, h) in m.focus.iter().enumerate().filter(|(_, h)| h.file_id == id) {
                any = true;
                let (g, refid, pos) = (m.id.clone(), h.file_id.clone(), h.target());
                notes = notes.child(
                    row()
                        .flex_none()
                        .gap_2()
                        .child(self.btn(
                            ("focus-link", i),
                            h.location(),
                            if pos.is_some() {
                                Kind::On
                            } else {
                                Kind::Disabled
                            },
                            cx,
                            move |v, _, cx| v.open_file(&g, &refid, pos, cx),
                        ))
                        .child(
                            label(h.question.clone(), p.text, 13.)
                                .line_height(px(20.))
                                .flex_1(),
                        ),
                );
            }
            if !any {
                notes = notes.child(
                    label(
                        m.shared_reasons
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| "本文件核查点待补充".into()),
                        p.weak,
                        13.,
                    )
                    .px_2(),
                );
            }
            top = top.child(notes);
        }
        let mut panel = col().flex_1().child(top);
        match &self.pane {
            Pane::Overview => panel,
            Pane::Loading => panel.child(row().flex_1().justify_center().child(label(
                "正在加载当前文件…",
                p.weak,
                14.,
            ))),
            Pane::Code(entity) => panel.child(div().flex_1().min_h_0().child(entity.clone())),
            Pane::Failed(err) => panel.child(
                col()
                    .flex_1()
                    .p_5()
                    .gap_4()
                    .child(strong("当前文件无法读取", p.danger, 16.))
                    .child(label(
                        format!("{err}。请重新打开完整阅读包，或让 Agent 重新获取该快照。"),
                        p.weak,
                        14.,
                    ))
                    .child(
                        row()
                            .gap_2()
                            .child(self.btn(
                                "retry-file",
                                "重试",
                                Kind::Primary,
                                cx,
                                move |v, _, cx| v.open_file(&key, &b, None, cx),
                            ))
                            .child(self.btn(
                                "repair",
                                "重新打开包",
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
                        .unwrap_or_else(|| "此侧不存在".into());
                    let detail = self
                        .snap()
                        .meta(id, side)
                        .map(|info| {
                            format!(
                                "{} · {} 字节",
                                if info.lines.is_none() {
                                    "二进制或无法解码"
                                } else {
                                    "UTF-8 文本"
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
                            if side == 0 { "变更前" } else { "变更后" },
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
                        .child(strong("二进制或无法解码，保留两侧元数据", p.text, 16.))
                        .child(
                            row()
                                .rounded_lg()
                                .bg(p.panel)
                                .child(metadata(0))
                                .child(metadata(1)),
                        )
                        .child(label(
                            if f.before_ref == f.after_ref {
                                "内容未变"
                            } else {
                                "两侧内容不同，无法按文本逐行比较。"
                            },
                            p.weak,
                            14.,
                        )),
                );
                panel
            }
        }
    }
    pub(super) fn reading(&self, cx: &Context<Self>) -> Div {
        let nodes = self.nodes();
        let p = self.p;
        let s = self.session();
        let hidden = s.hidden;
        let filtered = self
            .selection
            .file
            .as_ref()
            .is_some_and(|id| !nodes.contains(&Node::File(s.key().into(), id.clone())));
        let mut body = col().flex_1().h_full().overflow_hidden();
        if hidden || filtered {
            body = body.child(
                row()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .bg(p.panel)
                    .gap_3()
                    .when(hidden, |el| {
                        el.child(self.btn(
                            "show-tree",
                            "显示导航",
                            Kind::Normal,
                            cx,
                            |v, _, cx| {
                                v.state().hidden = false;
                                v.persist(cx);
                            },
                        ))
                    })
                    .when(filtered, |el| {
                        el.child(label("当前文件在列表中不可见", p.weak, 13.))
                            .child(self.btn(
                                "show-file",
                                "显示当前文件",
                                Kind::Link,
                                cx,
                                |v, w, cx| {
                                    v.clear_filter(w, cx);
                                    v.state().hidden = false;
                                    let id = v.session().selected.clone();
                                    v.state().collapsed.remove(&id);
                                    v.persist(cx);
                                },
                            ))
                    }),
            );
        }
        if let Some(id) = &self.selection.file {
            body = body.child(self.file_panel(id, cx));
        } else {
            body = body.child(self.overview(cx));
        }
        row()
            .flex_1()
            .min_h_0()
            .items_start()
            .when(!hidden, |el| {
                el.child(self.read_tree(&nodes, cx)).child(
                    div()
                        .id("sash")
                        .flex_none()
                        .w(px(5.))
                        .h_full()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .border_l_1()
                        .border_color(p.line)
                        .hover(move |s| s.bg(p.accent_bg))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|v, _, _, _| {
                                v.dragging = true;
                            }),
                        ),
                )
            })
            .child(body)
    }
}
