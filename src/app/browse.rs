//! Code navigation is an overlay on one comparison. It never selects a
//! different feature, toggles a read mark or writes source files.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct Pending(Option<Arc<AtomicBool>>);
impl Pending {
    fn start(&mut self) -> Arc<AtomicBool> {
        self.stop();
        let flag = Arc::new(AtomicBool::new(false));
        self.0 = Some(flag.clone());
        flag
    }
    fn stop(&mut self) {
        if let Some(flag) = self.0.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }
    fn active(&self) -> bool {
        self.0.is_some()
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop();
    }
}
struct Peek {
    link: Link,
    point: Point<Pixels>,
    dest: Option<Location>,
    first: usize,
    lines: Vec<String>,
    count: usize,
    limited: bool,
}
pub(super) struct Browse {
    pub(super) catalog: Arc<Catalog>,
    scan: Pending,
    hover: Pending,
    jump: Pending,
    search: Pending,
    peek: Option<Peek>,
    choices: Vec<Location>,
    pub(super) history: Vec<(Location, Entity<CodeView>)>,
    pub(super) field: Entity<InputState>,
    pub(super) path_field: Entity<InputState>,
    path_guard: std::rc::Rc<std::cell::Cell<bool>>,
    search_at: Option<usize>,
    origin: Origin,
    sensitive: bool,
    results: Matches,
    problem: String,
    scroll: ScrollHandle,
}
pub(super) fn hint() -> &'static str {
    tr(
        "输入代码或文字，搜索整个项目",
        "Type code or text to search the whole project",
    )
}
impl Browse {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Reader>) -> Self {
        let field = cx.new(|cx| {
            InputState::new(w, cx)
                .validate(|text, _| !text.contains(['\n', '\r']))
                .placeholder(hint())
        });
        cx.subscribe(&field, |v, _, event: &InputEvent, cx| {
            if v.book.is_some() && v.browse.show_results() && matches!(event, InputEvent::Change) {
                v.run_search(cx)
            }
        })
        .detach();
        let path_guard = std::rc::Rc::new(std::cell::Cell::new(false));
        let allow_path = path_guard.clone();
        let path_field = cx.new(|cx| InputState::new(w, cx).validate(move |_, _| allow_path.get()));
        Self {
            catalog: Arc::default(),
            scan: Pending::default(),
            hover: Pending::default(),
            jump: Pending::default(),
            search: Pending::default(),
            peek: None,
            choices: vec![],
            history: vec![],
            field,
            path_field,
            path_guard,
            search_at: None,
            origin: Origin::After,
            sensitive: false,
            results: Matches::default(),
            problem: String::new(),
            scroll: ScrollHandle::new(),
        }
    }
    pub(super) fn leave(&mut self) {
        self.hover.stop();
        self.peek = None;
    }
    pub(super) fn pause_navigation(&mut self) {
        self.leave();
        self.jump.stop();
    }
    pub(super) fn clear(&mut self) {
        self.pause_navigation();
        self.choices.clear();
        self.history.clear();
        self.search_at = None;
        self.search.stop();
        self.results = Matches::default();
        self.problem.clear();
    }
    pub(super) fn reset(&mut self) {
        self.scan.stop();
        self.clear();
        self.catalog = Arc::default();
        self.origin = Origin::After;
    }
    #[cfg(reader_test_frames)]
    pub(super) fn previewed(&self) -> Option<&Location> {
        self.peek.as_ref().and_then(|peek| peek.dest.as_ref())
    }
    #[cfg(reader_test_frames)]
    pub(super) fn peek_open(&self) -> bool {
        self.peek.is_some()
    }
    #[cfg(reader_test_frames)]
    pub(super) fn found_count(&self) -> Option<usize> {
        (!self.search.active()).then_some(self.results.hits.len())
    }
    pub(super) fn scanning(&self) -> bool {
        self.scan.active()
    }
    pub(super) fn show_results(&self) -> bool {
        self.search_at == Some(self.history.len())
    }
    pub(super) fn dismiss_peek(&mut self) -> bool {
        let had = self.peek.is_some();
        self.leave();
        had
    }
    pub(super) fn back(&mut self) -> bool {
        self.leave();
        if self.jump.active() {
            self.jump.stop();
            return true;
        }
        if !self.choices.is_empty() {
            self.choices.clear();
            return true;
        }
        if self.show_results() {
            self.search.stop();
            self.search_at = None;
            return true;
        }
        self.history.pop().is_some()
    }
}

impl Reader {
    pub(super) fn bind_workspace(&mut self, cx: &mut Context<Self>) {
        self.close_dialog();
        let id = self.session().snapshot_id.clone();
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("关联工作区", "Bind Workspace").into()),
        });
        cx.spawn(async move |v, cx| {
            let Ok(Ok(Some(dirs))) = request.await else {
                return;
            };
            let _ = v.update(cx, |v, cx| {
                if v.book.is_some()
                    && v.session().snapshot_id == id
                    && let Some(path) = dirs.into_iter().next()
                {
                    v.set_workspace(Some(path), cx);
                }
            });
        })
        .detach();
    }
    pub(super) fn set_workspace(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.close_dialog();
        self.browse.clear();
        if root.is_none() {
            self.state().workspace = None;
            self.persist(cx);
        }
        self.scan_workspace(root, cx);
        cx.notify();
    }
    pub(super) fn scan_workspace(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.browse.scan.stop();
        self.browse.leave();
        self.explorer.invalidate();
        let Some(path) = root else {
            Arc::make_mut(&mut self.browse.catalog).set_workspace(None);
            self.browse.origin = Origin::After;
            return;
        };
        let flag = self.browse.scan.start();
        let cancel = flag.clone();
        let job = cx
            .background_executor()
            .spawn(async move { Workspace::scan(&path, &cancel) });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = v.update(cx, |v, cx| {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                v.browse.scan.stop();
                match result {
                    Ok(index) => {
                        if v.session().workspace.as_ref() != Some(&index.root) {
                            v.state().workspace = Some(index.root.clone());
                            v.persist(cx);
                        }
                        Arc::make_mut(&mut v.browse.catalog).set_workspace(Some(Arc::new(index)));
                        v.explorer.invalidate();
                        if v.browse.search_at.is_none() || v.browse.origin == Origin::Workspace {
                            v.browse.origin = Origin::Workspace;
                            if v.browse.show_results() {
                                v.run_search(cx);
                            }
                        }
                    }
                    Err(e) => {
                        if v.browse.origin == Origin::Workspace {
                            if v.browse.catalog.workspace.is_none() {
                                v.browse.origin = Origin::After;
                            }
                            if v.browse.show_results() {
                                v.run_search(cx);
                            }
                        }
                        v.toast(
                            trf!("无法读取工作区 · {e:#}", "Cannot read workspace · {e:#}"),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn active_code(&self) -> Option<&Entity<CodeView>> {
        if self.browse.show_results() || !self.browse.choices.is_empty() {
            return None;
        }
        if let Some((_, view)) = self.browse.history.last() {
            return Some(view);
        }
        if let Pane::Code(view) = &self.pane {
            Some(view)
        } else {
            None
        }
    }
    pub(super) fn watch_code(&self, view: &Entity<CodeView>, cx: &mut Context<Self>) {
        cx.subscribe(view, |v, source, e: &Inspect, cx| {
            if v.active_code() != Some(&source) || v.dialog.is_some() {
                return;
            }
            match e {
                Inspect::Hover(link, point) => v.locate(link.clone(), Some(*point), false, cx),
                Inspect::Follow(link) => v.locate(link.clone(), None, true, cx),
                Inspect::Open(loc) => v.open_source(loc.clone(), 0, cx),
                Inspect::Leave => v.browse.leave(),
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(view, |v, source, split: &SplitMoved, cx| {
            if matches!(&v.pane,Pane::Code(current) if current==&source) {
                v.state().split = split.0;
                v.persist(cx);
            }
        })
        .detach();
        cx.subscribe(view, |v, source, _: &ReviewComplete, cx| {
            if matches!(&v.pane, Pane::Code(current) if current == &source) {
                v.complete_review(cx);
            }
        })
        .detach();
    }
    fn locate(
        &mut self,
        link: Link,
        at: Option<Point<Pixels>>,
        immediate: bool,
        cx: &mut Context<Self>,
    ) {
        // A re-export through an unchanged workspace file can be edited even
        // if both endpoints are snapshots. Reuse only a fully offline lookup.
        if at.is_none()
            && let Some(peek) = self.browse.peek.take()
            && peek.count == 1
            && !peek.limited
            && self.browse.catalog.workspace.is_none()
            && peek.link == link
            && let Some(dest) = peek.dest
        {
            self.open_source(dest, 0, cx);
            return;
        }
        self.browse.leave();
        let flag = if at.is_some() {
            if self.browse.jump.active() {
                return;
            }
            self.browse.hover.start()
        } else {
            self.browse.jump.start()
        };
        let cancel = flag.clone();
        let catalog = self.browse.catalog.clone();
        let term = link.token.text.clone();
        let origin = link.source.version;
        let job = cx.background_executor().spawn(async move {
            if at.is_some() && !immediate {
                Timer::after(Duration::from_millis(145)).await;
            }
            if cancel.load(Ordering::Relaxed) {
                return (vec![], None);
            }
            let mut preview = prouse::navigation::DefinitionPreview::default();
            let points = catalog.definitions(&link, &cancel, at.map(|_| &mut preview));
            let peek = at.and_then(|point| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let Some(dest) = points.first().cloned() else {
                    return immediate.then_some(Peek {
                        link,
                        point,
                        dest: None,
                        first: 0,
                        lines: vec![],
                        count: 0,
                        limited: preview.limited,
                    });
                };
                if preview.first == 0 {
                    return None;
                }
                Some(Peek {
                    link,
                    point,
                    dest: Some(dest),
                    first: preview.first,
                    lines: preview.lines,
                    count: points.len(),
                    limited: preview.limited,
                })
            });
            (points, peek)
        });
        let handle = self.window;
        cx.spawn(async move |v, cx| {
            let (mut points, peek) = job.await;
            let _ = handle.update(cx, |_, w, cx| {
                v.update(cx, |v, cx| {
                    if flag.load(Ordering::Relaxed) {
                        return;
                    }
                    if at.is_some() {
                        v.browse.hover.stop();
                        if v.dialog.is_none() {
                            v.browse.peek = peek;
                        }
                    } else {
                        v.browse.jump.stop();
                        match points.len() {
                            0 => {
                                v.search_panel(origin, w, cx);
                                if v.browse.field.read(cx).value().as_ref() == term.as_str() {
                                    v.run_search(cx);
                                } else {
                                    // InputEvent::Change schedules the only search.
                                    v.browse
                                        .field
                                        .update(cx, |field, cx| field.set_value(term, w, cx));
                                }
                                v.toast(tr("未找到唯一定义，已改为搜索相关代码", "No unique definition found; searching related code instead"), cx);
                            }
                            1 => v.open_source(points.remove(0), 0, cx),
                            _ => v.browse.choices = points,
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
    pub(super) fn open_source(&mut self, loc: Location, len: usize, cx: &mut Context<Self>) {
        self.browse.leave();
        let flag = self.browse.jump.start();
        let catalog = self.browse.catalog.clone();
        let source = loc.source.clone();
        let job = cx
            .background_executor()
            .spawn(async move { catalog.read(&source).map(prouse::code::SourceText::prepare) });
        let handle = self.window;
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = handle.update(cx, |_, window, cx| {
                v.update(cx, |v, cx| {
                    if flag.load(Ordering::Relaxed) {
                        return;
                    }
                    v.browse.jump.stop();
                    match result {
                        Ok(text) => {
                            let (font, dark) = (v.session().font, v.session().dark);
                            let view = cx
                                .new(|cx| CodeView::source(text, &loc, len, font as f32, dark, cx));
                            v.watch_code(&view, cx);
                            v.browse.choices.clear();
                            const HISTORY_BUDGET: usize = 48 * 1024 * 1024;
                            let mut bytes = view.read(cx).document_size()
                                + v.browse
                                    .history
                                    .iter()
                                    .map(|(_, view)| view.read(cx).document_size())
                                    .sum::<usize>();
                            while !v.browse.history.is_empty()
                                && (v.browse.history.len() >= 12 || bytes > HISTORY_BUDGET)
                            {
                                bytes = bytes
                                    .saturating_sub(v.browse.history[0].1.read(cx).document_size());
                                v.browse.history.remove(0);
                                v.browse.search_at =
                                    v.browse.search_at.map(|pos| pos.saturating_sub(1));
                            }
                            v.browse.history.push((loc, view));
                            v.sync_source_path(window, cx);
                        }
                        Err(e) => v.toast(trf!("无法预览 · {e:#}", "Cannot preview · {e:#}"), cx),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn sync_source_path(&self, w: &mut Window, cx: &mut Context<Self>) {
        let desired = self
            .browse
            .history
            .last()
            .map(|(loc, _)| format!("{}:{}", loc.source.path, loc.line))
            .unwrap_or_default();
        if self.browse.path_field.read(cx).value().as_ref() != desired.as_str() {
            self.browse.path_guard.set(true);
            self.browse
                .path_field
                .update(cx, |field, cx| field.set_value(desired, w, cx));
            self.browse.path_guard.set(false);
        }
    }
    pub(super) fn restore_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.sync_source_path(w, cx);
        if self.browse.show_results() {
            self.browse.field.update(cx, |field, cx| field.focus(w, cx));
        } else {
            if self.book.is_some() && self.browse.history.is_empty() {
                self.restore_selection();
            }
            self.focus.focus(w);
        }
    }
    fn search_panel(&mut self, origin: Origin, w: &mut Window, cx: &mut Context<Self>) {
        self.browse.pause_navigation();
        self.browse.choices.clear();
        self.browse.search_at = Some(self.browse.history.len());
        self.browse.origin = origin;
        self.browse.field.update(cx, |state, cx| state.focus(w, cx));
        cx.notify();
    }
    pub(super) fn show_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let origin = if self.browse.scanning() || self.browse.catalog.workspace.is_some() {
            Origin::Workspace
        } else {
            self.browse.origin
        };
        self.search_panel(origin, w, cx);
        self.run_search(cx);
    }
    fn run_search(&mut self, cx: &mut Context<Self>) {
        let b = &mut self.browse;
        b.jump.stop();
        b.search.stop();
        b.scroll = ScrollHandle::new();
        b.problem.clear();
        b.results = Matches::default();
        let query = b.field.read(cx).value().to_string();
        cx.notify();
        if query.trim().is_empty() || b.origin == Origin::Workspace && b.scanning() {
            return;
        }
        let flag = b.search.start();
        let (origin, sensitive) = (b.origin, b.sensitive);
        let catalog = b.catalog.clone();
        let cancel = flag.clone();
        let job = cx.background_executor().spawn(async move {
            Timer::after(Duration::from_millis(175)).await;
            catalog.search(&query, origin, sensitive, &cancel)
        });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = v.update(cx, |v, cx| {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                v.browse.search.stop();
                match result {
                    Ok(hits) => v.browse.results = hits,
                    Err(e) => v.browse.problem = format!("{e:#}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Reader {
    pub(super) fn peek(&self, w: &Window, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if self.dialog.is_some() {
            return None;
        }
        let item = self.browse.peek.as_ref()?;
        let p = self.p;
        let width = f32::from(w.viewport_size().width);
        let height = f32::from(w.viewport_size().height);
        let min_left = self.sidebar_width(width) + 12.;
        let right = width - self.explorer_width(width) - 12.;
        let size = (right - min_left).clamp(300., 620.);
        let top = f32::from(item.point.y);
        let row_count = item.lines.len().max(1);
        let extent = if item.dest.is_some() {
            52. + row_count as f32 * 19.
        } else {
            46.
        };
        let top = if top + extent + 24. < height {
            top + 19.
        } else {
            (top - extent - 18.).max(4.)
        };
        let left = (f32::from(item.point.x) - 75.).clamp(min_left, (right - size).max(min_left));
        let link = item.link.clone();
        let card = col()
            .id("peek-source")
            .absolute()
            .occlude()
            .left(px(left))
            .top(px(top))
            .w(px(size))
            .bg(p.canvas)
            .border_1()
            .border_color(p.line)
            .rounded_lg()
            .shadow_lg()
            .overflow_hidden()
            .py_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let Some(loc) = &item.dest else {
            return Some(
                card.child(
                    row()
                        .gap_2()
                        .px_3()
                        .child(
                            strong(item.link.token.text.clone(), p.text, 12.)
                                .flex_none()
                                .max_w(px(220.))
                                .truncate(),
                        )
                        .child(
                            label(
                                if item.limited {
                                    tr("局部未找到定义", "No definition in partial results")
                                } else {
                                    tr("未找到本地定义", "No local definition found")
                                },
                                p.weak,
                                12.,
                            )
                            .flex_1()
                            .truncate(),
                        )
                        .when(self.browse.catalog.workspace.is_none(), |el| {
                            el.child(self.btn(
                                "peek-bind-workspace",
                                tr("关联工作区", "Bind Workspace"),
                                Kind::Link,
                                cx,
                                |v, _, cx| v.bind_workspace(cx),
                            ))
                        })
                        .child(self.btn(
                            "peek-search",
                            tr("在项目中搜索", "Search in Project"),
                            Kind::Link,
                            cx,
                            move |v, w, cx| {
                                let term = link.token.text.clone();
                                if let Some(code) = v.active_code().cloned() {
                                    code.update(cx, |c, cx| c.clear_peek(cx));
                                }
                                v.search_panel(link.source.version, w, cx);
                                if v.browse.field.read(cx).value().as_ref() == term.as_str() {
                                    v.run_search(cx);
                                } else {
                                    v.browse
                                        .field
                                        .update(cx, |field, cx| field.set_value(term, w, cx));
                                }
                            },
                        )),
                ),
            );
        };
        let jump_link = link.clone();
        Some(
            card.cursor_pointer()
                .child(
                    row()
                        .gap_2()
                        .px_3()
                        .pb_2()
                        .child(badge(loc.source.origin.label(), p.accent))
                        .child(
                            strong(format!("{}:{}", loc.source.path, loc.line), p.text, 12.)
                                .flex_1()
                                .truncate(),
                        )
                        .child(label(
                            if item.limited {
                                tr(
                                    "局部结果 · 点击查找全部",
                                    "Partial results · click to find all",
                                )
                                .into()
                            } else if item.count > 1 {
                                trf!(
                                    "{} 个定义 · 点击选择",
                                    "{} definitions · click to choose",
                                    item.count
                                )
                            } else {
                                tr("点击 / 双击跳转", "Click / double-click to jump").into()
                            },
                            p.weak,
                            12.,
                        )),
                )
                .children(item.lines.iter().enumerate().map(|(i, line)| {
                    let n = item.first + i;
                    row()
                        .gap_2()
                        .px_2()
                        .h(px(19.))
                        .font_family("Menlo")
                        .when(n == loc.line, |el| el.bg(p.accent_bg))
                        .child(label(n.to_string(), p.faint, 11.).w(px(39.)).text_right())
                        .child(label(line.clone(), p.text, 12.).flex_1().truncate())
                }))
                .on_click(cx.listener(move |v, _, w, cx| {
                    cx.stop_propagation();
                    v.focus.focus(w);
                    if let Some(code) = v.active_code().cloned() {
                        code.update(cx, |c, cx| c.clear_peek(cx));
                    }
                    v.locate(jump_link.clone(), None, true, cx);
                })),
        )
    }
    fn back_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.btn(
            "go-back",
            tr("‹ 返回", "‹ Back"),
            Kind::Quiet,
            cx,
            |v, w, cx| {
                v.browse.back();
                v.restore_focus(w, cx);
            },
        )
    }
    pub(super) fn browse_panel(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.p;
        let b = &self.browse;
        let shell = col().flex_1().overflow_hidden();
        let top = row()
            .h(px(42.))
            .flex_none()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(p.line)
            .child(self.back_button(cx));
        if !b.choices.is_empty() {
            return Some(
                shell
                    .child(
                        top.child(
                            strong(
                                trf!("{} 个候选定义", "{} candidate definitions", b.choices.len()),
                                p.text,
                                14.,
                            )
                            .flex_1()
                            .truncate(),
                        )
                        .when(self.zen, |el| el.child(self.exit_zen_button(cx))),
                    )
                    .child(
                        col()
                            .id("choose-definition")
                            .overflow_y_scroll()
                            .p_2()
                            .children(b.choices.iter().cloned().enumerate().map(|(i, dest)| {
                                row()
                                    .id(("dest", i))
                                    .gap_2()
                                    .h(px(32.))
                                    .flex_none()
                                    .px_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.raised))
                                    .child(badge(dest.source.origin.label(), p.accent))
                                    .child(
                                        label(
                                            format!("{}:{}", dest.source.path, dest.line),
                                            p.text,
                                            13.,
                                        )
                                        .truncate(),
                                    )
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.focus.focus(w);
                                        v.open_source(dest.clone(), 0, cx);
                                    }))
                            })),
                    ),
            );
        }
        if b.show_results() {
            let mut filters = row().flex_none().gap_1().px_2().py_2();
            for (i, origin) in [Origin::Workspace, Origin::After, Origin::Before]
                .into_iter()
                .enumerate()
            {
                if origin == Origin::Workspace && b.catalog.workspace.is_none() && !b.scanning() {
                    filters = filters.child(self.btn(
                        "connect-search",
                        tr("关联工作区", "Bind Workspace"),
                        Kind::Link,
                        cx,
                        |v, _, cx| v.bind_workspace(cx),
                    ));
                    continue;
                }
                filters = filters.child(self.btn(
                    ("origin", i),
                    origin.label(),
                    if b.origin == origin {
                        Kind::On
                    } else {
                        Kind::Quiet
                    },
                    cx,
                    move |v, _, cx| {
                        v.browse.origin = origin;
                        v.run_search(cx);
                    },
                ));
            }
            let n = b.results.hits.len();
            let status = if !b.problem.is_empty() {
                b.problem.clone()
            } else if b.scanning() && b.origin == Origin::Workspace {
                tr("正在读取工作区…", "Reading workspace…").into()
            } else if b.search.active() {
                tr("正在搜索…", "Searching…").into()
            } else if b.field.read(cx).value().trim().is_empty() {
                match b.origin {
                    Origin::Workspace => tr(
                        "搜索工作区所有可读源码，包括未改动的文件",
                        "Searches all readable source in the workspace, including unchanged files",
                    )
                    .into(),
                    _ => tr(
                        "搜索所选版本的改动文件",
                        "Searches changed files in the selected version",
                    )
                    .into(),
                }
            } else if b.results.limited {
                if b.results.skipped > 0 {
                    trf!(
                        "前 300 处匹配 · 跳过 {} 个不可读文件",
                        "First 300 matches · skipped {} unreadable file(s)",
                        b.results.skipped
                    )
                } else {
                    tr(
                        "仅列出前 300 处结果，请缩小范围",
                        "Showing the first 300 results only; narrow your search",
                    )
                    .into()
                }
            } else if b.results.skipped > 0 {
                trf!(
                    "{n} 处匹配 · 跳过 {} 个不可读文件",
                    "{n} match(es) · skipped {} unreadable file(s)",
                    b.results.skipped
                )
            } else {
                trf!("{n} 处匹配", "{n} match(es)")
            };
            return Some(
                shell
                    .child(
                        top.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .on_action(cx.listener(
                                    |v, _: &gpui_component::input::Enter, w, cx| {
                                        cx.stop_propagation();
                                        if !v.browse.search.active()
                                            && let Some(hit) =
                                                v.browse.results.hits.first().cloned()
                                        {
                                            v.focus.focus(w);
                                            v.open_source(hit.location, hit.matched.len(), cx);
                                        }
                                    },
                                ))
                                .child(Input::new(&b.field).cleanable(true)),
                        )
                        .child(self.btn(
                            "match-case",
                            "Aa",
                            if b.sensitive { Kind::On } else { Kind::Quiet },
                            cx,
                            |v, _, cx| {
                                v.browse.sensitive = !v.browse.sensitive;
                                v.run_search(cx);
                            },
                        ))
                        .when(self.zen, |el| el.child(self.exit_zen_button(cx))),
                    )
                    .child(filters)
                    .child(
                        row()
                            .px_3()
                            .pb_2()
                            .flex_none()
                            .child(label(status, p.weak, 12.).flex_1().min_w_0().truncate()),
                    )
                    .child(
                        col()
                            .flex_1()
                            .id("results")
                            .track_scroll(&b.scroll)
                            .overflow_y_scroll()
                            .px_2()
                            .children(b.results.hits.iter().enumerate().map(|(i, hit)| {
                                let loc = hit.location.clone();
                                let len = hit.matched.len();
                                let run = HighlightStyle {
                                    color: Some(p.accent),
                                    background_color: Some(p.accent_bg),
                                    ..Default::default()
                                };
                                col()
                                    .id(("result", i))
                                    .flex_none()
                                    .rounded_md()
                                    .gap_1()
                                    .p_2()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.raised))
                                    .child(
                                        row().flex_none().child(
                                            strong(
                                                format!("{}:{}", loc.source.path, loc.line),
                                                p.weak,
                                                12.,
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                        ),
                                    )
                                    .child(
                                        row().flex_none().child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .font_family("Menlo")
                                                .text_size(px(12.))
                                                .truncate()
                                                .child(
                                                    StyledText::new(hit.snippet.clone())
                                                        .with_highlights([(
                                                            hit.matched.clone(),
                                                            run,
                                                        )]),
                                                ),
                                        ),
                                    )
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.focus.focus(w);
                                        v.open_source(loc.clone(), len, cx);
                                    }))
                            })),
                    ),
            );
        }
        let (loc, view) = b.history.last()?;
        let full_path = format!("{}:{}", loc.source.path, loc.line);
        let tip_path = full_path.clone();
        let copy_path = full_path.clone();
        Some(
            shell
                .child(
                    top.child(badge(loc.source.origin.label(), p.accent))
                        .child(
                            div()
                                .id("source-path")
                                .flex_1()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.))
                                .text_color(p.text)
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(trf!(
                                        "{tip_path}  ·  可选中复制",
                                        "{tip_path}  ·  selectable to copy"
                                    ))
                                    .build(w, cx)
                                })
                                .child(
                                    Input::new(&b.path_field)
                                        .appearance(false)
                                        .bordered(false),
                                ),
                        )
                        .child(
                            self.btn(
                                "copy-source-path",
                                tr("复制", "Copy"),
                                Kind::Quiet,
                                cx,
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_path.clone(),
                                    ));
                                },
                            )
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new(tr(
                                    "复制完整路径与行号",
                                    "Copy full path and line",
                                ))
                                .build(w, cx)
                            }),
                        )
                        .when(self.zen, |el| el.child(self.exit_zen_button(cx))),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .size_full()
                                .capture_any_mouse_down(cx.listener(|v, _, w, _| v.focus.focus(w)))
                                .child(view.clone()),
                        )
                        .when(self.in_find_open, |el| el.child(self.find_bar(view, cx))),
                ),
        )
    }
}
