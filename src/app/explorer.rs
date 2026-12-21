//! The right-hand explorer keeps one set of controls and one path hierarchy
//! across project, feature and checkpoint scopes.
use super::*;
use gpui_component::tooltip::Tooltip;
use prouse::tree::{Entry, FileTree, Folders};

#[derive(Default)]
pub(super) struct Explorer {
    tree: Option<FileTree>,
    pub(super) rows: Vec<Entry>,
    dirty: bool,
    initialized: bool,
    depth: usize,
    folders: Folders,
    handle: UniformListScrollHandle,
    current: Option<String>,
    current_dir: bool,
    reveal: Option<String>,
    pub(super) hovered_dir: Option<String>,
    pub(super) finding: bool,
    pub(super) checkpoint: Option<(String, Focus)>,
}
impl Explorer {
    pub(super) fn reset(&mut self) {
        let finding = self.finding;
        *self = Self::default();
        self.finding = finding;
    }
    pub(super) fn invalidate(&mut self) {
        self.tree = None;
        self.dirty = true;
    }
    pub(super) fn new_query(&mut self) {
        self.folders.set_filter_expanded(true);
        self.refilter()
    }
    pub(super) fn expand_check(&mut self) {
        self.folders.reset(true);
    }
    pub(super) fn refilter(&mut self) {
        self.dirty = true;
        self.handle = UniformListScrollHandle::new();
    }
    pub(super) fn reveal(&mut self, path: String) {
        self.current = Some(path.clone());
        self.current_dir = false;
        self.folders.reveal(&path);
        self.reveal = Some(path);
        self.dirty = true;
    }
}

// Preserve both the distinguishing prefix and file extension. The tooltip
// always contains the complete relative path.
fn compact_name(name: &str, columns: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let cell = |s: &str| if s.is_ascii() { 1 } else { 2 };
    if name.graphemes(true).map(cell).sum::<usize>() <= columns {
        return name.into();
    }
    let mut tail = 0;
    let mut end = name.len();
    for (i, g) in name.grapheme_indices(true).rev() {
        if tail + cell(g) > (columns / 2).min(8) {
            break;
        }
        tail += cell(g);
        end = i;
    }
    let mut left = 0;
    let mut start = 0;
    for (i, g) in name.grapheme_indices(true) {
        if left + cell(g) + tail + 1 > columns {
            break;
        }
        start = i + g.len();
        left += cell(g);
    }
    format!("{}…{}", &name[..start], &name[end..])
}

// Draw from a 16pt line grid so the affordances stay crisp on both themes.
#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Right,
    Down,
    Folder,
    Open,
    File,
    Find,
    Fold,
    Refresh,
    More,
    Sidebar,
    CollapseLeft,
    Zen,
    Globe,
    Look,
    Keyboard,
}
pub(super) fn glyph(kind: Glyph, ink: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut pen = PathBuilder::stroke(px(1.05));
            let xy = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            // A circle from two half arcs, as in the Find lens.
            let ring = |pen: &mut PathBuilder, r: f32| {
                let k = r * 4. / 3.;
                pen.move_to(xy(8. + r, 8.));
                pen.cubic_bezier_to(xy(8. - r, 8.), xy(8. + r, 8. + k), xy(8. - r, 8. + k));
                pen.cubic_bezier_to(xy(8. + r, 8.), xy(8. - r, 8. - k), xy(8. + r, 8. - k));
            };
            if matches!(kind, Glyph::Globe | Glyph::Look) {
                ring(&mut pen, 6.);
            }
            let mut line = |points: &[(f32, f32)]| {
                pen.move_to(xy(points[0].0, points[0].1));
                for &(x, y) in &points[1..] {
                    pen.line_to(xy(x, y))
                }
            };
            match kind {
                Glyph::Right => line(&[(6., 4.5), (9.5, 8.), (6., 11.5)]),
                Glyph::Down => line(&[(4.5, 6.), (8., 9.5), (11.5, 6.)]),
                Glyph::Folder | Glyph::Open => {
                    line(&[
                        (2., 12.5),
                        (2., 4.),
                        (2.8, 3.2),
                        (6., 3.2),
                        (7.6, 5.),
                        (12.8, 5.),
                        (13.7, 5.8),
                        (13.7, 7.),
                    ]);
                    if matches!(kind, Glyph::Open) {
                        line(&[
                            (2., 12.5),
                            (2.6, 13.),
                            (12.5, 13.),
                            (14.7, 7.4),
                            (5., 7.4),
                            (3.5, 11.),
                        ]);
                    } else {
                        line(&[(13.7, 7.), (13.7, 12.), (12.8, 13.), (2.6, 13.), (2., 12.5)]);
                    }
                }
                Glyph::File => {
                    line(&[
                        (3.6, 2.),
                        (9., 2.),
                        (12.4, 5.4),
                        (12.4, 14.),
                        (3.6, 14.),
                        (3.6, 2.),
                    ]);
                    line(&[(9., 2.), (9., 5.5), (12.4, 5.5)]);
                    line(&[(5.3, 8.2), (10.7, 8.2)]);
                    line(&[(5.3, 10.7), (10.7, 10.7)]);
                }
                Glyph::Find => {
                    line(&[(10.5, 10.5), (14., 14.)]);
                    pen.move_to(xy(11.7, 7.));
                    pen.cubic_bezier_to(xy(2.3, 7.), xy(11.7, 13.3), xy(2.3, 13.3));
                    pen.cubic_bezier_to(xy(11.7, 7.), xy(2.3, 0.7), xy(11.7, 0.7));
                }
                Glyph::Fold => {
                    for y in [4., 8., 12.] {
                        line(&[(6.4, y), (14., y)])
                    }
                    line(&[(2., 3.), (4.2, 5.1), (2., 7.2)]);
                    line(&[(2., 9.), (4.2, 11.), (2., 13.)])
                }
                Glyph::More => {
                    for x in [3., 8., 13.] {
                        line(&[(x - 0.7, 8.), (x + 0.7, 8.), (x + 0.7, 8.6), (x - 0.7, 8.6)])
                    }
                }
                Glyph::Refresh => {
                    line(&[(13., 2.5), (13., 6.), (9.5, 6.)]);
                    line(&[(3., 13.5), (3., 10.), (6.5, 10.)]);
                    pen.move_to(xy(2.5, 7.5));
                    pen.cubic_bezier_to(xy(13., 6.), xy(3., 1.5), xy(10.5, 0.3));
                    pen.move_to(xy(13.5, 8.5));
                    pen.cubic_bezier_to(xy(3., 10.), xy(13., 14.5), xy(5.5, 15.7));
                }
                Glyph::Sidebar => {
                    line(&[
                        (2., 3.),
                        (14., 3.),
                        (14., 13.),
                        (2., 13.),
                        (2., 3.),
                    ]);
                    line(&[(6., 3.), (6., 13.)]);
                }
                Glyph::CollapseLeft => {
                    line(&[(2.5, 3.), (2.5, 13.)]);
                    line(&[(13., 8.), (5.5, 8.)]);
                    line(&[(8.8, 4.7), (5.5, 8.), (8.8, 11.3)]);
                }
                Glyph::Zen => {
                    line(&[(2., 6.), (2., 2.), (6., 2.)]);
                    line(&[(10., 2.), (14., 2.), (14., 6.)]);
                    line(&[(14., 10.), (14., 14.), (10., 14.)]);
                    line(&[(6., 14.), (2., 14.), (2., 10.)]);
                }
                Glyph::Globe => {
                    line(&[(2., 8.), (14., 8.)]);
                    for x in [4.4, 11.6] {
                        pen.move_to(xy(8., 2.));
                        pen.cubic_bezier_to(xy(8., 14.), xy(x, 2.), xy(x, 14.));
                    }
                }
                Glyph::Look => {
                    line(&[(8., 2.), (8., 14.)]);
                    line(&[(8., 5.), (13.2, 5.)]);
                    line(&[(8., 8.), (14., 8.)]);
                    line(&[(8., 11.), (13.2, 11.)]);
                }
                Glyph::Keyboard => {
                    line(&[(1.5, 4.), (14.5, 4.), (14.5, 12.), (1.5, 12.), (1.5, 4.)]);
                    for x in [4., 6.7, 9.3, 12.] {
                        line(&[(x - 0.5, 6.8), (x + 0.5, 6.8)]);
                    }
                    line(&[(5., 9.5), (11., 9.5)]);
                }
            }
            if let Ok(path) = pen.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .size(px(16.))
    .flex_none()
}

impl Reader {
    pub(super) fn active_feature(&self) -> Option<FeatureView> {
        let s = self.session();
        if s.mode != Mode::Modules {
            return None;
        }
        features(s.plan(), self.scope())
            .into_iter()
            .find(|f| f.contains(s.plan(), s.key()))
    }
    pub(super) fn visible_ids(&self) -> Vec<String> {
        if let Some((_, check)) = &self.explorer.checkpoint {
            return std::iter::once(&check.file_id)
                .chain(&check.related_file_ids)
                .filter(|f| self.scope().includes(f))
                .cloned()
                .collect();
        }
        self.active_feature().map(|f| f.files).unwrap_or_else(|| {
            self.snap()
                .sorted
                .iter()
                .filter(|f| self.scope().includes(f))
                .cloned()
                .collect()
        })
    }
    fn build_tree(&self) -> FileTree {
        let mut tree = FileTree::default();
        if self.session().mode == Mode::Flat
            && !self.only_unread
            && let Some(index) = &self.browse.catalog.workspace
        {
            let skip: std::collections::HashSet<_> = self
                .snap()
                .manifest
                .files
                .iter()
                .flat_map(|f| f.paths().into_iter().flatten())
                .collect();
            for path in &index.paths {
                if !skip.contains(path) {
                    tree.insert(path, None);
                }
            }
        }
        for id in self.visible_ids() {
            if self.only_unread && self.session().read_file_ids.contains(&id) {
                continue;
            }
            if let Some(file) = self.snap().file(&id) {
                tree.insert(file.path(), Some(id));
            }
        }
        tree
    }
    pub(super) fn restore_selection(&mut self) {
        if let Some(id) = self.selection.file.as_deref()
            && let Some(f) = self.snap().file(id)
            && (self.explorer.current_dir || self.explorer.current.as_deref() != Some(f.path()))
        {
            self.explorer.reveal(f.path().into());
        }
    }
    pub(super) fn reset_tree(&mut self) {
        self.explorer.reset();
        if let Some(path) = self
            .selection
            .file
            .as_ref()
            .and_then(|id| self.snap().file(id))
            .map(|f| f.path().to_string())
        {
            if self.session().mode == Mode::Modules {
                self.explorer.folders.reset(true);
            }
            self.explorer.reveal(path);
        }
    }
    pub(super) fn auto_collapse_for(&mut self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let paths: Vec<String> = ids
            .iter()
            .filter_map(|id| self.snap().file(id).map(|f| f.path().to_owned()))
            .collect();
        if paths.is_empty() {
            return;
        }
        if self.explorer.tree.is_none() {
            self.explorer.tree = Some(self.build_tree());
        }
        let read = self.session().read_file_ids.clone();
        if let Some(tree) = &self.explorer.tree {
            for path in &paths {
                tree.collapse_ancestors_if_read(path, &mut self.explorer.folders, &read);
            }
            self.explorer.dirty = true;
            self.nav = None;
        }
    }
    pub(super) fn prepare_tree(&mut self) {
        if self.explorer.tree.is_none() {
            let tree = self.build_tree();
            if !self.explorer.initialized {
                self.explorer.initialized = true;
                if self.session().mode == Mode::Modules && self.explorer.current.is_none() {
                    self.explorer.folders.reset(true);
                }
                let read = self.session().read_file_ids.clone();
                tree.collapse_completed(&mut self.explorer.folders, &read);
            }
            self.explorer.tree = Some(tree);
            self.explorer.dirty = true;
        }
        let ex = &mut self.explorer;
        if ex.dirty {
            ex.rows = ex.tree.as_ref().unwrap().rows(&ex.folders, &self.query);
            ex.depth = ex.rows.iter().map(|e| e.depth).max().unwrap_or(0);
            if let Some(path) = ex.reveal.take()
                && let Some(i) = ex.rows.iter().position(|r| r.path == path)
            {
                ex.handle.scroll_to_item(i, ScrollStrategy::Center);
            }
            ex.dirty = false;
        }
    }
    fn enter_entry(&mut self, item: &Entry, cx: &mut Context<Self>) {
        self.nav = None;
        self.explorer.current = Some(item.path.clone());
        self.explorer.current_dir = item.folder.is_some();
        if let Some(open) = item.folder {
            if self.query.is_empty() {
                self.explorer.folders.toggle(&item.path, !open);
            } else {
                self.explorer.folders.toggle_result(&item.path, !open);
            }
            self.explorer.dirty = true;
        } else if let Some(id) = &item.id {
            let parent = self
                .explorer
                .checkpoint
                .as_ref()
                .map(|(owner, _)| owner.clone())
                .or_else(|| {
                    self.active_feature()?
                        .file_owner(self.session().plan(), id)
                        .map(|m| m.id.clone())
                })
                .unwrap_or_else(|| FLAT.into());
            let target = self
                .explorer
                .checkpoint
                .as_ref()
                .and_then(|(_, q)| if q.file_id == *id { q.target() } else { None });
            self.open_file(&parent, id, target, cx);
        } else {
            self.browse.clear();
            self.open_source(
                CodeSource {
                    origin: Origin::Workspace,
                    version: Origin::Workspace,
                    path: item.path.clone(),
                }
                .at(1, 0),
                0,
                cx,
            );
        }
        cx.notify();
    }
    pub(super) fn tree_key(&mut self, key: &str, cx: &mut Context<Self>) {
        self.prepare_tree();
        let list = &self.explorer.rows;
        if list.is_empty() {
            self.nav = None;
            return;
        }
        match key {
            "down" | "up" => {
                let next = self
                    .nav
                    .map(|i| {
                        if key == "down" {
                            i + 1
                        } else {
                            i.saturating_sub(1)
                        }
                    })
                    .unwrap_or(0)
                    .min(list.len() - 1);
                self.nav = Some(next);
                self.explorer
                    .handle
                    .scroll_to_item(next, ScrollStrategy::Center);
            }
            "enter" | "space" | "left" | "right" => {
                let Some(node) = self.nav.and_then(|i| list.get(i)).cloned() else {
                    return;
                };
                if key == "space"
                    && let Some(id) = &node.id
                {
                    self.toggle_one(id, cx);
                } else if key == "enter" || key == "space" || node.folder == Some(key == "left") {
                    let current = self.nav;
                    self.enter_entry(&node, cx);
                    if node.folder.is_some() {
                        self.nav = current;
                    }
                }
            }
            _ => (),
        }
    }
    pub(super) fn sidebar_width(&self, w: f32) -> f32 {
        if self.zen || self.session().hidden {
            return 0.;
        }
        let side = if w < 1000. && !self.session().sidebar_sized {
            165.
        } else {
            self.session().sidebar as f32
        };
        side.clamp(158., (w - 410. - 198.).clamp(158., 400.))
    }
    pub(super) fn explorer_width(&self, w: f32) -> f32 {
        if self.zen {
            return 0.;
        }
        let max = (w - self.sidebar_width(w) - 410.).clamp(198., 520.);
        let right = if w < 1000. && !self.session().explorer_sized {
            225.
        } else {
            self.session().explorer as f32
        };
        right.clamp(198., max)
    }
    pub(super) fn sash(&self, right: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        row()
            .id(if right { "right-sash" } else { "left-sash" })
            .flex_none()
            .h_full()
            .w(px(5.))
            .justify_center()
            .bg(p.panel)
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |s| s.bg(p.accent_bg))
            .child(div().h_full().w(px(1.)).bg(p.line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    v.browse.leave();
                    if e.click_count >= 2 {
                        v.dragging = false;
                        v.state().reset_sidebar(right);
                        v.persist(cx);
                        cx.notify();
                        return;
                    }
                    v.dragging = true;
                    v.right_drag = right;
                }),
            )
    }
    fn ink(&self) -> Hsla {
        if self.p.dark {
            color(0xb2a5d7)
        } else {
            color(0x736691)
        }
    }
    fn entry_row(&self, i: usize, node: &Entry, width: f32, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let ink = self.ink();
        let selected = self.nav.map_or_else(
            || {
                self.explorer.current.as_ref() == Some(&node.path)
                    && self.explorer.current_dir == node.folder.is_some()
            },
            |j| i == j,
        );
        let read = node
            .id
            .as_ref()
            .is_some_and(|f| self.session().read_file_ids.contains(f));
        let name = node.path.rsplit('/').next().unwrap_or_default().to_string();
        let (icon, offset) = match node.folder {
            Some(true) => (Glyph::Open, 0.),
            Some(false) => (Glyph::Folder, 0.),
            None => (Glyph::File, 16.),
        };
        let fg = if read {
            p.faint
        } else if p.dark {
            color(0xece5fa)
        } else {
            p.text
        };
        let active = if p.dark {
            color(0x251c56)
        } else {
            color(0xe9e4fb)
        };
        let hover = if p.dark {
            color(0x1a1435)
        } else {
            color(0xf1edf9)
        };
        // Reserve the right edge for the read mark. A deep subtree uses the
        // same slightly narrower indentation at every level.
        let step = ((width - 148.) / self.explorer.depth.max(1) as f32).clamp(0., 16.);
        let indent = 7. + node.depth as f32 * step + offset;
        let budget = width
            - indent
            - 35.
            - if node.folder.is_some() {
                16.
            } else if node.id.is_some() {
                26.
            } else {
                0.
            };
        let name = compact_name(&name, (budget / 7.55).floor().max(5.) as usize);
        let entry = node.clone();
        let path = node.path.clone();
        let is_dir = node.folder.is_some();
        let hovered_dir = is_dir && self.explorer.hovered_dir.as_deref() == Some(path.as_str());
        let folder_unread = if hovered_dir && !self.book().ephemeral {
            let prefix = format!("{path}/");
            let read = &self.session().read_file_ids;
            let ids: Vec<String> = self
                .visible_ids()
                .into_iter()
                .filter(|id| {
                    self.snap()
                        .file(id)
                        .is_some_and(|f| f.path().starts_with(&prefix))
                })
                .collect();
            (!ids.is_empty() && ids.iter().any(|id| !read.contains(id))).then_some(ids)
        } else {
            None
        };
        let hover_path = path.clone();
        let hover_fg = if p.dark {
            color(0xece5fa)
        } else {
            p.accent
        };
        let hover_bg = if p.dark {
            color(0x2f2568)
        } else {
            p.accent_bg
        };
        row()
            .id(("leaf", i))
            .h(px(26.))
            .w_full()
            .rounded(px(6.))
            .cursor_pointer()
            .pl(px(indent))
            .pr(px(9.))
            .when(selected, |el| el.bg(active))
            .when(!selected, |el| el.hover(move |s| s.bg(hover)))
            .when(is_dir, |el| {
                el.on_hover(cx.listener(move |v, over: &bool, _, cx| {
                    if *over {
                        if v.explorer.hovered_dir.as_deref() != Some(hover_path.as_str()) {
                            v.explorer.hovered_dir = Some(hover_path.clone());
                            cx.notify();
                        }
                    } else if v.explorer.hovered_dir.as_deref() == Some(hover_path.as_str()) {
                        v.explorer.hovered_dir = None;
                        cx.notify();
                    }
                }))
            })
            .when_some(node.folder, |el, open| {
                el.child(glyph(if open { Glyph::Down } else { Glyph::Right }, ink))
            })
            .child(glyph(icon, ink))
            .child(
                label(name, fg, 12.5)
                    .font_family("Menlo")
                    .ml(px(3.))
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when_some(folder_unread, |el, ids| {
                el.child(
                    row()
                        .id(("dir-read", i))
                        .flex_none()
                        .h(px(18.))
                        .px(px(6.))
                        .ml(px(4.))
                        .rounded(px(4.))
                        .bg(hover_bg)
                        .hover(move |s| s.bg(p.accent.opacity(0.32)))
                        .cursor_pointer()
                        .child(label("全部已读", hover_fg, 10.5).whitespace_nowrap())
                        .tooltip(|w, cx| {
                            Tooltip::new("将该文件夹内未读文件全部标为已读（需确认）").build(w, cx)
                        })
                        .on_click(cx.listener(move |v, _: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            v.focus.focus(w);
                            v.dialog(Dialog::Mark(ids.clone()));
                            cx.notify();
                        })),
                )
            })
            .when_some(node.id.as_ref(), |el, id| {
                let status = if read { Mark::All } else { Mark::None };
                let id = id.clone();
                el.child(
                    self.read_checkbox(("leaf-read", i), status, cx, move |v, cx| {
                        v.toggle_one(&id, cx)
                    }),
                )
            })
            .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
            .on_click(cx.listener(move |v, _, w, cx| {
                v.focus.focus(w);
                v.enter_entry(&entry, cx);
            }))
    }
    pub(super) fn explorer(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = self.p;
        let ink = self.ink();
        let ex = &self.explorer;
        let root = if self.session().mode == Mode::Flat {
            self.browse
                .catalog
                .workspace
                .as_ref()
                .and_then(|w| w.root.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or(tr("全部改动", "All changes"))
                .to_string()
        } else if ex.checkpoint.is_some() {
            tr("检查点", "Checkpoint").into()
        } else {
            tr("改动文件", "Changed files").into()
        };
        let actions = [
            (Glyph::Find, tr("按路径查找  ⌘F", "Find by path  ⌘F")),
            (Glyph::Fold, tr("全部折叠或展开", "Collapse or expand all")),
            (Glyph::Refresh, tr("刷新工作区", "Refresh workspace")),
            (Glyph::More, tr("文件树选项", "File tree options")),
        ];
        let count = ex.rows.len();
        let body = uniform_list(
            "explorer",
            count,
            cx.processor(move |v, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        v.explorer
                            .rows
                            .get(i)
                            .map(|node| v.entry_row(i, node, width, cx))
                    })
                    .collect()
            }),
        )
        .track_scroll(ex.handle.clone())
        .size_full();
        col()
            .h_full()
            .w(px(width))
            .flex_none()
            .overflow_hidden()
            .bg(if p.dark {
                color(0x0d0920)
            } else {
                color(0xf8f7fc)
            })
            .child(
                row()
                    .h(px(40.))
                    .flex_none()
                    .pl_3()
                    .pr_1()
                    .child(
                        strong(root, if p.dark { color(0xece5fa) } else { p.text }, 12.)
                            .flex_1()
                            .truncate(),
                    )
                    .children(actions.into_iter().enumerate().map(|(i, (icon, hint))| {
                        row()
                            .id(("tree-action", i))
                            .flex_none()
                            .size(px(28.))
                            .rounded_md()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(ink.opacity(0.13)))
                            .child(glyph(icon, ink))
                            .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.focus.focus(w);
                                match i {
                                    0 => {
                                        v.explorer.finding = !v.explorer.finding;
                                        if v.explorer.finding {
                                            v.search.update(cx, |s, cx| s.focus(w, cx));
                                        } else {
                                            v.clear_path(w, cx);
                                        }
                                    }
                                    1 => {
                                        let expand =
                                            !v.explorer.rows.iter().any(|e| e.folder == Some(true));
                                        if v.query.is_empty() {
                                            v.explorer.folders.reset(expand);
                                        } else {
                                            v.explorer.folders.set_filter_expanded(expand);
                                        }
                                        v.explorer.refilter();
                                        v.nav = None;
                                    }
                                    2 => {
                                        if let Some(path) = v.session().workspace.clone() {
                                            v.set_workspace(Some(path), cx);
                                        } else {
                                            v.explorer.invalidate();
                                            v.toast(
                                                tr("已刷新当前改动", "Current changes refreshed"),
                                                cx,
                                            );
                                        }
                                    }
                                    _ => v.dialog(Dialog::Tree),
                                }
                                cx.notify();
                            }))
                    })),
            )
            .when(ex.finding, |el| {
                el.child(
                    div()
                        .px_2()
                        .pb_2()
                        .flex_none()
                        .child(Input::new(&self.search).cleanable(true)),
                )
            })
            .when(ex.checkpoint.is_some(), |el| {
                el.child(self.btn(
                    "clear-checkpoint",
                    tr("‹ 功能全部文件", "‹ All feature files"),
                    Kind::Link,
                    cx,
                    |v, _, _| {
                        v.reset_tree();
                        v.nav = None;
                    },
                ))
            })
            .when(self.only_unread, |el| {
                el.child(self.btn(
                    "clear-unread",
                    tr("仅未读   ×", "Unread only   ×"),
                    Kind::Link,
                    cx,
                    |v, _, _| {
                        v.only_unread = false;
                        v.explorer.invalidate();
                        v.nav = None;
                    },
                ))
            })
            .when(count == 0, |el| {
                el.child(
                    label(
                        if self.browse.scanning() {
                            tr("读取目录中…", "Reading folder…")
                        } else {
                            tr("没有匹配的文件", "No matching files")
                        },
                        p.weak,
                        12.,
                    )
                    .px_3()
                    .py_2(),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(body)
                    .child(gpui_component::scroll::Scrollbar::vertical(&ex.handle)),
            )
    }
}
