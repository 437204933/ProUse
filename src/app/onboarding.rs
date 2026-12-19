//! Bilingual first-run onboarding guide and Orca / Herdr workspace importer UI.
use super::*;
use prouse::integrations::{self, ExternalWorkspace, SourceApp};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lang {
    Zh,
    En,
}

pub(super) const INSTALL_PROMPT_ZH: &str = "请帮我安装 ProUse 和对应的 Agent 技能（仓库：https://github.com/437204933/ProUse）。\n1. 查看最新 GitHub Release，下载适用于 Apple Silicon 的 ProUse.app（放入 /Applications）和 prouse 命令（放入 ~/.local/bin/prouse 并 chmod +x）；若无法下载，则在本地克隆仓库并按 README 构建。\n2. 将仓库中的 skills/prouse 目录安装到我的 Agent Skills 目录，完成后验证 `which prouse` 并告诉我如何使用 `$prouse`。";

pub(super) const INSTALL_PROMPT_EN: &str = "Please install ProUse and its Agent skill from https://github.com/437204933/ProUse.\n1. From the latest GitHub Release, download ProUse.app (move to /Applications) and the `prouse` CLI (put in ~/.local/bin/prouse and run chmod +x). If downloads are unavailable, clone the repo and build from source following README.en.md.\n2. Install `skills/prouse` into my Agent skills directory. Verify `which prouse` and tell me how to run `$prouse`.";

pub(super) const USE_PROMPT_ZH: &str =
    "$prouse 把这次改动按功能整理成少量阅读点，每项写一句话，细节放进检查点。在当前项目的 .prouse/ 生成草稿并打开预览。";

pub(super) const USE_PROMPT_EN: &str =
    "$prouse Organize this change into a few feature groups with a one-line summary each and detailed checkpoints. Save a draft under .prouse/ in this workspace and open the preview.";

fn prompt_card(
    id: &'static str,
    copy_label: &'static str,
    copied_msg: &'static str,
    text: &'static str,
    reader: &Reader,
    cx: &Context<Reader>,
) -> Div {
    let p = reader.p;
    col()
        .gap_2()
        .p_3()
        .rounded_lg()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .child(
            label(text, p.text, 12.5)
                .font_family("Menlo")
                .line_height(px(20.)),
        )
        .child(
            row().justify_end().child(reader.btn(
                id,
                copy_label,
                Kind::Primary,
                cx,
                move |v, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    v.toast(copied_msg, cx);
                },
            )),
        )
}

fn shortcut_row(key: &'static str, desc: &'static str, p: Palette) -> Div {
    row()
        .py_1()
        .gap_3()
        .child(
            row()
                .w(px(148.))
                .flex_none()
                .child(
                    label(key, p.accent, 12.)
                        .font_family("Menlo")
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(p.accent_bg),
                ),
        )
        .child(label(desc, p.text, 13.).flex_1())
}

impl Reader {
    pub(super) fn open_onboarding(&mut self, lang: Lang) {
        self.dialog(Dialog::Onboarding { step: 0, lang });
    }

    pub(super) fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        let _ = self.store.mark_onboarded();
        self.close_dialog();
        cx.notify();
    }

    pub(super) fn open_integrations(&mut self, cx: &mut Context<Self>) {
        self.dialog(Dialog::Integrations {
            source: None,
            items: vec![],
            notes: vec![],
            loading: true,
        });
        let job = cx
            .background_executor()
            .spawn(async move { integrations::discover_all() });
        cx.spawn(async move |v, cx| {
            let result = job.await;
            let _ = v.update(cx, |v, cx| {
                if let Some(Dialog::Integrations {
                    items,
                    notes,
                    loading,
                    ..
                }) = &mut v.dialog
                {
                    *loading = false;
                    *items = result.workspaces;
                    *notes = result.notes;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_onboarding(
        &self,
        step: u8,
        lang: Lang,
        cx: &Context<Self>,
    ) -> (&'static str, Div, Div) {
        let p = self.p;
        let zh = lang == Lang::Zh;
        let title = match (zh, step) {
            (true, 0) => "欢迎使用 ProUse  ·  1 / 3 安装与准备",
            (true, 1) => "欢迎使用 ProUse  ·  2 / 3 打开项目或草稿",
            (true, _) => "欢迎使用 ProUse  ·  3 / 3 高效阅读快捷键",
            (false, 0) => "Welcome to ProUse  ·  1 / 3 Install & Setup",
            (false, 1) => "Welcome to ProUse  ·  2 / 3 Open Workspace or Draft",
            (false, _) => "Welcome to ProUse  ·  3 / 3 Shortcuts & Tips",
        };
        let mut body = col().gap_3().child(
            row()
                .justify_between()
                .child(
                    label(
                        if zh {
                            "可随时从首页、「更多」或 ⌘⇧P 重新打开新手引导。"
                        } else {
                            "Reopen anytime from Home, More (•••), or ⌘⇧P."
                        },
                        p.weak,
                        12.5,
                    )
                    .flex_1(),
                )
                .child(
                    row()
                        .gap_1()
                        .child(self.btn(
                            "onboard-lang-zh",
                            "中文",
                            if zh { Kind::On } else { Kind::Quiet },
                            cx,
                            move |v, _, _| {
                                if let Some(Dialog::Onboarding { lang, .. }) = &mut v.dialog {
                                    *lang = Lang::Zh;
                                }
                            },
                        ))
                        .child(self.btn(
                            "onboard-lang-en",
                            "EN",
                            if !zh { Kind::On } else { Kind::Quiet },
                            cx,
                            move |v, _, _| {
                                if let Some(Dialog::Onboarding { lang, .. }) = &mut v.dialog {
                                    *lang = Lang::En;
                                }
                            },
                        )),
                ),
        );

        match step {
            0 => {
                body = body
                    .child(
                        label(
                            if zh {
                                "把下面这段话直接发给你的 Coding Agent（Codex / Claude Code / Gemini CLI 等），即可帮你完成 ProUse 应用、prouse 命令和 $prouse 技能安装。"
                            } else {
                                "Paste this prompt into your Coding Agent (Codex, Claude Code, Gemini CLI, etc.) to install ProUse.app, the prouse CLI, and the $prouse skill."
                            },
                            p.text,
                            13.5,
                        )
                        .line_height(px(21.)),
                    )
                    .child(prompt_card(
                        "onboard-copy-install",
                        if zh { "复制安装 Prompt" } else { "Copy Install Prompt" },
                        if zh { "已复制安装 Prompt" } else { "Install prompt copied" },
                        if zh { INSTALL_PROMPT_ZH } else { INSTALL_PROMPT_EN },
                        self,
                        cx,
                    ))
                    .child(
                        label(
                            if zh {
                                "提示：若只是先体验界面，可直接点下方「试读示例」，无需安装或联网。"
                            } else {
                                "Tip: Click \"Try Example\" below to explore right away with zero setup."
                            },
                            p.weak,
                            12.5,
                        ),
                    );
            }
            1 => {
                body = body
                    .child(
                        label(
                            if zh {
                                "在项目对话中发给 Agent 生成 .prouse/ 轻量草稿："
                            } else {
                                "Send this to your Agent inside a repository to generate a lightweight .prouse/ draft:"
                            },
                            p.text,
                            13.5,
                        ),
                    )
                    .child(prompt_card(
                        "onboard-copy-use",
                        if zh { "复制使用 Prompt" } else { "Copy Usage Prompt" },
                        if zh { "已复制使用 Prompt" } else { "Usage prompt copied" },
                        if zh { USE_PROMPT_ZH } else { USE_PROMPT_EN },
                        self,
                        cx,
                    ))
                    .child(
                        col()
                            .gap_2()
                            .p_3()
                            .rounded_lg()
                            .bg(p.panel)
                            .border_1()
                            .border_color(p.line)
                            .child(strong(
                                if zh { "也可以直接打开本地文件夹" } else { "Or open a local folder directly" },
                                p.text,
                                13.,
                            ))
                            .child(
                                label(
                                    if zh {
                                        "• 按 ⌘O 打开项目目录（或终端运行 prouse --workspace .）\n• 直接从本机的 Orca / Herdr 工作区导入"
                                    } else {
                                        "• Press ⌘O to open a folder (or run prouse --workspace . in Terminal)\n• Import workspaces directly from Orca or Herdr"
                                    },
                                    p.weak,
                                    12.5,
                                )
                                .line_height(px(20.)),
                            )
                            .child(row().child(self.btn(
                                "onboard-import-ext",
                                if zh { "从 Orca / Herdr 导入…" } else { "Import from Orca / Herdr…" },
                                Kind::Normal,
                                cx,
                                |v, _, cx| {
                                    let _ = v.store.mark_onboarded();
                                    v.open_integrations(cx);
                                },
                            ))),
                    );
            }
            _ => {
                let rows: &[(&str, &str)] = if zh {
                    &[
                        ("单击 / 双击", "选中变量并高亮同名出现（不误跳）"),
                        ("⌘ 悬停 / 点击", "原位预览或跳转到定义（支持 TS / Monorepo）"),
                        ("⌘F / ⌘⇧F", "文件内查找 / 全局工作区代码搜索"),
                        ("⌘B / ⌘⇧↩", "收起左侧功能点 / 进入禅模式全屏 Diff"),
                        ("⌘⇧P", "命令面板：重开应用、终端启动、导入工作区"),
                        ("目录自动折叠", "文件夹内全部文件标为已读后自动收起"),
                    ]
                } else {
                    &[
                        ("Click / Dbl-click", "Select word and highlight matching occurrences"),
                        ("⌘ Hover / Click", "Peek or jump to definition (TS / Monorepo aware)"),
                        ("⌘F / ⌘⇧F", "Find in current file / Global workspace search"),
                        ("⌘B / ⌘⇧↩", "Toggle feature sidebar / Zen fullscreen diff"),
                        ("⌘⇧P", "Command palette: relaunch, Terminal, import"),
                        ("Auto-collapse", "Folders collapse when all tracked files are read"),
                    ]
                };
                let mut list = col()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.line);
                for (k, desc) in rows {
                    list = list.child(shortcut_row(k, desc, p));
                }
                body = body.child(list);
            }
        }

        let foot = row()
            .flex_none()
            .gap_2()
            .justify_between()
            .child(
                row()
                    .gap_2()
                    .child(self.btn(
                        "onboard-skip",
                        if zh { "跳过" } else { "Skip" },
                        Kind::Quiet,
                        cx,
                        |v, _, cx| v.finish_onboarding(cx),
                    ))
                    .child(self.btn(
                        "onboard-example",
                        if zh { "试读示例" } else { "Try Example" },
                        Kind::Normal,
                        cx,
                        |v, _, cx| {
                            let _ = v.store.mark_onboarded();
                            v.close_dialog();
                            v.example(cx);
                        },
                    )),
            )
            .child(
                row()
                    .gap_2()
                    .when(step > 0, |el| {
                        el.child(self.btn(
                            "onboard-prev",
                            if zh { "上一步" } else { "Back" },
                            Kind::Normal,
                            cx,
                            move |v, _, _| {
                                if let Some(Dialog::Onboarding { step, .. }) = &mut v.dialog {
                                    *step = step.saturating_sub(1);
                                }
                            },
                        ))
                    })
                    .child(if step < 2 {
                        self.btn(
                            "onboard-next",
                            if zh { "下一步" } else { "Next" },
                            Kind::Primary,
                            cx,
                            move |v, _, _| {
                                if let Some(Dialog::Onboarding { step, .. }) = &mut v.dialog {
                                    *step = (*step + 1).min(2);
                                }
                            },
                        )
                    } else {
                        self.btn(
                            "onboard-done",
                            if zh { "开始使用" } else { "Get Started" },
                            Kind::Primary,
                            cx,
                            |v, _, cx| v.finish_onboarding(cx),
                        )
                    }),
            );
        (title, body, foot)
    }

    pub(super) fn render_integrations(
        &self,
        source: Option<SourceApp>,
        items: &[ExternalWorkspace],
        notes: &[String],
        loading: bool,
        cx: &Context<Self>,
    ) -> (&'static str, Div, Div) {
        let p = self.p;
        let filtered: Vec<&ExternalWorkspace> = items
            .iter()
            .filter(|w| source.is_none_or(|s| w.source == s))
            .collect();
        let orca_count = items.iter().filter(|w| w.source == SourceApp::Orca).count();
        let herdr_count = items.iter().filter(|w| w.source == SourceApp::Herdr).count();
        let mut body = col()
            .gap_3()
            .child(
                label(
                    "只读扫描本机 Orca 仓库/Worktree 与 Herdr 最近工作区/活跃终端，不会改动原软件数据。",
                    p.weak,
                    12.5,
                ),
            )
            .child(
                row()
                    .gap_2()
                    .child(self.btn(
                        "int-all",
                        format!("全部 ({})", items.len()),
                        if source.is_none() { Kind::On } else { Kind::Quiet },
                        cx,
                        |v, _, _| {
                            if let Some(Dialog::Integrations { source, .. }) = &mut v.dialog {
                                *source = None;
                            }
                        },
                    ))
                    .child(self.btn(
                        "int-orca",
                        format!("Orca ({orca_count})"),
                        if source == Some(SourceApp::Orca) {
                            Kind::On
                        } else {
                            Kind::Quiet
                        },
                        cx,
                        |v, _, _| {
                            if let Some(Dialog::Integrations { source, .. }) = &mut v.dialog {
                                *source = Some(SourceApp::Orca);
                            }
                        },
                    ))
                    .child(self.btn(
                        "int-herdr",
                        format!("Herdr ({herdr_count})"),
                        if source == Some(SourceApp::Herdr) {
                            Kind::On
                        } else {
                            Kind::Quiet
                        },
                        cx,
                        |v, _, _| {
                            if let Some(Dialog::Integrations { source, .. }) = &mut v.dialog {
                                *source = Some(SourceApp::Herdr);
                            }
                        },
                    )),
            );

        if loading {
            body = body.child(
                row()
                    .py_6()
                    .justify_center()
                    .child(label("正在扫描 Orca 与 Herdr 工作区…", p.weak, 13.5)),
            );
        } else if filtered.is_empty() {
            body = body.child(
                col()
                    .py_4()
                    .gap_2()
                    .child(strong("未找到可导入的本地工作区", p.text, 14.))
                    .child(label(
                        "请确认 Orca 或 Herdr 已安装并打开过本地项目，也可以直接使用 ⌘O 选择目录。",
                        p.weak,
                        13.,
                    )),
            );
        } else {
            for (i, item) in filtered.into_iter().enumerate() {
                let path = item.path.clone();
                let open_path = item.path.clone();
                let has_drafts = item.has_drafts;
                let source_label = item.source.label();
                let subtitle = format!(
                    "{source_label}  ·  {}  ·  {}",
                    item.detail,
                    item.path.display()
                );
                body = body.child(
                    row()
                        .id(("int-row", i))
                        .w(px(526.))
                        .flex_none()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.line)
                        .bg(p.panel)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.raised))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if has_drafts {
                                v.import(path.clone(), cx);
                            } else {
                                v.open_folder(path.clone(), cx);
                            }
                        }))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    row()
                                        .gap_2()
                                        .child(
                                            strong(item.name.clone(), p.text, 14.)
                                                .min_w_0()
                                                .truncate(),
                                        )
                                        .when(has_drafts, |el| {
                                            el.child(badge("含草稿", p.good))
                                        }),
                                )
                                .child(label(subtitle, p.weak, 11.5).truncate()),
                        )
                        .child(self.btn(
                            ("int-open", i),
                            if has_drafts { "打开草稿" } else { "浏览" },
                            if has_drafts { Kind::Primary } else { Kind::Normal },
                            cx,
                            move |v, _, cx| {
                                if has_drafts {
                                    v.import(open_path.clone(), cx);
                                } else {
                                    v.open_folder(open_path.clone(), cx);
                                }
                            },
                        )),
                );
            }
        }
        for note in notes {
            body = body.child(label(format!("提示：{note}"), p.weak, 12.));
        }

        let foot = row()
            .flex_none()
            .gap_2()
            .justify_end()
            .child(self.btn("int-refresh", "重新扫描", Kind::Normal, cx, |v, _, cx| {
                v.open_integrations(cx);
            }))
            .child(self.btn("int-browse", "选择其他文件夹…", Kind::Normal, cx, |v, _, cx| {
                v.close_dialog();
                v.choose(cx);
            }))
            .child(self.btn("dismiss", "关闭", Kind::Quiet, cx, |v, _, _| {
                v.close_dialog();
            }));
        ("从 Orca / Herdr 导入工作区", body, foot)
    }
}
