//! Quick command palette (`⌘⇧P`) with relaunch, terminal launch, and core reader actions.
use super::*;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteAction {
    Relaunch,
    OpenTerminal,
    CopyCli,
    OpenPicker,
    ImportExternal,
    Onboarding,
    SwitchCategory,
    EditCategory,
    DeletePlan,
    BindWorkspace,
    BrowseWorkspace(PathBuf),
    RefreshWorkspace(PathBuf),
    Home,
    InFileFind,
    TreeFilter,
    GlobalSearch,
    ToggleSidebar,
    ToggleZen,
    ToggleUnread,
    ToggleScope,
    CopyCurrentPath,
    Undo,
    SetTheme(Option<bool>),
    SetFont(u8),
    DisplayDialog,
    Settings,
    Updates,
    Quit,
}

#[derive(Clone, Debug)]
pub(super) struct PaletteItem {
    pub(super) label: String,
    pub(super) detail: &'static str,
    pub(super) shortcut: &'static str,
    keywords: &'static str,
    pub(super) action: PaletteAction,
}

pub(super) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub(super) fn cli_command(workspace: Option<&std::path::Path>, folder_only: bool) -> String {
    match (workspace, folder_only) {
        (Some(root), true) => format!("prouse --workspace {}", shell_quote(&root.to_string_lossy())),
        (Some(root), false) => format!("cd {} && prouse", shell_quote(&root.to_string_lossy())),
        (None, _) => "prouse".into(),
    }
}

pub(super) fn relaunch_args(
    ephemeral: bool,
    workspace: Option<&std::path::Path>,
    snapshot_folder: Option<&std::path::Path>,
) -> Vec<std::ffi::OsString> {
    if ephemeral && let Some(root) = workspace {
        vec!["--workspace".into(), root.as_os_str().to_owned()]
    } else if !ephemeral && let Some(folder) = snapshot_folder {
        vec![folder.as_os_str().to_owned()]
    } else if let Some(root) = workspace {
        vec![root.as_os_str().to_owned()]
    } else {
        vec![]
    }
}

fn matches_item(item: &PaletteItem, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {} {}",
        item.label.to_lowercase(),
        item.detail.to_lowercase(),
        item.shortcut.to_lowercase(),
        item.keywords.to_lowercase()
    );
    q.split_whitespace().all(|part| hay.contains(part))
}

impl Reader {
    pub(super) fn palette_items(&self, cx: &App) -> Vec<PaletteItem> {
        let mut items = Vec::new();
        let has_book = self.book.is_some();
        let reading = has_book && self.session().mode != Mode::Draft;
        let ephemeral = self.book.as_ref().is_some_and(|b| b.ephemeral);
        let ws = self.book.as_ref().and_then(|b| b.session.workspace.clone());
        let has_code = self.active_code().is_some();

        items.push(PaletteItem {
            label: tr("重开 ProUse", "Relaunch ProUse").into(),
            detail: tr("保存进度并重启应用", "Save progress and restart the app"),
            shortcut: "",
            keywords: "restart relaunch reload reopen chongqi chongkai",
            action: PaletteAction::Relaunch,
        });
        if ws.is_some() {
            items.push(PaletteItem {
                label: tr("在终端打开当前工作区", "Open Current Workspace in Terminal").into(),
                detail: tr(
                    "启动 Terminal 并定位到项目目录",
                    "Launch Terminal in the project folder",
                ),
                shortcut: "",
                keywords: "terminal term shell zhongduan console",
                action: PaletteAction::OpenTerminal,
            });
        }
        items.push(PaletteItem {
            label: tr("复制终端重开命令", "Copy Terminal Relaunch Command").into(),
            detail: if ws.is_some() {
                tr(
                    "复制 prouse 命令到剪贴板",
                    "Copy the prouse command to the clipboard",
                )
            } else {
                tr("复制 prouse 启动命令", "Copy the prouse launch command")
            },
            shortcut: "",
            keywords: "terminal cli copy prouse command zhongduan mingli",
            action: PaletteAction::CopyCli,
        });
        items.push(PaletteItem {
            label: tr("打开工作区或草案…", "Open Workspace or Draft…").into(),
            detail: tr(
                "选择本地文件夹或阅读包",
                "Choose a local folder or review package",
            ),
            shortcut: "⌘O",
            keywords: "open folder workspace package dakai wenjianjia",
            action: PaletteAction::OpenPicker,
        });
        items.push(PaletteItem {
            label: tr(
                "从 Orca / Herdr 导入工作区",
                "Import Workspaces from Orca / Herdr",
            )
            .into(),
            detail: tr(
                "只读扫描本机仓库、Worktree 与活跃终端目录",
                "Read-only scan of local repos, worktrees, and active terminal folders",
            ),
            shortcut: "",
            keywords: "import orca herdr oka herd worktree workspace daoru",
            action: PaletteAction::ImportExternal,
        });
        items.push(PaletteItem {
            label: tr("新手引导", "Onboarding").into(),
            detail: tr(
                "查看安装 Prompt 与快捷键指南",
                "Install prompts and shortcut guide",
            ),
            shortcut: "",
            keywords: "onboarding guide help tutorial prompt xinshou yindao",
            action: PaletteAction::Onboarding,
        });

        if has_book {
            if !ephemeral {
                if let Some(cat) = self.current_category() {
                    items.push(PaletteItem {
                        label: format!("切换「{cat}」同类方案…"),
                        detail: "在同一归类的不同版本或 Diff 方案间切换",
                        shortcut: "",
                        keywords: "category switch version cr qiehuan guilei fenlei",
                        action: PaletteAction::SwitchCategory,
                    });
                }
                items.push(PaletteItem {
                    label: "设置当前方案归类…".into(),
                    detail: "归入如资料库、修 Bug 等类别",
                    shortcut: "",
                    keywords: "category group tag guilei fenlei",
                    action: PaletteAction::EditCategory,
                });
                items.push(PaletteItem {
                    label: tr("删除当前方案…", "Delete Current Plan…").into(),
                    detail: tr(
                        "移除记录、删除本机副本或工作区草稿",
                        "Remove entry, local copy, or workspace draft",
                    ),
                    shortcut: "",
                    keywords: "delete remove forget plan shanchu yichu fangan",
                    action: PaletteAction::DeletePlan,
                });
            }
            items.push(PaletteItem {
                label: if ws.is_some() {
                    tr("切换关联工作区…", "Switch Bound Workspace…")
                } else {
                    tr("关联工作区…", "Bind Workspace…")
                }
                .into(),
                detail: tr(
                    "绑定文件夹以启用跨文件跳转与搜索",
                    "Bind a folder to enable cross-file jumps and search",
                ),
                shortcut: "",
                keywords: "bind workspace folder link guanlian gongzuoqu",
                action: PaletteAction::BindWorkspace,
            });
            if let Some(root) = ws.clone() {
                if !ephemeral {
                    items.push(PaletteItem {
                        label: tr(
                            "直接浏览当前工作区文件夹",
                            "Browse Current Workspace Folder",
                        )
                        .into(),
                        detail: tr("只读浏览整个项目目录", "Browse the whole project read-only"),
                        shortcut: "",
                        keywords: "browse folder workspace liulan wenjianjia",
                        action: PaletteAction::BrowseWorkspace(root.clone()),
                    });
                }
                items.push(PaletteItem {
                    label: tr("刷新工作区索引", "Refresh Workspace Index").into(),
                    detail: tr(
                        "重新扫描目录与 TypeScript 配置",
                        "Rescan folders and TypeScript config",
                    ),
                    shortcut: "",
                    keywords: "refresh reload rescan shuaxin",
                    action: PaletteAction::RefreshWorkspace(root),
                });
            }
            items.push(PaletteItem {
                label: tr("返回最近阅读", "Back to Recent").into(),
                detail: tr("回到启动首页", "Return to the home screen"),
                shortcut: "",
                keywords: "home recent library zuijin shouye",
                action: PaletteAction::Home,
            });
        }

        if reading {
            if has_code {
                items.push(PaletteItem {
                    label: tr("查找当前文件文本", "Find in Current File").into(),
                    detail: tr("打开文件内查找栏", "Open the find bar"),
                    shortcut: "⌘F",
                    keywords: "find search text file chazhao wenjian",
                    action: PaletteAction::InFileFind,
                });
            }
            items.push(PaletteItem {
                label: tr("筛选右侧文件路径", "Filter File Paths").into(),
                detail: tr("聚焦文件树路径搜索框", "Focus the file tree path filter"),
                shortcut: if has_code { "" } else { "⌘F" },
                keywords: "filter tree path shaixuan lujing",
                action: PaletteAction::TreeFilter,
            });
            items.push(PaletteItem {
                label: tr("全局搜索代码", "Search Code Globally").into(),
                detail: tr(
                    "搜索整个工作区或快照源码",
                    "Search the whole workspace or snapshot source",
                ),
                shortcut: "⌘⇧F",
                keywords: "global search code quanju sousuo",
                action: PaletteAction::GlobalSearch,
            });
            items.push(PaletteItem {
                label: if self.session().hidden {
                    tr("显示左侧功能点", "Show Feature Sidebar")
                } else {
                    tr("收起左侧功能点", "Hide Feature Sidebar")
                }
                .into(),
                detail: tr("切换功能导航栏", "Toggle the feature navigation"),
                shortcut: "⌘B",
                keywords: "sidebar collapse hide show fold cehlan gongnengdian",
                action: PaletteAction::ToggleSidebar,
            });
            items.push(PaletteItem {
                label: if self.zen {
                    tr("退出禅模式", "Exit Zen Mode")
                } else {
                    tr(
                        "进入禅模式（全屏看 Diff）",
                        "Enter Zen Mode (Fullscreen Diff)",
                    )
                }
                .into(),
                detail: tr("隐藏顶栏与左右侧栏", "Hide the top bar and both sidebars"),
                shortcut: "⌘⇧↩",
                keywords: "zen fullscreen focus quanping chanmoshi",
                action: PaletteAction::ToggleZen,
            });
            if !ephemeral {
                items.push(PaletteItem {
                    label: if self.only_unread {
                        tr("显示全部已读与未读文件", "Show Read and Unread Files")
                    } else {
                        tr("仅看未读文件", "Show Unread Files Only")
                    }
                    .into(),
                    detail: tr("切换右侧文件树筛选", "Toggle the file tree filter"),
                    shortcut: "",
                    keywords: "unread weidu filter",
                    action: PaletteAction::ToggleUnread,
                });
                if self.snap().features.active() {
                    items.push(PaletteItem {
                        label: if self.scope().active() {
                            tr(
                                "显示全部改动（含测试与文档）",
                                "Show All Changes (Tests and Docs Included)",
                            )
                        } else {
                            tr("只看功能改动", "Feature Changes Only")
                        }
                        .into(),
                        detail: tr("切换过滤范围", "Toggle the filter scope"),
                        shortcut: "",
                        keywords: "scope filter feature test doc",
                        action: PaletteAction::ToggleScope,
                    });
                }
            }
            if self.current_copy_path().is_some() {
                items.push(PaletteItem {
                    label: tr("复制当前文件路径", "Copy Current File Path").into(),
                    detail: tr("写入剪贴板", "Write to the clipboard"),
                    shortcut: "",
                    keywords: "copy path fuzhi lujing",
                    action: PaletteAction::CopyCurrentPath,
                });
            }
            if self.session().can_undo_in(self.scope()) {
                items.push(PaletteItem {
                    label: tr("撤销上次操作", "Undo Last Action").into(),
                    detail: tr("撤回已读标记或调整", "Revert a read mark or edit"),
                    shortcut: "⌘Z",
                    keywords: "undo chexiao",
                    action: PaletteAction::Undo,
                });
            }
        }

        if has_book {
            let font = self.session().font;
            items.push(PaletteItem {
                label: tr("切换为深色外观", "Switch to Dark Appearance").into(),
                detail: tr("外观", "Appearance"),
                shortcut: "",
                keywords: "dark theme night shense heiye",
                action: PaletteAction::SetTheme(Some(true)),
            });
            items.push(PaletteItem {
                label: tr("切换为浅色外观", "Switch to Light Appearance").into(),
                detail: tr("外观", "Appearance"),
                shortcut: "",
                keywords: "light theme day qianse baitian",
                action: PaletteAction::SetTheme(Some(false)),
            });
            items.push(PaletteItem {
                label: tr("外观跟随系统", "Match System Appearance").into(),
                detail: tr("外观", "Appearance"),
                shortcut: "",
                keywords: "system auto theme xitong",
                action: PaletteAction::SetTheme(None),
            });
            items.push(PaletteItem {
                label: tr("放大代码字号", "Increase Code Font Size").into(),
                detail: tr("显示", "Display"),
                shortcut: "⌘+",
                keywords: "font zoom larger bigger zihao fangda",
                action: PaletteAction::SetFont((font + 1).min(24)),
            });
            items.push(PaletteItem {
                label: tr("缩小代码字号", "Decrease Code Font Size").into(),
                detail: tr("显示", "Display"),
                shortcut: "⌘-",
                keywords: "font zoom smaller zihao suoxiao",
                action: PaletteAction::SetFont(font.saturating_sub(1).max(10)),
            });
            items.push(PaletteItem {
                label: tr("重置代码字号（13 px）", "Reset Code Font Size (13 px)").into(),
                detail: tr("显示", "Display"),
                shortcut: "⌘0",
                keywords: "font reset zihao chongzhi",
                action: PaletteAction::SetFont(13),
            });
            items.push(PaletteItem {
                label: tr("更多操作…", "More Actions…").into(),
                detail: tr("撤销、工作区与快捷键", "Undo, workspace, and shortcuts"),
                shortcut: "",
                keywords: "more actions undo gengduo",
                action: PaletteAction::DisplayDialog,
            });
        }

        items.push(PaletteItem {
            label: tr("设置…", "Settings…").into(),
            detail: tr(
                "语言、外观、快捷键与更新",
                "Language, appearance, shortcuts, and updates",
            ),
            shortcut: "⌘,",
            keywords: "settings preferences language display shezhi yuyan",
            action: PaletteAction::Settings,
        });
        items.push(PaletteItem {
            label: tr("检查更新…", "Check for Updates…").into(),
            detail: tr(
                "查看当前版本并安装新版本",
                "See the current version and install a new one",
            ),
            shortcut: "",
            keywords: "update upgrade version release gengxin banben",
            action: PaletteAction::Updates,
        });
        items.push(PaletteItem {
            label: tr("退出 ProUse", "Quit ProUse").into(),
            detail: tr("保存进度并关闭应用", "Save progress and close the app"),
            shortcut: "⌘Q",
            keywords: "quit exit tuichu",
            action: PaletteAction::Quit,
        });

        let query = self.palette_field.read(cx).value().to_string();
        items
            .into_iter()
            .filter(|item| matches_item(item, &query))
            .collect()
    }

    fn current_copy_path(&self) -> Option<String> {
        if let Some((loc, _)) = self.browse.history.last() {
            return Some(format!("{}:{}", loc.source.path, loc.line));
        }
        let id = self.selection.file.as_deref()?;
        let f = self.snap().file(id)?;
        Some(f.path().to_string())
    }

    pub(super) fn toggle_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.close_palette(w, cx);
            return;
        }
        self.browse.pause_navigation();
        self.palette_open = true;
        self.palette_index = 0;
        self.palette_scroll = ScrollHandle::new();
        self.palette_field
            .update(cx, |f, cx| {
                f.set_value("", w, cx);
                f.focus(w, cx);
            });
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette_open = false;
            self.restore_focus(w, cx);
            cx.notify();
        }
    }

    pub(super) fn step_palette(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.palette_items(cx).len();
        if len == 0 {
            self.palette_index = 0;
            return;
        }
        let next = self.palette_index.min(len - 1) as isize + delta;
        self.palette_index = next.rem_euclid(len as isize) as usize;
        self.palette_scroll.scroll_to_item(self.palette_index);
        cx.notify();
    }

    pub(super) fn run_palette_action(
        &mut self,
        action: PaletteAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        self.focus.focus(w);
        match action {
            PaletteAction::Relaunch => self.relaunch(cx),
            PaletteAction::OpenTerminal => {
                if let Some(root) = self.book.as_ref().and_then(|b| b.session.workspace.clone()) {
                    match Command::new("/usr/bin/open")
                        .args(["-a", "Terminal"])
                        .arg(&root)
                        .spawn()
                    {
                        Ok(_) => {
                            self.toast(tr("已在终端打开工作区", "Workspace opened in Terminal"), cx)
                        }
                        Err(e) => {
                            self.toast(trf!("无法打开终端 · {e}", "Cannot open Terminal · {e}"), cx)
                        }
                    }
                } else {
                    self.toast(tr("请先关联工作区", "Bind a workspace first"), cx);
                }
            }
            PaletteAction::CopyCli => {
                let ws = self.book.as_ref().and_then(|b| b.session.workspace.as_deref());
                let folder_only = self.book.as_ref().is_some_and(|b| b.ephemeral);
                let cmd = cli_command(ws, folder_only);
                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
            }
            PaletteAction::OpenPicker => self.choose(cx),
            PaletteAction::ImportExternal => self.open_integrations(cx),
            PaletteAction::Onboarding => self.open_onboarding(),
            PaletteAction::SwitchCategory => self.open_category_switcher(cx),
            PaletteAction::EditCategory => {
                if let Some(b) = &self.book
                    && !b.ephemeral
                {
                    let sid = b.snapshot.manifest.snapshot_id.clone();
                    let title = b.snapshot.manifest.title.clone();
                    self.open_category_editor(sid, title, w, cx);
                }
            }
            PaletteAction::DeletePlan => self.prompt_delete_current(cx),
            PaletteAction::BindWorkspace => self.bind_workspace(cx),
            PaletteAction::BrowseWorkspace(root) => self.open_folder(root, cx),
            PaletteAction::RefreshWorkspace(root) => self.set_workspace(Some(root), cx),
            PaletteAction::Home => self.home(w, cx),
            PaletteAction::InFileFind => {
                if let Some(code) = self.active_code().cloned() {
                    self.open_in_find(&code, w, cx);
                }
            }
            PaletteAction::TreeFilter => {
                self.explorer.finding = true;
                self.search.update(cx, |s, cx| s.focus(w, cx));
            }
            PaletteAction::GlobalSearch => self.show_search(w, cx),
            PaletteAction::ToggleSidebar => self.toggle_sidebar(cx),
            PaletteAction::ToggleZen => self.toggle_zen(cx),
            PaletteAction::ToggleUnread => {
                self.only_unread = !self.only_unread;
                self.explorer.invalidate();
                self.nav = None;
            }
            PaletteAction::ToggleScope => self.toggle_scope(cx),
            PaletteAction::CopyCurrentPath => {
                if let Some(path) = self.current_copy_path() {
                    cx.write_to_clipboard(ClipboardItem::new_string(path));
                }
            }
            PaletteAction::Undo => self.undo(false, cx),
            PaletteAction::SetTheme(dark) => {
                if self.book.is_some() {
                    let font = self.session().font;
                    self.style(font, dark, w, cx);
                }
            }
            PaletteAction::SetFont(size) => {
                if self.book.is_some() {
                    let dark = self.session().dark;
                    self.style(size, dark, w, cx);
                }
            }
            PaletteAction::DisplayDialog => self.dialog(Dialog::Display),
            PaletteAction::Settings => self.dialog(Dialog::Settings(Section::General)),
            PaletteAction::Updates => self.dialog(Dialog::Settings(Section::Updates)),
            PaletteAction::Quit => {
                if self.persist(cx) {
                    cx.quit();
                }
            }
        }
        cx.notify();
    }

    pub(super) fn relaunch(&mut self, cx: &mut Context<Self>) {
        if !self.persist(cx) {
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                self.toast(
                    trf!(
                        "无法定位当前程序 · {e}",
                        "Cannot locate the running app · {e}"
                    ),
                    cx,
                );
                return;
            }
        };
        let args = if let Some(b) = &self.book {
            relaunch_args(
                b.ephemeral,
                b.session.workspace.as_deref(),
                (!b.ephemeral).then_some(b.snapshot.folder.as_path()),
            )
        } else {
            vec![]
        };
        match Command::new(exe).args(args).spawn() {
            Ok(_) => cx.quit(),
            Err(e) => self.toast(trf!("重启失败 · {e}", "Relaunch failed · {e}"), cx),
        }
    }

    pub(super) fn render_palette(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let items = self.palette_items(cx);
        let active = if items.is_empty() {
            0
        } else {
            self.palette_index.min(items.len() - 1)
        };
        row()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .items_start()
            .justify_center()
            .pt(px(72.))
            .bg(color(0x0b1320).opacity(0.42))
            .on_click(cx.listener(|v, _, w, cx| v.close_palette(w, cx)))
            .child(
                col()
                    .id("command-palette")
                    .w(px(560.))
                    .max_h(px(440.))
                    .rounded_xl()
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.line)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                        match e.keystroke.key.as_str() {
                            "down" => {
                                cx.stop_propagation();
                                v.step_palette(1, cx);
                            }
                            "up" => {
                                cx.stop_propagation();
                                v.step_palette(-1, cx);
                            }
                            "escape" => {
                                cx.stop_propagation();
                                v.close_palette(w, cx);
                            }
                            _ => {}
                        }
                    }))
                    .child(
                        div()
                            .flex_none()
                            .p_3()
                            .border_b_1()
                            .border_color(p.line)
                            .on_action(cx.listener(
                                |v, _: &gpui_component::input::Enter, w, cx| {
                                    cx.stop_propagation();
                                    let items = v.palette_items(cx);
                                    if let Some(item) = items.get(v.palette_index.min(items.len().saturating_sub(1))) {
                                        v.run_palette_action(item.action.clone(), w, cx);
                                    }
                                },
                            ))
                            .child(
                                Input::new(&self.palette_field)
                                    .cleanable(true),
                            ),
                    )
                    .child(
                        col()
                            .id("palette-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.palette_scroll)
                            .p_2()
                            .gap_0p5()
                            .when(items.is_empty(), |el| {
                                el.child(
                                    label(
                                        tr("没有匹配的命令", "No matching commands"),
                                        p.weak,
                                        13.,
                                    )
                                    .px_3()
                                    .py_3(),
                                )
                            })
                            .children(items.into_iter().enumerate().map(|(i, item)| {
                                let selected = i == active;
                                let action = item.action.clone();
                                row()
                                    .id(("palette-item", i))
                                    .flex_none()
                                    .h(px(36.))
                                    .px_3()
                                    .gap_3()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(selected, |el| el.bg(p.accent_bg))
                                    .when(!selected, |el| el.hover(move |s| s.bg(p.raised)))
                                    .child(
                                        strong(
                                            item.label,
                                            if selected { p.accent } else { p.text },
                                            13.,
                                        )
                                        .flex_none(),
                                    )
                                    .when(!item.detail.is_empty(), |el| {
                                        el.child(
                                            label(item.detail, p.weak, 12.)
                                                .flex_1()
                                                .min_w_0()
                                                .truncate(),
                                        )
                                    })
                                    .when(item.detail.is_empty(), |el| el.child(spacer()))
                                    .when(!item.shortcut.is_empty(), |el| {
                                        el.child(badge(item.shortcut, p.weak))
                                    })
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.run_palette_action(action.clone(), w, cx);
                                    }))
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{cli_command, relaunch_args};
    use std::path::Path;

    #[test]
    fn cli_command_quotes_spaces_and_single_quotes() {
        let p = Path::new("/tmp/my repo's/app");
        assert_eq!(
            cli_command(Some(p), true),
            "prouse --workspace '/tmp/my repo'\\''s/app'"
        );
        assert_eq!(
            cli_command(Some(p), false),
            "cd '/tmp/my repo'\\''s/app' && prouse"
        );
        assert_eq!(cli_command(None, false), "prouse");
    }

    #[test]
    fn relaunch_args_preserve_active_mode() {
        let ws = Path::new("/tmp/ws");
        let snap = Path::new("/tmp/snap");
        assert_eq!(
            relaunch_args(true, Some(ws), Some(snap)),
            vec![std::ffi::OsString::from("--workspace"), ws.as_os_str().to_owned()]
        );
        assert_eq!(
            relaunch_args(false, Some(ws), Some(snap)),
            vec![snap.as_os_str().to_owned()]
        );
        assert!(relaunch_args(false, None, None).is_empty());
    }
}
