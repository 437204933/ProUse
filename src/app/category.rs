//! Reading plan categories and one-click in-category switching.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub(super) struct CategoryItem {
    pub(super) snapshot_id: String,
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) files: Option<usize>,
    pub(super) target: PathBuf,
    pub(super) draft_path: Option<PathBuf>,
    pub(super) in_store: bool,
    pub(super) current: bool,
}

impl Reader {
    pub(super) fn current_category(&self) -> Option<&str> {
        let id = &self.book.as_ref()?.snapshot.manifest.snapshot_id;
        self.categories.get(id).map(String::as_str)
    }

    pub(super) fn known_categories(&self) -> Vec<String> {
        let set: BTreeSet<String> = self.categories.values().cloned().collect();
        set.into_iter().collect()
    }

    pub(super) fn open_category_editor(
        &mut self,
        snapshot_id: String,
        plan_title: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self
            .categories
            .get(&snapshot_id)
            .cloned()
            .unwrap_or_default();
        let field = cx.new(|cx| {
            InputState::new(w, cx)
                .validate(|text, _| !text.contains(['\n', '\r', '/']))
                .placeholder("例如：资料库、修 Bug")
                .default_value(existing)
        });
        let focus_field = field.clone();
        self.dialog(Dialog::Category {
            snapshot_id,
            plan_title,
            field,
        });
        cx.on_next_frame(w, move |_, w, cx| {
            focus_field.update(cx, |f, cx| f.focus(w, cx))
        });
        cx.notify();
    }

    pub(super) fn apply_category(
        &mut self,
        snapshot_id: &str,
        raw: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let cleaned = raw.map(str::trim).filter(|s| !s.is_empty());
        self.store.set_category(snapshot_id, cleaned)?;
        match self.store.categories() {
            Ok(map) => self.categories = map,
            Err(_) => {
                if let Some(c) = cleaned {
                    self.categories.insert(snapshot_id.to_owned(), c.to_owned());
                } else {
                    self.categories.remove(snapshot_id);
                }
            }
        }
        self.close_dialog();
        cx.notify();
        Ok(())
    }

    pub(super) fn open_category_switcher(&mut self, cx: &mut Context<Self>) {
        let Some(book) = &self.book else {
            return;
        };
        let current_id = book.snapshot.manifest.snapshot_id.clone();
        let Some(category) = self.categories.get(&current_id).cloned() else {
            return;
        };
        let ws = book.session.workspace.clone();
        let store = self.store.clone();
        let recent = self.recent.clone();
        let cats = self.categories.clone();
        let cat_for_job = category.clone();

        let mut initial = Vec::new();
        let mut seen = BTreeSet::new();
        for r in &recent {
            if cats.get(&r.snapshot_id) == Some(&category)
                && let Ok(path) = store.path(&r.snapshot_id)
            {
                seen.insert(r.snapshot_id.clone());
                initial.push(CategoryItem {
                    current: r.snapshot_id == current_id,
                    snapshot_id: r.snapshot_id.clone(),
                    title: r.title.clone(),
                    subtitle: format!(
                        "{} 个文件  ·  {}",
                        r.files,
                        r.snapshot_id.get(2..10).unwrap_or_default()
                    ),
                    files: Some(r.files),
                    target: path,
                    draft_path: None,
                    in_store: true,
                });
            }
        }
        self.dialog(Dialog::CategorySwitch {
            category: category.clone(),
            items: initial,
        });

        if let Some(root) = ws {
            let job = cx
                .background_executor()
                .spawn(async move { workspace::drafts(&root).ok() });
            cx.spawn(async move |v, cx| {
                let Some(found) = job.await else {
                    return;
                };
                let _ = v.update(cx, |v, cx| {
                    let Some(Dialog::CategorySwitch {
                        category: active_cat,
                        items,
                    }) = &mut v.dialog
                    else {
                        return;
                    };
                    if *active_cat != cat_for_job {
                        return;
                    }
                    let mut known: BTreeSet<String> =
                        items.iter().map(|i| i.snapshot_id.clone()).collect();
                    for d in found.entries {
                        if let Some(existing) =
                            items.iter_mut().find(|i| i.snapshot_id == d.snapshot_id)
                        {
                            if existing.draft_path.is_none()
                                && workspace::package_location(&d.path).is_ok()
                            {
                                existing.draft_path = Some(d.path);
                            }
                            continue;
                        }
                        if d.category.as_deref() == Some(cat_for_job.as_str())
                            && known.insert(d.snapshot_id.clone())
                        {
                            items.push(CategoryItem {
                                current: d.snapshot_id == current_id,
                                snapshot_id: d.snapshot_id,
                                title: d.title,
                                subtitle: format!(
                                    "工作区草稿  ·  {}  ·  {}",
                                    d.version,
                                    d.path.file_name().unwrap_or_default().to_string_lossy()
                                ),
                                files: None,
                                target: d.path.clone(),
                                draft_path: Some(d.path),
                                in_store: false,
                            });
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn render_category_editor(
        &self,
        snapshot_id: &str,
        plan_title: &str,
        field: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> (&'static str, Div, Div) {
        let p = self.p;
        let existing = self.categories.get(snapshot_id).cloned();
        let known = self.known_categories();
        let sid_save = snapshot_id.to_owned();
        let sid_clear = snapshot_id.to_owned();
        let field_save = field.clone();
        let field_enter = field.clone();
        let sid_enter = snapshot_id.to_owned();

        let mut body = col()
            .gap_3()
            .child(label(
                format!("方案：{plan_title}"),
                p.weak,
                13.,
            ))
            .child(
                col()
                    .gap_1()
                    .child(strong("归类名称", p.weak, 12.))
                    .child(
                        div()
                            .on_action(cx.listener(
                                move |v, _: &gpui_component::input::Enter, _, cx| {
                                    cx.stop_propagation();
                                    let val = field_enter.read(cx).value().trim().to_string();
                                    if let Err(e) = v.apply_category(
                                        &sid_enter,
                                        (!val.is_empty()).then_some(val.as_str()),
                                        cx,
                                    ) {
                                        v.validation = format!("{e:#}");
                                    }
                                    cx.notify();
                                },
                            ))
                            .child(Input::new(field).cleanable(true)),
                    ),
            );

        if !known.is_empty() {
            let mut chips = row().gap_2().flex_wrap();
            for (idx, cat) in known.into_iter().enumerate() {
                let active = existing.as_deref() == Some(cat.as_str());
                let sid_pick = snapshot_id.to_owned();
                let picked = cat.clone();
                chips = chips.child(self.btn(
                    ("pick-cat", idx),
                    cat,
                    if active { Kind::On } else { Kind::Normal },
                    cx,
                    move |v, _, cx| {
                        if let Err(e) = v.apply_category(&sid_pick, Some(&picked), cx) {
                            v.validation = format!("{e:#}");
                        }
                    },
                ));
            }
            body = body
                .child(strong("已有归类（点击直接归入）", p.weak, 12.))
                .child(chips);
        }

        body = body.child(
            label(
                "提示：$prouse 生成草稿到 .prouse/<归类名>/<草稿名>/ 时也会自动归入对应类别。",
                p.faint,
                12.,
            )
            .line_height(px(19.)),
        );

        let mut foot = row().flex_none().gap_2().justify_end();
        if existing.is_some() {
            foot = foot.child(self.btn(
                "clear-category",
                "移出归类",
                Kind::Quiet,
                cx,
                move |v, _, cx| {
                    if let Err(e) = v.apply_category(&sid_clear, None, cx) {
                        v.validation = format!("{e:#}");
                    }
                },
            ));
        }
        foot = foot
            .child(self.btn("dismiss", "取消", Kind::Normal, cx, |v, _, _| {
                v.close_dialog()
            }))
            .child(self.btn(
                "save-category",
                "保存归类",
                Kind::Primary,
                cx,
                move |v, _, cx| {
                    let val = field_save.read(cx).value().trim().to_string();
                    if let Err(e) = v.apply_category(
                        &sid_save,
                        (!val.is_empty()).then_some(val.as_str()),
                        cx,
                    ) {
                        v.validation = format!("{e:#}");
                    }
                },
            ));
        ("设置方案归类", body, foot)
    }

    pub(super) fn render_category_switcher(
        &self,
        category: &str,
        items: &[CategoryItem],
        cx: &Context<Self>,
    ) -> (&'static str, Div, Div) {
        let p = self.p;
        let mut body = col()
            .gap_2()
            .child(
                row()
                    .gap_2()
                    .child(badge(category.to_owned(), p.accent))
                    .child(label(
                        format!("共 {} 份方案，点击即可直接切换阅读", items.len()),
                        p.weak,
                        13.,
                    )),
            );

        for (i, item) in items.iter().enumerate() {
            let target = item.target.clone();
            let current = item.current;
            let delete_item = item.clone();
            body = body.child(
                row()
                    .w(px(526.))
                    .flex_none()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if current { p.accent } else { p.line })
                    .bg(if current { p.accent_bg } else { p.panel })
                    .when(!current, |el| el.hover(move |s| s.bg(p.raised)))
                    .child(
                        col()
                            .id(("cat-plan", i))
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .when(!current, |el| {
                                el.cursor_pointer()
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.import(target.clone(), cx)
                                    }))
                            })
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        strong(
                                            item.title.clone(),
                                            if current { p.accent } else { p.text },
                                            14.,
                                        )
                                        .min_w_0()
                                        .truncate(),
                                    )
                                    .when(current, |el| el.child(badge("当前", p.good))),
                            )
                            .child(label(item.subtitle.clone(), p.weak, 12.).truncate()),
                    )
                    .child(self.btn(
                        ("cat-delete", i),
                        tr("删除", "Delete"),
                        Kind::Quiet,
                        cx,
                        move |v, _, cx| {
                            if delete_item.in_store {
                                v.prompt_delete_snapshot(
                                    delete_item.snapshot_id.clone(),
                                    delete_item.title.clone(),
                                    delete_item.files,
                                    delete_item.draft_path.clone(),
                                    false,
                                    cx,
                                );
                            } else if let Some(path) = delete_item.draft_path.clone() {
                                v.dialog(Dialog::Forget(dialog::ForgetTarget {
                                    snapshot_id: None,
                                    title: delete_item.title.clone(),
                                    files: None,
                                    draft_path: Some(path),
                                    remove_draft: true,
                                }));
                                cx.notify();
                            }
                        },
                    )),
            );
        }

        let current_meta = self.book.as_ref().map(|b| {
            (
                b.snapshot.manifest.snapshot_id.clone(),
                b.snapshot.manifest.title.clone(),
            )
        });
        let mut foot = row().flex_none().gap_2().justify_end();
        if let Some((sid, title)) = current_meta {
            foot = foot.child(self.btn(
                "edit-current-cat",
                "修改归类…",
                Kind::Normal,
                cx,
                move |v, w, cx| v.open_category_editor(sid.clone(), title.clone(), w, cx),
            ));
        }
        foot = foot.child(self.btn("dismiss", "关闭", Kind::Quiet, cx, |v, _, _| {
            v.close_dialog()
        }));
        ("同类方案切换", body, foot)
    }
}
