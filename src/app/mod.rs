use anyhow::{Context as _, Result, ensure};
use gpui::{prelude::*, *};
use gpui_component::{
    Theme, ThemeMode,
    input::{Input, InputEvent, InputState},
};
use prouse::{
    code::{CodeView, Inspect, ReviewComplete, Scrolled, SplitMoved},
    features::{FeatureView, features},
    i18n::{self, Lang, tr},
    model::*,
    navigation::{Catalog, Link, Location, Matches, Origin, Source as CodeSource},
    scope::Scope,
    session::*,
    storage::*,
    trf,
    ui::*,
    update,
    workspace::{self, Start, Workspace},
};
use std::{path::PathBuf, time::Duration};

mod browse;
mod category;
mod dialog;
mod explorer;
mod onboarding;
mod palette;
mod preview;
mod reading;
use dialog::{Dialog, Section};
#[cfg(feature = "qa")]
pub mod checks;

fn call() -> &'static str {
    tr(
        "$prouse 按功能整理这次改动，在当前项目的 .prouse/ 生成草稿并打开预览。",
        "$prouse Organize this change by feature, save a draft under .prouse/ in this workspace, and open the preview.",
    )
}
// Input placeholders are stored in the fields, so a language switch sets them again.
fn hints() -> [&'static str; 3] {
    [
        tr("查找路径  ⌘F", "Find path  ⌘F"),
        tr("查找当前文件  ⌘F", "Find in file  ⌘F"),
        tr(
            "输入命令或快捷键（例如：重开、终端、禅模式、搜索）",
            "Type a command (e.g. relaunch, terminal, zen, search)",
        ),
    ]
}
/// Point the component locale and the menu bar at the current language.
pub fn apply_lang(cx: &mut App) {
    gpui_component::set_locale(i18n::lang().code());
    cx.set_menus(vec![Menu {
        name: "ProUse".into(),
        items: vec![
            MenuItem::action(tr("命令面板…", "Command Palette…"), crate::Palette),
            MenuItem::action(
                tr("打开工作区或草案…", "Open Workspace or Draft…"),
                crate::Choose,
            ),
            MenuItem::action(tr("查找文件", "Find"), crate::Find),
            MenuItem::action(tr("搜索代码", "Search Code"), crate::FindCode),
            MenuItem::action(
                tr("收起 / 显示功能点", "Toggle Feature Sidebar"),
                crate::ToggleSidebar,
            ),
            MenuItem::action(tr("切换禅模式", "Toggle Zen Mode"), crate::ToggleZen),
            MenuItem::action(tr("设置…", "Settings…"), crate::Settings),
            MenuItem::separator(),
            MenuItem::action(tr("关闭窗口", "Close Window"), crate::Close),
            MenuItem::action(tr("退出 ProUse", "Quit ProUse"), crate::Quit),
        ],
    }]);
}
enum Upgrade {
    Idle,
    Checking,
    Latest,
    Found(update::Release),
    Installing,
    Ready,
    Failed(String),
}
enum Opened {
    Choices(workspace::Drafts),
    Package(Box<Book>, Option<PathBuf>, Option<String>),
}
enum Pane {
    Overview,
    Loading,
    Code(Entity<CodeView>),
    Binary,
    Failed(String),
}
pub struct Reader {
    store: Store,
    book: Option<Book>,
    recent: Vec<Recent>,
    categories: std::collections::BTreeMap<String, String>,
    home_category: Option<String>,
    focus: FocusHandle,
    window: AnyWindowHandle,
    opening: Option<PathBuf>,
    retry: Option<PathBuf>,
    failure: String,
    save_error: String,
    message: String,
    sequence: u64,
    dialog: Option<Dialog>,
    validation: String,
    chosen: Ids,
    merge_groups: Ids,
    p: Palette,
    search: Entity<InputState>,
    query: String,
    only_unread: bool,
    importance: String,
    selection: Selection,
    pane: Pane,
    scroll_generation: u64,
    dragging: bool,
    right_drag: bool,
    editing: bool,
    zen: bool,
    in_find_open: bool,
    in_find: Entity<InputState>,
    in_find_case: bool,
    palette_open: bool,
    palette_field: Entity<InputState>,
    palette_index: usize,
    palette_scroll: ScrollHandle,
    browse: browse::Browse,
    explorer: explorer::Explorer,
    nav: Option<usize>,
    tree_handle: ScrollHandle,
    detail_handle: ScrollHandle,
    short: bool,
    upgrade: Upgrade,
    #[cfg(feature = "qa")]
    hold_file: Option<async_channel::Receiver<()>>,
    #[cfg(feature = "qa")]
    ignored_files: usize,
}
impl Reader {
    pub fn new(
        store: Store,
        show_onboarding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window);
        let [path_hint, find_hint, command_hint] = hints();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|text, _| !text.contains(['\n', '\r']))
                .placeholder(path_hint)
        });
        cx.subscribe(&search, |v, field, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                let query = field.read(cx).value().trim().to_lowercase();
                if v.editing && query != v.query {
                    v.chosen.clear();
                    v.merge_groups.clear();
                }
                v.query = query;
                v.explorer.new_query();
                v.nav = None;
                v.tree_handle.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        })
        .detach();
        let in_find = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|text, _| !text.contains(['\n', '\r']))
                .placeholder(find_hint)
        });
        cx.subscribe(&in_find, |v, field, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                let query = field.read(cx).value().to_string();
                let sensitive = v.in_find_case;
                if let Some(code) = v.active_code().cloned() {
                    code.update(cx, |c, cx| c.set_find(&query, sensitive, cx));
                }
                cx.notify();
            }
        })
        .detach();
        let palette_field = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|text, _| !text.contains(['\n', '\r']))
                .placeholder(command_hint)
        });
        cx.subscribe(&palette_field, |v, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                v.palette_index = 0;
                v.palette_scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_appearance(window, |v, w, cx| {
            if v.book.as_ref().is_none_or(|b| b.session.dark.is_none()) {
                Theme::sync_system_appearance(Some(w), cx);
                cx.notify();
            }
        })
        .detach();
        cx.on_app_quit(|v, cx| {
            v.persist(cx);
            async {}
        })
        .detach();
        let (recent, failure) = match store.recent() {
            Ok(r) => (r, String::new()),
            Err(e) => (vec![], format!("{e:#}")),
        };
        let initial_dialog = if show_onboarding && failure.is_empty() && !store.is_onboarded() {
            Some(Dialog::Onboarding { step: 0 })
        } else {
            None
        };
        let categories = store.categories().unwrap_or_default();
        Self {
            store,
            book: None,
            recent,
            categories,
            home_category: None,
            focus,
            window: window.window_handle(),
            opening: None,
            retry: None,
            failure,
            save_error: String::new(),
            message: String::new(),
            sequence: 0,
            dialog: initial_dialog,
            validation: String::new(),
            chosen: Ids::new(),
            merge_groups: Ids::new(),
            p: Palette::system(window),
            search,
            query: String::new(),
            only_unread: false,
            importance: String::new(),
            selection: Selection::default(),
            pane: Pane::Overview,
            scroll_generation: 0,
            dragging: false,
            right_drag: false,
            editing: false,
            zen: false,
            in_find_open: false,
            in_find,
            in_find_case: false,
            palette_open: false,
            palette_field,
            palette_index: 0,
            palette_scroll: ScrollHandle::new(),
            browse: browse::Browse::new(window, cx),
            explorer: explorer::Explorer::default(),
            nav: None,
            tree_handle: ScrollHandle::new(),
            detail_handle: ScrollHandle::new(),
            short: false,
            upgrade: Upgrade::Idle,
            #[cfg(feature = "qa")]
            hold_file: None,
            #[cfg(feature = "qa")]
            ignored_files: 0,
        }
    }
    fn book(&self) -> &Book {
        self.book.as_ref().expect("reading session")
    }
    fn book_mut(&mut self) -> &mut Book {
        self.book.as_mut().expect("reading session")
    }
    fn session(&self) -> &Session {
        &self.book().session
    }
    fn state(&mut self) -> &mut Session {
        &mut self.book_mut().session
    }
    fn snap(&self) -> &Snapshot {
        &self.book().snapshot
    }
    fn scope(&self) -> &Scope {
        self.session().scope(self.snap())
    }
    fn align_scope(&mut self) {
        let b = self.book_mut();
        b.session.align_scope(&b.snapshot);
    }
    fn toggle_scope(&mut self, cx: &mut Context<Self>) {
        let enable = !self.session().features_only;
        if enable
            && self
                .selection
                .file
                .as_ref()
                .is_some_and(|id| !self.snap().features.includes(id))
        {
            // Capture the old position and invalidate an outstanding load before changing group.
            self.reset_pane(cx);
        } else if self.selection.file.is_none() {
            self.detail_handle = ScrollHandle::new();
        }
        self.state().features_only = enable;
        self.reset_tree();
        self.align_scope();
        self.chosen.clear();
        self.merge_groups.clear();
        self.tree_handle = ScrollHandle::new();
        self.nav = None;
        self.persist(cx);
        cx.notify();
    }
    fn btn(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        kind: Kind,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        button(
            id,
            title,
            kind,
            self.p,
            cx.listener(move |v, _, w, cx| {
                v.focus.focus(w);
                v.validation.clear();
                action(v, w, cx);
                cx.notify();
            }),
        )
    }
    fn toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.message = text.into();
        self.sequence += 1;
        let stamp = self.sequence;
        cx.spawn(async move |v, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = v.update(cx, |v, cx| {
                if v.sequence == stamp {
                    v.message.clear();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn capture(&mut self, cx: &App) {
        if let (Some(b), Pane::Code(view), Some(id)) =
            (&mut self.book, &self.pane, &self.selection.file)
        {
            b.session.save_position(id, view.read(cx).top());
        }
    }
    pub fn persist(&mut self, cx: &mut Context<Self>) -> bool {
        self.capture(cx);
        if let Some(b) = &self.book
            && let Err(err) = b.save()
        {
            self.save_error = format!("{err:#}");
            cx.notify();
            return false;
        }
        self.save_error.clear();
        true
    }
    fn reset_pane(&mut self, cx: &App) {
        self.capture(cx);
        self.clear_pane();
    }
    fn clear_pane(&mut self) {
        self.browse.clear();
        self.in_find_open = false;
        self.selection.set(None);
        self.pane = Pane::Overview;
        self.detail_handle = ScrollHandle::new();
        self.scroll_generation += 1;
    }
    fn clear_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.only_unread = false;
        self.importance.clear();
        self.explorer.invalidate();
        self.clear_path(w, cx);
    }
    fn clear_path(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.explorer.new_query();
        self.nav = None;
        self.search
            .update(cx, |field, cx| field.set_value("", w, cx));
    }
    fn set_lang(&mut self, lang: Lang, w: &mut Window, cx: &mut Context<Self>) {
        i18n::set_lang(lang);
        apply_lang(cx);
        let [path, find, command] = hints();
        self.search
            .update(cx, |f, cx| f.set_placeholder(path, w, cx));
        self.in_find
            .update(cx, |f, cx| f.set_placeholder(find, w, cx));
        self.palette_field
            .update(cx, |f, cx| f.set_placeholder(command, w, cx));
        self.browse
            .field
            .update(cx, |f, cx| f.set_placeholder(browse::hint(), w, cx));
        if let Err(e) = self.store.set_language(lang) {
            self.toast(format!("{e:#}"), cx);
        }
        cx.refresh_windows();
    }
    // Only an explicit click reaches the network.
    fn check_update(&mut self, cx: &mut Context<Self>) {
        self.upgrade = Upgrade::Checking;
        let job = cx.background_executor().spawn(async { update::check() });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = v.update(cx, |v, cx| {
                v.upgrade = match result {
                    Ok(r) if update::newer(&r.version, update::CURRENT) => Upgrade::Found(r),
                    Ok(_) => Upgrade::Latest,
                    Err(e) => Upgrade::Failed(format!("{e:#}")),
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Upgrade::Found(release) = std::mem::replace(&mut self.upgrade, Upgrade::Installing)
        else {
            return;
        };
        let job = cx
            .background_executor()
            .spawn(async move { update::install(&release) });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = v.update(cx, |v, cx| {
                v.upgrade = match result {
                    Ok(()) => Upgrade::Ready,
                    Err(e) => Upgrade::Failed(format!("{e:#}")),
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn dialog(&mut self, next: Dialog) {
        self.browse.pause_navigation();
        self.dialog = Some(next);
        self.validation.clear();
    }
    fn close_dialog(&mut self) {
        if matches!(self.dialog, Some(Dialog::Onboarding { .. })) {
            let _ = self.store.mark_onboarded();
        }
        self.dialog = None;
        self.validation.clear();
    }
    fn example(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.parent()?.join("Resources/Example")))
            .filter(|d| d.is_dir())
        {
            self.import(dir, cx);
            return;
        }
        #[cfg(any(debug_assertions, feature = "qa"))]
        {
            let dir = PathBuf::from("examples/packages/demo");
            if dir.join("manifest.json").is_file() {
                self.import(dir, cx);
                return;
            }
        }
        self.toast(
            tr(
                "未找到内置示例。请打开完整的 ProUse.app。",
                "Built-in example not found. Open the full ProUse.app.",
            ),
            cx,
        );
    }
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let path = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(tr("打开工作区或草案", "Open Workspace or Draft").into()),
        });
        cx.spawn(async move |v, cx| {
            let result = path.await;
            let _ = v.update(cx, |v, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(p) = paths.into_iter().next() {
                        v.import(p, cx);
                    }
                }
                Ok(Ok(None)) => (),
                _ => {
                    v.failure = tr(
                        "打开文件选择器失败，请重新选择阅读包",
                        "Could not open the file picker. Choose the review package again.",
                    )
                    .into();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            self.toast(
                tr(
                    "还在检查上一份阅读包，请稍后重新打开",
                    "Still checking the previous review package. Try again shortly.",
                ),
                cx,
            );
            return;
        }
        if !self.persist(cx) {
            return;
        }
        self.dragging = false;
        self.browse.pause_navigation();
        self.opening = Some(path.clone());
        self.retry = None;
        self.failure.clear();
        self.close_dialog();
        let handle = self.window;
        let job = cx
            .background_executor()
            .spawn(async move { Book::workspace_only(&path) });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = handle.update(cx, |_, window, cx| {
                v.update(cx, |v, cx| {
                    v.opening.take();
                    match result {
                        Ok(b) => {
                            v.reset_pane(cx);
                            v.browse.reset();
                            v.browse
                                .field
                                .update(cx, |field, cx| field.set_value("", window, cx));
                            v.explorer = explorer::Explorer::default();
                            v.editing = false;
                            v.zen = false;
                            let workspace = b.session.workspace.clone();
                            v.book = Some(b);
                            v.browse.catalog = std::sync::Arc::new(Catalog::new(v.snap()));
                            v.scan_workspace(workspace, cx);
                            v.chosen.clear();
                            v.merge_groups.clear();
                            v.message.clear();
                            v.clear_filter(window, cx);
                            v.focus.focus(window);
                            Self::appearance(v.session().dark, window, cx);
                            v.tree_handle = ScrollHandle::new();
                        }
                        Err(err) => {
                            v.failure = trf!(
                                "无法打开工作区 · {err:#}",
                                "Cannot open workspace · {err:#}"
                            );
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
    pub fn import(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            self.toast(
                tr(
                    "还在检查上一份阅读包，请稍后重新打开",
                    "Still checking the previous review package. Try again shortly.",
                ),
                cx,
            );
            return;
        }
        if !self.persist(cx) {
            return;
        }
        self.dragging = false;
        self.browse.pause_navigation();
        self.opening = Some(path.clone());
        self.retry = None;
        self.failure.clear();
        self.close_dialog();
        let store = self.store.clone();
        let handle = self.window;
        let job = cx.background_executor().spawn(async move {
            match workspace::discover(&path)? {
                Start::Workspace(drafts) => Ok(Opened::Choices(drafts)),
                Start::Package(pkg, root) => {
                    let cat = workspace::inferred_category(&pkg);
                    store
                        .open(&pkg)
                        .map(|book| Opened::Package(Box::new(book), root, cat))
                }
            }
        });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = handle.update(cx, |_, window, cx| {
                v.update(cx, |v, cx| {
                    let path = v.opening.take();
                    match result {
                        Ok(Opened::Choices(drafts)) => v.dialog(Dialog::Drafts(drafts)),
                        Ok(Opened::Package(b, root, inferred_cat)) => {
                            let sid = b.snapshot.manifest.snapshot_id.clone();
                            if let Some(cat) = inferred_cat
                                && !v.categories.contains_key(&sid)
                                && v.store.set_category(&sid, Some(&cat)).is_ok()
                            {
                                v.categories.insert(sid, cat);
                            }
                            v.reset_pane(cx);
                            v.browse.reset();
                            v.browse.field.update(cx,|field,cx|field.set_value("",window,cx));
                            v.explorer = explorer::Explorer::default();
                            v.editing = false;
                            v.zen = false;
                            let workspace = root.or_else(|| b.session.workspace.clone());
                            v.book = Some(*b);
                            v.browse.catalog = std::sync::Arc::new(Catalog::new(v.snap()));
                            v.scan_workspace(workspace,cx);
                            v.persist(cx);
                            v.chosen.clear();
                            v.merge_groups.clear();
                            v.message.clear();
                            match v.store.recent() {
                                Ok(r) => v.recent = r,
                                Err(e) => v.message = trf!("最近阅读未能刷新 · {e:#}", "Could not refresh Recent · {e:#}"),
                            }
                            v.clear_filter(window, cx);
                            v.focus.focus(window);
                            Self::appearance(v.session().dark, window, cx);
                            v.tree_handle = ScrollHandle::new();
                        }
                        Err(err) => {
                            v.failure =
                                trf!("{err:#}。请打开草稿所在的项目或完整阅读包。若工作区文件已变化，请从「最近阅读」恢复已保存的版本，或重新生成草稿。", "{err:#}. Open the project that contains the draft, or a full review package. If workspace files have changed, restore the saved version from Recent or regenerate the draft.");
                            v.retry = path;
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn open_in_find(
        &mut self,
        code: &Entity<CodeView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.in_find_open;
        self.in_find_open = true;
        if !was_open
            && let Some(word) = code.read(cx).selected_word().map(str::to_owned)
        {
            let sensitive = self.in_find_case;
            if self.in_find.read(cx).value().as_ref() == word.as_str() {
                code.update(cx, |c, cx| c.set_find(&word, sensitive, cx));
            } else {
                self.in_find
                    .update(cx, |field, cx| field.set_value(word, w, cx));
            }
        } else {
            let query = self.in_find.read(cx).value().to_string();
            let sensitive = self.in_find_case;
            if !query.is_empty() {
                code.update(cx, |c, cx| c.set_find(&query, sensitive, cx));
            }
        }
        self.in_find.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }
    pub(super) fn close_in_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.in_find_open = false;
        if let Some(code) = self.active_code().cloned() {
            code.update(cx, |c, cx| c.clear_find(cx));
        }
        self.focus.focus(w);
        cx.notify();
    }
    pub(super) fn find_bar(&self, code: &Entity<CodeView>, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let query = self.in_find.read(cx).value().to_string();
        let (idx, total) = code.read(cx).find_status();
        let status = if query.is_empty() {
            String::new()
        } else if total == 0 {
            tr("无匹配", "No matches").into()
        } else {
            format!("{idx} / {total}")
        };
        row()
            .id("in-find-bar")
            .absolute()
            .top(px(36.))
            .right(px(22.))
            .w(px(396.))
            .occlude()
            .h(px(40.))
            .px_2()
            .gap_1()
            .rounded_lg()
            .bg(p.canvas)
            .border_1()
            .border_color(p.line)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .on_action(cx.listener(|v, _: &gpui_component::input::Enter, _, cx| {
                        cx.stop_propagation();
                        if let Some(code) = v.active_code().cloned() {
                            code.update(cx, |c, cx| c.step_find(true, cx));
                        }
                        cx.notify();
                    }))
                    .child(Input::new(&self.in_find).cleanable(true)),
            )
            .when(!status.is_empty(), |el| {
                el.child(
                    label(status, if total == 0 { p.danger } else { p.weak }, 12.)
                        .flex_none()
                        .min_w(px(38.)),
                )
            })
            .child(self.btn(
                "find-case",
                "Aa",
                if self.in_find_case {
                    Kind::On
                } else {
                    Kind::Quiet
                },
                cx,
                |v, _, cx| {
                    v.in_find_case = !v.in_find_case;
                    let query = v.in_find.read(cx).value().to_string();
                    let sensitive = v.in_find_case;
                    if let Some(code) = v.active_code().cloned() {
                        code.update(cx, |c, cx| c.set_find(&query, sensitive, cx));
                    }
                },
            ))
            .child(self.btn(
                "find-prev",
                "↑",
                if total == 0 {
                    Kind::Disabled
                } else {
                    Kind::Quiet
                },
                cx,
                |v, _, cx| {
                    if let Some(code) = v.active_code().cloned() {
                        code.update(cx, |c, cx| c.step_find(false, cx));
                    }
                },
            ))
            .child(self.btn(
                "find-next",
                "↓",
                if total == 0 {
                    Kind::Disabled
                } else {
                    Kind::Quiet
                },
                cx,
                |v, _, cx| {
                    if let Some(code) = v.active_code().cloned() {
                        code.update(cx, |c, cx| c.step_find(true, cx));
                    }
                },
            ))
            .child(self.btn("find-close", "×", Kind::Quiet, cx, |v, w, cx| {
                v.close_in_find(w, cx)
            }))
    }
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.book.is_none() || self.session().mode == Mode::Draft {
            return;
        }
        if self.zen {
            self.zen = false;
            self.state().hidden = false;
        } else {
            self.state().hidden = !self.session().hidden;
        }
        self.persist(cx);
        cx.notify();
    }
    fn toggle_zen(&mut self, cx: &mut Context<Self>) {
        if self.book.is_none() || self.session().mode == Mode::Draft {
            return;
        }
        self.browse.leave();
        if let Some(code) = self.active_code().cloned() {
            code.update(cx, |c, cx| c.clear_peek(cx));
        }
        self.dragging = false;
        self.zen = !self.zen;
        cx.notify();
    }
    pub(super) fn leave_book(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.reset_pane(cx);
        self.clear_filter(w, cx);
        self.browse.reset();
        self.explorer = explorer::Explorer::default();
        self.editing = false;
        self.zen = false;
        self.book = None;
        Self::appearance(None, w, cx);
        self.close_dialog();
        self.failure.clear();
        self.retry = None;
        self.message.clear();
        self.save_error.clear();
        match self.store.recent() {
            Ok(r) => self.recent = r,
            Err(e) => self.failure = format!("{e:#}"),
        };
        self.categories = self.store.categories().unwrap_or_default();
    }
    fn home(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.persist(cx) {
            self.leave_book(w, cx);
        }
    }
    fn switch(&mut self, w: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Session)) {
        self.reset_pane(cx);
        self.clear_filter(w, cx);
        self.chosen.clear();
        self.merge_groups.clear();
        self.close_dialog();
        self.explorer.reset();
        self.editing = false;
        f(self.state());
        if self.session().mode == Mode::Draft {
            self.zen = false;
        }
        self.align_scope();
        self.tree_handle = ScrollHandle::new();
        self.persist(cx);
    }
    fn module(&mut self, id: &str, cx: &mut Context<Self>) {
        self.reset_pane(cx);
        self.state().select(id);
        self.explorer.reset();
        self.chosen.clear();
        self.nav = None;
        self.persist(cx);
    }
    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Plan) -> Result<()>) -> bool {
        let b = self.book_mut();
        match b.session.change(&b.snapshot, f) {
            Ok(()) => {
                self.chosen.clear();
                self.merge_groups.clear();
                self.close_dialog();
                self.persist(cx);
                true
            }
            Err(e) => {
                self.validation = format!("{e:#}");
                false
            }
        }
    }
    fn confirm(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, error)) = self.session().draft.errors(self.snap()).into_iter().next() {
            // The preview normally disables this path. If the draft has
            // since changed, reveal the full issue in the editor.
            if self.scope().active() {
                self.toggle_scope(cx);
            }
            self.editing = true;
            self.clear_filter(w, cx);
            self.module(&id, cx);
            self.toast(error, cx);
            return;
        }
        match self.book_mut().commit() {
            Ok(()) => {
                self.clear_filter(w, cx);
                self.editing = false;
                self.explorer.reset();
                self.reset_pane(cx);
                self.chosen.clear();
                self.merge_groups.clear();
                self.message.clear();
                self.save_error.clear();
            }
            Err(e) => {
                self.save_error = trf!(
                    "确认失败，旧方案已保留。{e:#}",
                    "Confirm failed; the previous plan was kept. {e:#}"
                );
            }
        }
    }
    fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.book.is_none() {
            return;
        }
        if self.scope().active() && self.session().mode == Mode::Draft {
            if (redo && self.session().can_redo()) || (!redo && self.session().can_undo()) {
                self.toast(
                    tr(
                        "显示全部文件后可撤销或重做草案调整",
                        "Show all files to undo or redo draft edits",
                    ),
                    cx,
                );
            }
            return;
        }
        if redo {
            if !self.session().can_redo() {
                return;
            }
            self.state().redo();
        } else {
            if !self.session().can_undo_in(self.scope()) {
                if self.session().can_undo() {
                    self.toast(
                        tr(
                            "上次操作涉及隐藏文件，显示全部后可撤销",
                            "The last action touched hidden files. Show all files to undo it",
                        ),
                        cx,
                    );
                }
                return;
            }
            self.state().undo();
        }
        self.align_scope();
        self.nav = None;
        self.explorer.invalidate();
        self.chosen.clear();
        self.merge_groups.clear();
        self.persist(cx);
        self.toast(
            if redo {
                tr("已重做", "Redone")
            } else {
                tr("已撤销上次操作", "Undid the last action")
            },
            cx,
        );
    }
    fn style(&mut self, font: u8, dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        for (_, view) in &self.browse.history {
            view.update(cx, |code, cx| code.style(font as f32, dark, cx));
        }
        self.state().font = font;
        self.state().dark = dark;
        if let Pane::Code(view) = &self.pane {
            view.update(cx, |code, cx| code.style(font as f32, dark, cx));
        }
        Self::appearance(dark, window, cx);
        self.persist(cx);
    }
    fn appearance(dark: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        match dark {
            Some(true) => Theme::change(ThemeMode::Dark, Some(window), cx),
            Some(false) => Theme::change(ThemeMode::Light, Some(window), cx),
            None => Theme::sync_system_appearance(Some(window), cx),
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            if self.palette_open {
                self.close_palette(w, cx);
            } else if self.dialog.is_some() {
                self.close_dialog();
            } else if self.browse.dismiss_peek() {
                if let Some(code) = self.active_code().cloned() {
                    code.update(cx, |c, cx| c.clear_peek(cx));
                }
            } else if self.in_find_open {
                self.close_in_find(w, cx);
            } else if self.browse.path_field.read(cx).focus_handle(cx).is_focused(w) {
                self.focus.focus(w);
            } else if self.browse.back() {
                // The original comparison is kept mounted in memory.
            } else if self.explorer.finding {
                self.explorer.finding = false;
                self.clear_path(w, cx);
            } else if self.search.read(cx).focus_handle(cx).is_focused(w) {
                self.focus.focus(w);
            } else if self.zen {
                self.zen = false;
            } else if self.selection.file.is_some() {
                self.reset_pane(cx);
                self.explorer.reset();
                self.nav = None;
                self.persist(cx);
            } else if self.explorer.checkpoint.is_some() {
                self.explorer.reset();
            } else if self.editing {
                self.editing = false;
                self.clear_filter(w, cx);
            }
            self.restore_focus(w, cx);
            cx.notify();
            return;
        }
        if self.dialog.is_some() || self.book.is_none() || !self.focus.is_focused(w) {
            return;
        }
        let mods = e.keystroke.modifiers;
        if (mods.alt || mods.platform) && matches!(key, "left" | "right") {
            let steps = match (mods.platform, key == "left") {
                (true, true) => isize::MIN,
                (true, false) => isize::MAX,
                (false, true) => -1,
                (false, false) => 1,
            };
            if let Some(view) = self.active_code() {
                view.update(cx, |v, cx| v.horizontal(steps, cx));
            }
        } else if mods.platform {
            match key {
                "c" if !mods.shift && !mods.control && !mods.alt => {
                    if let Some(word) = self
                        .active_code()
                        .and_then(|c| c.read(cx).selected_word())
                        .map(str::to_owned)
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(word));
                    }
                }
                "[" => {
                    self.browse.back();
                    self.restore_focus(w, cx);
                }
                "z" => self.undo(mods.shift, cx),
                "-" | "=" | "+" | "0" => {
                    let f = self.session().font;
                    let next = match key {
                        "0" => 13,
                        "-" => f.saturating_sub(1).max(10),
                        _ => (f + 1).min(24),
                    };
                    self.style(next, self.session().dark, w, cx);
                }
                _ => return,
            }
        } else if self.session().mode != Mode::Draft {
            self.reading_key(key, cx);
        }
        cx.notify();
    }
}

fn level(p: Palette, importance: &str) -> Div {
    badge(
        trf!("重要性 · {}", "Importance · {}", rank(importance)),
        match importance {
            "high" => p.danger,
            "medium" => p.warn,
            "low" => p.good,
            _ => p.faint,
        },
    )
}
fn logo(edge: f32) -> impl IntoElement {
    use std::sync::{Arc, LazyLock};
    static IMAGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../assets/ProUse.png").to_vec(),
        ))
    });
    img(IMAGE.clone()).size(px(edge)).flex_none()
}

impl Reader {
    fn recent_row(&self, i: usize, item: &Recent, show_badge: bool, cx: &Context<Self>) -> Div {
        let p = self.p;
        let snapshot = item.snapshot_id.clone();
        let forget = snapshot.clone();
        let forget_title = item.title.clone();
        let forget_files = item.files;
        let cat_sid = snapshot.clone();
        let cat_title = item.title.clone();
        let cat_badge = show_badge
            .then(|| self.categories.get(&snapshot).cloned())
            .flatten();
        row()
            .flex_none()
            .h(px(48.))
            .gap_2()
            .px_2()
            .rounded_md()
            .hover(move |s| s.bg(p.raised))
            .child(
                row()
                    .id(("recent", i))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        strong(item.title.clone(), p.text, 14.)
                            .min_w_0()
                            .truncate(),
                    )
                    .when_some(cat_badge, |el, c| el.child(badge(c, p.accent)))
                    .child(spacer())
                    .child(
                        label(format!("{} 个文件", item.files), p.weak, 13.)
                            .flex_none(),
                    )
                    .child(
                        label(
                            snapshot.get(2..10).unwrap_or_default().to_string(),
                            p.weak,
                            12.,
                        )
                        .font_family("Menlo")
                        .flex_none(),
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        match v.store.path(&snapshot) {
                            Ok(path) => v.import(path, cx),
                            Err(e) => {
                                v.retry = None;
                                v.failure = format!("无法打开这份阅读记录 · {e:#}");
                            }
                        }
                    })),
            )
            .child(self.btn(
                ("categorize", i),
                "归类",
                Kind::Quiet,
                cx,
                move |v, w, cx| v.open_category_editor(cat_sid.clone(), cat_title.clone(), w, cx),
            ))
            .child(self.btn(
                ("forget", i),
                tr("删除", "Delete"),
                Kind::Quiet,
                cx,
                move |v, _, cx| {
                    v.prompt_delete_snapshot(
                        forget.clone(),
                        forget_title.clone(),
                        Some(forget_files),
                        None,
                        false,
                        cx,
                    )
                },
            ))
    }

    fn welcome(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let mut active_cats: Vec<String> = Vec::new();
        let mut uncategorized_count = 0usize;
        for item in &self.recent {
            if let Some(c) = self.categories.get(&item.snapshot_id) {
                if !active_cats.contains(c) {
                    active_cats.push(c.clone());
                }
            } else {
                uncategorized_count += 1;
            }
        }
        let has_cats = !active_cats.is_empty();
        let active_filter = self.home_category.as_deref().filter(|f| {
            if f.is_empty() {
                has_cats && uncategorized_count > 0
            } else {
                active_cats.iter().any(|c| c == f)
            }
        });

        let mut header_row = row().gap_2().flex_none().child(strong("最近阅读", p.weak, 13.));
        if has_cats {
            header_row = header_row.child(spacer()).child(self.btn(
                "cat-filter-all",
                format!("全部 ({})", self.recent.len()),
                if active_filter.is_none() {
                    Kind::On
                } else {
                    Kind::Quiet
                },
                cx,
                |v, _, _| v.home_category = None,
            ));
            for (idx, cat) in active_cats.iter().enumerate() {
                let count = self
                    .recent
                    .iter()
                    .filter(|r| self.categories.get(&r.snapshot_id) == Some(cat))
                    .count();
                let picked = cat.clone();
                let is_on = active_filter == Some(cat.as_str());
                header_row = header_row.child(self.btn(
                    ("cat-filter", idx),
                    format!("{cat} ({count})"),
                    if is_on { Kind::On } else { Kind::Quiet },
                    cx,
                    move |v, _, _| v.home_category = Some(picked.clone()),
                ));
            }
            if uncategorized_count > 0 {
                header_row = header_row.child(self.btn(
                    "cat-filter-none",
                    format!("未归类 ({uncategorized_count})"),
                    if active_filter == Some("") {
                        Kind::On
                    } else {
                        Kind::Quiet
                    },
                    cx,
                    |v, _, _| v.home_category = Some(String::new()),
                ));
            }
        }

        let mut list = col().id("recent-scroll").flex_1().overflow_y_scroll();
        if self.recent.is_empty() {
            list = list.child(
                col()
                    .items_center()
                    .py_4()
                    .gap_2()
                    .child(strong("还没有阅读记录", p.text, 15.))
                    .child(label(
                        "打开本地阅读包或 manifest.json，之后可以从这里继续。",
                        p.weak,
                        13.,
                    )),
            );
        } else if !has_cats || active_filter.is_some() {
            for (i, item) in self.recent.iter().enumerate() {
                let item_cat = self.categories.get(&item.snapshot_id).map(String::as_str);
                let keep = match active_filter {
                    None => true,
                    Some("") => item_cat.is_none(),
                    Some(c) => item_cat == Some(c),
                };
                if keep {
                    list = list.child(self.recent_row(i, item, false, cx));
                }
            }
        } else {
            for cat in &active_cats {
                let group_items: Vec<(usize, &Recent)> = self
                    .recent
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| self.categories.get(&r.snapshot_id) == Some(cat))
                    .collect();
                list = list.child(
                    row()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .gap_2()
                        .child(badge(cat.clone(), p.accent))
                        .child(label(format!("{} 份方案", group_items.len()), p.faint, 12.)),
                );
                for (i, item) in group_items {
                    list = list.child(self.recent_row(i, item, false, cx));
                }
            }
            if uncategorized_count > 0 {
                list = list.child(
                    row()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .gap_2()
                        .child(strong("未归类", p.faint, 12.)),
                );
                for (i, item) in self
                    .recent
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !self.categories.contains_key(&r.snapshot_id))
                {
                    list = list.child(self.recent_row(i, item, false, cx));
                }
            }
        }

        let recent = col()
            .w_full()
            .max_w(px(664.))
            .min_h_0()
            .flex_1()
            .border_t_1()
            .border_color(p.line)
            .pt_4()
            .gap_2()
            .child(header_row)
            .child(list);
        col()
            .flex_1()
            .w_full()
            .items_center()
            .bg(p.canvas)
            .child(
                col()
                    .w_full()
                    .flex_1()
                    .max_h(px(690.))
                    .my_auto()
                    .items_center()
                    .pt(px(if self.short { 12. } else { 24. }))
                    .child(logo(if self.short { 98. } else { 124. }))
                    .child(strong("ProUse", p.text, 30.).flex_none())
                    .child(
                        label(
                            tr(
                                "先看功能变化，再核对关键代码。",
                                "See what changed by feature first, then verify the key code.",
                            ),
                            p.weak,
                            15.,
                        )
                        .mt_1()
                        .flex_none(),
                    )
                    .child(
                        row()
                            .flex_none()
                            .mt_5()
                            .mb_6()
                            .gap_3()
                            .child(
                                self.btn(
                                    "open",
                                    tr("打开工作区或草案…   ⌘O", "Open Workspace or Draft…   ⌘O"),
                                    Kind::Primary,
                                    cx,
                                    |v, _, cx| v.choose(cx),
                                )
                                .h(px(36.))
                                .px_4(),
                            )
                            .child(
                                self.btn(
                                    "example",
                                    tr("试读示例", "Try Example"),
                                    Kind::Normal,
                                    cx,
                                    |v, _, cx| v.example(cx),
                                )
                                .h(px(36.))
                                .px_4(),
                            )
                            .child(
                                self.btn(
                                    "import-external",
                                    tr("从 Orca / Herdr 导入", "Import from Orca / Herdr"),
                                    Kind::Normal,
                                    cx,
                                    |v, _, cx| v.open_integrations(cx),
                                )
                                .h(px(36.))
                                .px_4(),
                            )
                            .child(
                                self.btn(
                                    "onboarding",
                                    tr("新手引导", "Onboarding"),
                                    Kind::Quiet,
                                    cx,
                                    |v, _, _| v.open_onboarding(),
                                )
                                .h(px(36.))
                                .px_3(),
                            )
                            .child(
                                self.btn(
                                    "settings",
                                    tr("设置", "Settings"),
                                    Kind::Quiet,
                                    cx,
                                    |v, _, _| v.dialog(Dialog::Settings(Section::General)),
                                )
                                .h(px(36.))
                                .px_3(),
                            ),
                    )
                    .child(recent),
            )
            .child(
                row()
                    .w_full()
                    .h(px(52.))
                    .flex_none()
                    .border_t_1()
                    .border_color(p.line)
                    .bg(p.panel)
                    .px_5()
                    .gap_3()
                    .child(
                        strong(
                            tr("在 Agent 对话中使用", "Use in an Agent chat"),
                            p.weak,
                            12.,
                        )
                        .flex_none(),
                    )
                    .child(label(call(), p.text, 13.).truncate())
                    .child(spacer())
                    .child(self.btn(
                        "copy-call",
                        tr("复制调用示例", "Copy Example Prompt"),
                        Kind::Normal,
                        cx,
                        |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(call().to_string()));
                        },
                    )),
            )
    }

    pub(super) fn scope_state(&self) -> Option<(bool, usize)> {
        let book = self.book.as_ref()?;
        if book.ephemeral || !self.snap().features.active() {
            return None;
        }
        let scope = self.scope();
        Some((scope.active(), scope.count()))
    }
    pub(super) fn scope_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let (active, hidden) = self.scope_state().unwrap_or((false, 0));
        self.btn(
            "features-only",
            if active {
                trf!(
                    "✓ 只看功能改动 · 隐藏 {hidden}",
                    "✓ Feature changes only · {hidden} hidden"
                )
            } else {
                tr("只看功能改动", "Feature changes only").into()
            },
            if active { Kind::On } else { Kind::Normal },
            cx,
            |v, _, cx| v.toggle_scope(cx),
        )
    }
    fn header(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let s = self.session();
        let m = &self.snap().manifest;
        let draft = s.mode == Mode::Draft;
        let scope = self.scope();
        let (n, total) = scope.progress(&self.snap().sorted, &s.read_file_ids);
        row()
            .flex_none()
            .h(px(54.))
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(p.line)
            .child(self.btn("library", tr("‹ 最近", "‹ Recent"), Kind::Quiet, cx, |v, w, cx| {
                v.home(w, cx)
            }))
            .when(!draft, |el| {
                let left_hidden = s.hidden;
                el.child(div().w(px(1.)).h(px(18.)).bg(p.line))
                    .child(
                        row()
                            .id("toggle-sidebar")
                            .flex_none()
                            .size(px(28.))
                            .rounded_md()
                            .justify_center()
                            .cursor_pointer()
                            .when(!left_hidden, |el| el.bg(p.accent_bg))
                            .hover(move |s| s.bg(p.raised))
                            .child(explorer::glyph(
                                explorer::Glyph::Sidebar,
                                if left_hidden { p.weak } else { p.accent },
                            ))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(if left_hidden {
                                    tr("显示功能点  ⌘B", "Show features  ⌘B")
                                } else {
                                    tr("收起功能点  ⌘B", "Hide features  ⌘B")
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.focus.focus(w);
                                v.toggle_sidebar(cx);
                            })),
                    )
                    .child(
                        row()
                            .id("toggle-zen")
                            .flex_none()
                            .size(px(28.))
                            .rounded_md()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.raised))
                            .child(explorer::glyph(explorer::Glyph::Zen, p.weak))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new(tr("禅模式（全屏看 Diff）  ⌘⇧↩", "Zen mode (fullscreen diff)  ⌘⇧↩"))
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.focus.focus(w);
                                v.toggle_zen(cx);
                            })),
                    )
            })
            .child(div().w(px(1.)).h(px(18.)).bg(p.line))
            .child(
                col()
                    .flex_1()
                    .pl_2()
                    .child(strong(m.title.clone(), p.text, 15.).truncate())
                    .child(
                        label(
                            format!(
                                "{}   ·   {}  →  {}",
                                m.source_label, m.before_label, m.after_label
                            ),
                            p.weak,
                            11.,
                        )
                        .truncate(),
                    ),
            )
            .when(!self.book().ephemeral, |el| {
                if let Some(cat) = self.current_category().map(str::to_owned) {
                    el.child(
                        self.btn(
                            "category-switch",
                            format!("{cat} ▾"),
                            Kind::Normal,
                            cx,
                            |v, _, cx| v.open_category_switcher(cx),
                        )
                        .max_w(px(124.))
                        .overflow_hidden()
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new("切换同归类阅读方案或修改归类")
                                .build(w, cx)
                        }),
                    )
                } else if !self.short {
                    let sid = m.snapshot_id.clone();
                    let title = m.title.clone();
                    el.child(
                        self.btn("category-set", "归类", Kind::Quiet, cx, move |v, w, cx| {
                            v.open_category_editor(sid.clone(), title.clone(), w, cx)
                        })
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "设置方案归类（如：资料库、修 Bug）",
                            )
                            .build(w, cx)
                        }),
                    )
                } else {
                    el
                }
            })
            .when(!draft, |el| {
                let bound = s.workspace.clone();
                let ws_button = if let Some(root) = bound {
                    let name = root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| tr("工作区", "Workspace").into());
                    let hint = trf!("已关联工作区：{}  ·  点击切换", "Bound workspace: {}  ·  click to switch", root.display());
                    self.btn("workspace-chip", name, Kind::Normal, cx, |v, _, cx| {
                        v.bind_workspace(cx)
                    })
                    .max_w(px(120.))
                    .overflow_hidden()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                } else {
                    self.btn("bind-workspace", tr("关联工作区", "Bind Workspace"), Kind::On, cx, |v, _, cx| {
                        v.bind_workspace(cx)
                    })
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new(
                            tr("绑定本地项目文件夹，支持跨文件定义跳转与全库搜索", "Bind a local project folder for cross-file definition jumps and project-wide search"),
                        )
                        .build(w, cx)
                    })
                };
                el.child(ws_button)
                    .when(!self.book().ephemeral, |el| {
                        el.child(
                            col()
                                .w(px(88.))
                                .flex_none()
                                .gap_1()
                                .mx_2()
                                .child(strong(trf!("已读 {n} / {total}", "Read {n} / {total}"), p.weak, 12.).truncate())
                                .child(
                                    div().w_full().h(px(3.)).bg(p.raised).rounded_full().child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(n as f32 / total.max(1) as f32))
                                            .rounded_full()
                                            .bg(p.good),
                                    ),
                                ),
                        )
                    })
            })
            .when(draft && self.editing, |el| {
                el.child(self.btn(
                    "close-editor",
                    tr("方案预览", "Plan Preview"),
                    Kind::Link,
                    cx,
                    |v, w, cx| {
                        v.editing = false;
                        v.clear_filter(w, cx);
                    },
                ))
            })
            .child(
                self.btn("more", "•••", Kind::Quiet, cx, |v, _, _| {
                    v.dialog(Dialog::Display)
                })
                .tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new(tr("更多操作", "More actions")).build(w, cx)
                }),
            )
    }
    fn notices(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let mut stack = col().flex_none();
        if !self.save_error.is_empty() {
            stack = stack.child(
                row()
                    .gap_3()
                    .bg(p.danger.opacity(0.1))
                    .px_4()
                    .py_1()
                    .child(label(self.save_error.clone(), p.danger, 13.).flex_1())
                    .child(self.btn(
                        "retry-save",
                        tr("重试保存", "Retry Save"),
                        Kind::Normal,
                        cx,
                        |v, _, cx| {
                            v.persist(cx);
                        },
                    )),
            );
        }
        if !self.failure.is_empty() {
            stack = stack.child(
                row()
                    .gap_3()
                    .bg(p.danger.opacity(0.1))
                    .px_4()
                    .py_2()
                    .child(label(self.failure.clone(), p.danger, 13.).flex_1())
                    .when(self.retry.is_some(), |bar| {
                        bar.child(self.btn(
                            "retry-open",
                            tr("重试导入", "Retry Import"),
                            Kind::Normal,
                            cx,
                            |v, _, cx| {
                                if let Some(path) = v.retry.clone() {
                                    v.import(path, cx)
                                }
                            },
                        ))
                    })
                    .child(self.btn(
                        "other",
                        tr("重新打开", "Reopen"),
                        Kind::Normal,
                        cx,
                        |v, _, cx| v.choose(cx),
                    ))
                    .child(
                        self.btn("back", tr("返回", "Back"), Kind::Quiet, cx, |v, _, _| {
                            v.failure.clear();
                            v.retry = None;
                        }),
                    ),
            );
        }
        if let Some(book) = &self.book
            && let Some(plan) = &book.session.candidate
        {
            let state = if book.session.candidate_is_stale() {
                tr("较早或分叉的候选", "Older or diverged candidate")
            } else {
                tr("新候选", "New candidate")
            };
            stack = stack.child(
                row()
                    .gap_2()
                    .bg(p.accent_bg)
                    .px_4()
                    .py_1()
                    .child(
                        label(
                            trf!(
                                "{state} v{} · 当前草案 v{} · 确认版 {}",
                                "{state} v{} · current draft v{} · confirmed {}",
                                plan.revision,
                                book.session.draft.revision,
                                book.session.confirmed.as_ref().map_or(
                                    tr("尚无", "none").into(),
                                    |p| format!("v{}", p.revision)
                                )
                            ),
                            p.accent,
                            13.,
                        )
                        .flex_1(),
                    )
                    .child(self.btn(
                        "candidate",
                        tr("查看候选", "View Candidate"),
                        Kind::Normal,
                        cx,
                        |v, _, _| v.dialog(Dialog::Candidate),
                    )),
            );
        }
        if !self.message.is_empty() {
            stack = stack.child(
                row()
                    .px_4()
                    .py_1()
                    .bg(p.accent_bg)
                    .child(
                        label(self.message.clone(), p.accent, 13.)
                            .flex_1()
                            .truncate(),
                    )
                    .child(self.btn(
                        "dismiss-toast",
                        tr("知道了", "Got it"),
                        Kind::Quiet,
                        cx,
                        |v, _, _| v.message.clear(),
                    )),
            );
        }
        stack
    }
}

impl Render for Reader {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.short = f32::from(w.viewport_size().width) < 1120.;
        self.p = self
            .book
            .as_ref()
            .and_then(|b| b.session.dark)
            .map(Palette::new)
            .unwrap_or_else(|| Palette::system(w));
        let p = self.p;
        let mut root = col()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(p.canvas)
            .text_color(p.text)
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|v, _: &crate::Choose, _, cx| {
                if v.dialog.is_none() {
                    v.choose(cx)
                }
            }))
            .on_action(cx.listener(|v, _: &crate::Find, w, cx| {
                if v.opening.is_none() && v.book.is_some() && v.dialog.is_none() {
                    if v.session().mode == Mode::Draft {
                        if !v.editing {
                            return;
                        }
                        v.search.update(cx, |s, cx| s.focus(w, cx));
                    } else if v.search.read(cx).focus_handle(cx).is_focused(w) {
                        v.search.update(cx, |s, cx| s.focus(w, cx));
                    } else if let Some(code) = v.active_code().cloned() {
                        v.open_in_find(&code, w, cx);
                    } else {
                        v.explorer.finding = true;
                        v.search.update(cx, |s, cx| s.focus(w, cx));
                    }
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|v, _: &crate::FindCode, w, cx| {
                if v.opening.is_none()
                    && v.dialog.is_none()
                    && v.book.is_some()
                    && v.session().mode != Mode::Draft
                {
                    v.show_search(w, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &crate::Palette, w, cx| {
                if v.opening.is_none() && v.dialog.is_none() {
                    v.toggle_palette(w, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &crate::Settings, w, cx| {
                if v.opening.is_none() && v.dialog.is_none() {
                    if v.palette_open {
                        v.close_palette(w, cx);
                    }
                    v.dialog(Dialog::Settings(Section::General));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|v, _: &crate::ToggleSidebar, _, cx| {
                if v.opening.is_none() && v.dialog.is_none() {
                    v.toggle_sidebar(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &crate::ToggleZen, _, cx| {
                if v.opening.is_none() && v.dialog.is_none() {
                    v.toggle_zen(cx);
                }
            }))
            .on_modifiers_changed(cx.listener(|v, e: &ModifiersChangedEvent, _, cx| {
                if v.opening.is_none()
                    && v.dialog.is_none()
                    && let Some(view) = v.active_code()
                {
                    view.update(cx, |c, cx| c.modifiers(e.modifiers.platform, cx));
                }
            }))
            .on_action(cx.listener(|v, _: &crate::Quit, _, cx| {
                if v.persist(cx) {
                    cx.quit()
                }
            }))
            .on_action(cx.listener(|v, _: &crate::Close, w, cx| {
                if v.persist(cx) {
                    w.remove_window()
                }
            }))
            .on_key_down(cx.listener(|v, e, w, cx| v.key(e, w, cx)))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, w, cx| {
                if v.opening.is_some() || v.dialog.is_some() {
                    return;
                }
                // Track the central split across both sidebars, even when
                // a fast drag leaves the comparison before the next frame.
                if let Some(view) = v.active_code().cloned() {
                    if view.read(cx).dragging_split() {
                        view.update(cx, |code, cx| code.drag_split(e, cx));
                        return;
                    }
                    if view.read(cx).dragging_minimap() {
                        view.update(cx, |code, cx| code.drag_minimap(e, cx));
                        return;
                    }
                }
                if v.dragging && v.book.is_some() {
                    if e.pressed_button != Some(MouseButton::Left) {
                        v.dragging = false;
                        return;
                    }
                    let width = f32::from(w.viewport_size().width);
                    if v.right_drag {
                        let max = (width - v.sidebar_width(width) - 410.).clamp(198., 520.);
                        v.state().explorer_sized = true;
                        v.state().explorer =
                            (width - f32::from(e.position.x)).clamp(198., max) as u16;
                    } else {
                        let max = (width - v.explorer_width(width) - 410.).clamp(158., 400.);
                        v.state().sidebar_sized = true;
                        v.state().sidebar = f32::from(e.position.x).clamp(158., max) as u16;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    if v.dragging {
                        v.dragging = false;
                        v.persist(cx);
                    }
                }),
            );
        if self.book.is_some() && !self.zen {
            root = root.child(self.header(cx));
        }
        root = root.child(self.notices(cx));
        if self.book.is_none() {
            root = root.child(self.welcome(cx));
        } else if self.session().mode == Mode::Draft && self.all_filtered() {
            root = root.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(logo(76.))
                    .child(strong(tr("没有功能文件", "No feature files"), p.text, 20.))
                    .child(label(
                        tr(
                            "这份改动仅包含测试或文档，已读状态保持不变。",
                            "This change only contains tests or docs. Read state is unchanged.",
                        ),
                        p.weak,
                        14.,
                    ))
                    .child(self.btn(
                        "show-all",
                        trf!(
                            "查看全部 {} 个文件",
                            "View all {} file(s)",
                            self.scope().count()
                        ),
                        Kind::Primary,
                        cx,
                        |v, _, cx| v.toggle_scope(cx),
                    )),
            );
        } else if self.session().mode == Mode::Draft {
            root = root.child(self.preview(cx));
        } else {
            if let Pane::Code(view) = &self.pane {
                let next = self.review_state();
                if view.read(cx).review_state != next {
                    view.update(cx, |code, _| code.review_state = next);
                }
            }
            root = root.child(self.reading(w, cx));
            if self.dialog.is_none()
                && !self.palette_open
                && let Some(pop) = self.peek(w, cx)
            {
                root = root.child(pop);
            }
        }
        if let Some(d) = &self.dialog {
            root = root.child(self.render_dialog(d, w, cx));
        }
        if self.palette_open {
            root = root.child(self.render_palette(cx));
        }
        if self.opening.is_some() {
            root = root.child(
                row()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .justify_center()
                    .bg(p.canvas.opacity(0.91))
                    .child(strong(
                        tr(
                            "正在校验文件，并建立本机副本…",
                            "Verifying files and creating a local copy…",
                        ),
                        p.weak,
                        16.,
                    )),
            );
        }
        root
    }
}
