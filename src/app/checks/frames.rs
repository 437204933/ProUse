use super::*;

impl Ui {
    fn capture(&self, name: &str) {
        self.draw();
        let dir = PathBuf::from(".build/frames").join(
            if std::env::var_os("READER_TEST_NARROW").is_some() {
                "compact"
            } else {
                "standard"
            },
        );
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{name}.png"));
        self.frame(|w, _| w.qa_frame(file));
        println!("frame {name}");
    }
    fn click(&self, x: f32, y: f32) {
        let position = point(px(x), px(y));
        let button = MouseButton::Left;
        let modifiers = Modifiers::default();
        for event in [
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers,
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button,
                click_count: 1,
                modifiers,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button,
                click_count: 1,
                modifiers,
            }),
        ] {
            self.frame(|w, cx| w.qa_input(event, cx));
            self.draw();
        }
    }
}
pub(super) async fn exercise(ui: &Ui) {
    if std::env::var_os("PROUSE_WORKSPACE_ONLY").is_some() {
        ui.workspace_clicks().await;
        return;
    }
    ui.capture("home");
    // Exercise bilingual onboarding guide and persisted first-run marker.
    ui.read(|v, _| assert!(!v.store.is_onboarded()));
    ui.tap("onboarding");
    ui.capture("onboarding-zh");
    ui.tap("onboard-lang-en");
    ui.capture("onboarding-en");
    ui.tap("onboard-next");
    ui.tap("onboard-next");
    ui.capture("onboarding-keys");
    ui.tap("onboard-done");
    ui.read(|v, _| assert!(v.dialog.is_none() && v.store.is_onboarded()));
    // The guide's language switch is the app language: it is saved, and
    // Settings can change it back from the home screen without a draft.
    ui.read(|v, _| assert!(i18n::lang() == Lang::En && v.store.language() == Some(Lang::En)));
    ui.capture("home-en");
    ui.tap("settings");
    ui.capture("settings-en");
    ui.tap(("lang", 0usize));
    ui.read(|v, _| assert!(i18n::lang() == Lang::Zh && v.store.language() == Some(Lang::Zh)));
    ui.capture("settings");
    ui.tap(("settings-section", 2usize));
    ui.capture("settings-keys");
    // Opening Updates must not reach the network: only the button starts a check.
    ui.tap(("settings-section", 3usize));
    ui.read(|v, _| assert!(matches!(v.upgrade, Upgrade::Idle)));
    ui.capture("settings-updates");
    ui.act(|v, _, _| {
        v.upgrade = Upgrade::Found(update::Release {
            version: "9.9.9".into(),
            asset: Some(String::new()),
        })
    });
    ui.capture("settings-update-found");
    ui.act(|v, _, _| v.upgrade = Upgrade::Ready);
    ui.capture("settings-update-ready");
    ui.act(|v, _, _| v.upgrade = Upgrade::Idle);
    ui.key("escape");
    ui.read(|v, _| assert!(v.dialog.is_none()));
    // Render integrations dialog with synthetic Orca/Herdr rows (no real host scan).
    ui.act(|v, _, _| {
        v.dialog(Dialog::Integrations {
            source: None,
            items: vec![
                prouse::integrations::ExternalWorkspace {
                    source: prouse::integrations::SourceApp::Orca,
                    name: "demo-shop".into(),
                    path: PathBuf::from("/tmp/demo-shop"),
                    detail: "主工作树 · main".into(),
                    has_drafts: true,
                },
                prouse::integrations::ExternalWorkspace {
                    source: prouse::integrations::SourceApp::Herdr,
                    name: "search-api".into(),
                    path: PathBuf::from("/tmp/search-api"),
                    detail: "活跃终端目录".into(),
                    has_drafts: false,
                },
            ],
            notes: vec![],
            loading: false,
        });
    });
    ui.capture("integrations");
    ui.tap("int-orca");
    ui.tap("int-herdr");
    ui.tap("int-all");
    ui.tap("dismiss");
    ui.read(|v, _| assert!(v.dialog.is_none()));
    ui.tap("example");
    ui.until(|v| v.opening.is_none()).await;
    ui.read(|v, _| {
        assert!(v.failure.is_empty());
        assert_eq!(v.session().mode, Mode::Draft);
        assert_eq!(v.snap().sorted.len(), 3);
    });
    ui.capture("draft");
    // The new welcome page must reopen the same editable draft with no reads.
    let first = ui.read(|v, _| v.snap().manifest.snapshot_id.clone());
    ui.tap("library");
    ui.read(|v, _| assert!(v.book.is_none() && v.recent[0].snapshot_id == first));
    ui.capture("recent");
    ui.tap(("recent", 0usize));
    ui.until(|v| v.opening.is_none()).await;
    ui.read(|v, _| {
        assert_eq!(v.snap().manifest.snapshot_id, first);
        assert_eq!(v.session().mode, Mode::Draft);
        assert!(v.session().confirmed.is_none() && v.session().read_file_ids.is_empty());
    });
    if let Ok(sequence) = std::env::var("READER_TEST_CLICKS") {
        for (index, item) in sequence.split_whitespace().enumerate() {
            if let Some((x, y)) = item.split_once(',') {
                ui.click(x.parse().unwrap(), y.parse().unwrap());
            } else {
                ui.key(item);
            }
            ui.until(|v| !matches!(v.pane, Pane::Loading)).await;
            ui.capture(&format!("step{index}"));
        }
        return;
    }

    // An incomparable or older plan can be inspected, but never applied.
    let original = ui.read(|r, _| r.session().draft.clone());
    let mut earlier = original.clone();
    earlier.modules[0].title = "旧版名称".into();
    ui.act(|v, _, _| v.state().receive(earlier));
    ui.draw();
    ui.tap("candidate");
    ui.capture("stale");
    ui.tap("decline");
    ui.read(|v, _| {
        assert!(v.session().candidate.is_none());
        assert_eq!(v.session().draft, original);
    });
    let mut next = original.clone();
    next.parent_revision = Some(next.revision);
    next.revision += 1;
    next.modules[0].reason = "仅用于比较本机补充结果。".into();
    ui.act(|v, _, _| v.state().receive(next.clone()));
    ui.draw();
    ui.tap("candidate");
    ui.capture("candidate");
    ui.tap("proceed");
    ui.read(|v, _| {
        assert_eq!(v.session().draft.modules, next.modules);
        assert!(v.session().confirmed.is_none());
    });
    ui.menu("undo");
    ui.read(|v, _| assert_eq!(v.session().draft, original));
    ui.tap("editor");
    ui.draft_clicks();
    ui.reading_clicks().await;
    ui.act(|v, w, cx| v.style(18, Some(true), w, cx));
    let t = ui.get("timer.ts");
    ui.file("m-retry", &t, Some((1, 62))).await;
    ui.capture("dark");
    // English must reach the reading view, and Settings keeps the per-review
    // appearance controls that moved out of the More dialog.
    ui.act(|v, w, cx| v.set_lang(Lang::En, w, cx));
    ui.capture("reading-en");
    ui.act(|v, _, _| v.dialog(Dialog::Settings(Section::Look)));
    ui.capture("settings-reading-en");
    ui.tap(("theme", 1usize));
    ui.read(|v, _| assert_eq!(v.session().dark, Some(false)));
    ui.tap(("theme", 2usize));
    ui.tap(("settings-section", 0usize));
    ui.tap(("lang", 0usize));
    ui.read(|v, _| assert!(i18n::lang() == Lang::Zh && v.session().dark == Some(true)));
    ui.key("escape");
    ui.read(|v, _| assert!(v.dialog.is_none()));
    // Overview minimap must sit to the right of code and scrub on click.
    let map = ui.frame(|w, _| {
        w.qa_rect(&"diff-minimap".into())
            .expect("missing diff-minimap")
    });
    let before_top = ui.code(|c| c.top());
    ui.click(f32::from(map.center().x), f32::from(map.top()) + 8.);
    ui.draw();
    let after_top = ui.code(|c| c.top());
    assert!(
        after_top < before_top,
        "minimap click should scroll up: {before_top} -> {after_top}"
    );
    ui.click(f32::from(map.center().x), f32::from(map.bottom()) - 8.);
    ui.draw();
    assert!(ui.code(|c| c.top()) > after_top);
    ui.file("m-retry", &t, Some((1, 62))).await;
    ui.act(|v, w, cx| v.style(14, Some(false), w, cx));
    ui.capture("light");
    ui.tap("collapse-left");
    ui.read(|v, _| assert!(v.session().hidden));
    ui.capture("hidden");
    ui.key("cmd-b");
    ui.read(|v, _| assert!(!v.session().hidden));
    ui.key("cmd-shift-enter");
    ui.read(|v, _| assert!(v.zen && v.sidebar_width(1366.) == 0. && v.explorer_width(1366.) == 0.));
    ui.capture("zen");
    // Esc exits zen mode without closing the current diff file.
    ui.key("escape");
    ui.read(|v, _| assert!(!v.zen && v.selection.file.is_some()));
    ui.tap("toggle-zen");
    ui.read(|v, _| assert!(v.zen));
    ui.tap("exit-zen");
    ui.read(|v, _| assert!(!v.zen && v.selection.file.is_some()));
    ui.tap("overview");
    ui.overview();
    ui.tree_action("mark-all");
    ui.capture("batch");
    ui.key("escape");
    ui.tap("all-files");
    ui.capture("flat");
    ui.overview();
    ui.import(".build/packages/edge").await;
    ui.read(|v, _| assert_eq!(v.scope().documents, 1));
    ui.toggle_scope();
    ui.confirm();
    ui.file("m-edge", &ui.get("icon.bin"), None).await;
    ui.capture("binary");
    ui.file("m-edge", &ui.get("two/name.ts"), Some((0, 2)))
        .await;
    ui.capture("deleted");
    ui.file("m-edge", &ui.get("new/place.md"), None).await;
    ui.capture("rename");
    ui.file("m-edge", &ui.get("中文/名字.ts"), None).await;
    ui.capture("unicode");
    ui.file("m-edge", &ui.get("many/long.ts"), None).await;
    ui.key("cmd-right");
    ui.capture("long");
    ui.import(".build/packages/flat").await;
    ui.read(|v, _| {
        assert_eq!(v.session().mode, Mode::Draft);
        assert!(v.session().draft.prefer_flat && v.session().draft.modules.is_empty());
        assert!(v.session().confirmed.is_none());
    });
    ui.capture("prefer-flat");
    ui.tap("flat");
    ui.read(|v, _| assert_eq!(v.session().mode, Mode::Flat));
    ui.overview();
    ui.scope_clicks().await;
    ui.workspace_clicks().await;
    println!("native click sequence complete");
}

impl Ui {
    fn toggle_scope(&self) {
        self.act(|v, _, _| v.dialog(Dialog::Settings(Section::General)));
        self.draw();
        self.capture("settings-scope");
        self.tap("features-only");
        self.tap("dismiss");
        self.read(|v, _| assert!(v.dialog.is_none(), "dismiss did not close Settings!"));
    }
    fn tap(&self, id: impl Into<ElementId>) {
        let id = id.into();
        let p = self.frame(|w, _| {
            w.qa_rect(&id)
                .unwrap_or_else(|| panic!("missing button {id:?}"))
                .center()
        });
        println!("click {id:?} at {p:?}");
        self.click(f32::from(p.x), f32::from(p.y));
        self.read(|v, _| {
            assert!(
                v.validation.is_empty() && v.save_error.is_empty(),
                "input validation failed {}",
                v.validation
            )
        });
    }
    fn menu(&self, name: &'static str) {
        self.tap("more");
        self.tap(name);
    }
    fn tree_action(&self, name: &'static str) {
        self.tap(("tree-action", 3usize));
        self.tap(name);
    }
    fn fill_title(&self, title: &str) {
        self.act(|v, w, cx| {
            let Some(Dialog::Form { fields, .. }) = &v.dialog else {
                panic!("form missing")
            };
            fields[0].update(cx, |s, cx| s.set_value(title.to_owned(), w, cx));
        });
        self.draw();
        self.tap(("importance", 1usize));
        self.tap("proceed");
    }
    fn coverage(&self, groups: usize, refs: usize, shared: usize, missing: usize) {
        self.read(|v, _| {
            let s = v.session();
            let c = s.draft.coverage(v.snap());
            assert_eq!(
                (
                    s.draft.modules.len(),
                    c.references,
                    c.shared,
                    c.missing.len()
                ),
                (groups, refs, shared, missing)
            );
            assert_eq!(s.mode, Mode::Draft);
            assert!(matches!(v.pane, Pane::Overview));
        });
    }
    async fn scope_clicks(&self) {
        self.import(".build/packages/scope").await;
        let test = self.get("src/validate.spec.ts");
        let timer = self.get("timer.ts");
        let original = self.read(|v, _| {
            let s = v.session();
            assert_eq!(s.key(), "m-input"); // The first module contains only tests/docs.
            let c = s.draft.coverage_in(v.snap(), v.scope());
            assert_eq!(
                (c.owners.len(), c.references, c.shared, c.missing.len()),
                (3, 4, 1, 0)
            );
            assert_eq!((v.scope().tests, v.scope().documents), (2, 2));
            s.draft.clone()
        });
        self.capture("scope-draft");
        self.tap("editor");
        self.tap("edit-all");
        self.tap(("group", 0usize));
        self.tap(("item", 0usize));
        self.tap(("pick-group", 0usize));
        self.read(|v, _| assert!(!v.chosen.is_empty() && !v.merge_groups.is_empty()));
        self.toggle_scope();
        self.read(|v, _| {
            assert!(v.chosen.is_empty() && v.merge_groups.is_empty());
            assert_eq!(v.session().key(), "m-input");
            assert_eq!(v.session().draft, original);
        });
        self.toggle_scope();
        self.read(|v, _| assert_eq!(v.session().key(), "m-checks"));
        self.toggle_scope();
        self.tap("confirm");
        self.overview();
        self.read(|v, _| assert_eq!(v.session().confirmed.as_ref(), Some(&original)));
        self.capture("scope-overview");
        self.act(|v, w, cx| v.style(14, Some(false), w, cx));
        self.capture("overview-daylight");
        // An excluded checkpoint precedes the first visible one in the original.
        self.tap(("check", 1usize));
        self.until(|v| !matches!(v.pane, Pane::Loading)).await;
        self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
        self.capture("diff-daylight");
        self.act(|v, w, cx| v.style(14, Some(true), w, cx));
        self.capture("diff-inkwell");
        self.act(|v, w, cx| v.style(14, None, w, cx));
        self.read(|v, _| assert!(v.session().read_file_ids.is_empty()));
        self.tap("overview");
        self.act(|v, w, cx| {
            v.search
                .update(cx, |field, cx| field.set_value(".spec", w, cx))
        });
        self.until(|v| v.query == ".spec").await;
        self.key("down");
        self.key("enter");
        self.overview();
        self.read(|v, _| assert!(v.nav.is_none()));
        self.key("cmd-f");
        self.tap(("tree-action", 0usize));
        self.tap(("mark-group", 0usize));
        self.read(|v, _| {
            assert!(
                matches!(&v.dialog, Some(Dialog::Mark(ids)) if ids.len()==2 && !ids.contains(&test))
            );
        });
        self.key("escape");
        self.key("down");
        self.key("down");
        self.key("enter");
        self.until(|v| !matches!(v.pane, Pane::Loading)).await;
        let source = self.get("validate.ts");
        self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&source)));
        self.tap("overview");
        self.tap(("feature", 1usize));
        self.capture("scope-no-hints");
        self.tap(("feature", 0usize));
        self.tap("all-files");
        self.tree_action("unread");
        self.key("down");
        self.key("space");
        self.key("space");
        self.read(|v, _| {
            assert_eq!(v.session().read_file_ids.len(), 1);
            assert!(v.nav.is_none());
        });
        self.key("cmd-z");
        self.tree_action("unread");
        self.tree_action("toggle-left");
        self.key("down");
        self.key("enter");
        self.until(|v| !matches!(v.pane, Pane::Loading)).await;
        self.read(|v, _| {
            assert!(v.selection.file.is_some() && v.session().read_file_ids.is_empty())
        });
        self.tree_action("toggle-left");
        self.tap(("feature", 0usize));
        self.tree_action("mark-all");
        self.read(|v, _| {
            assert!(
                matches!(&v.dialog,Some(Dialog::Mark(ids)) if ids.len()==2 && !ids.contains(&test))
            )
        });
        self.capture("scope-batch");
        self.tap("proceed");
        self.read(|v, _| {
            assert_eq!(
                v.scope()
                    .progress(&v.snap().sorted, &v.session().read_file_ids),
                (2, 3)
            )
        });
        self.tap("all-files");
        self.tree_action("unread");
        self.tree_action("mark-all");
        self.read(|v, _| {
            assert!(
                matches!(&v.dialog,Some(Dialog::Mark(ids)) if ids.len()==3 && !ids.contains(&test))
            )
        });
        self.tap("proceed");
        self.read(|v, _| {
            assert_eq!(v.session().read_file_ids.len(), 3);
            assert!(!v.session().read_file_ids.contains(&test));
        });
        self.key("cmd-z");
        self.tree_action("unread");
        self.capture("scope-flat");
        self.file(FLAT, &timer, None).await;
        self.key("end");
        let end = self.code(|c| c.top());
        self.toggle_scope();
        assert_eq!(self.code(|c| c.top()), end);
        self.file(FLAT, &test, None).await;
        self.tap("read");
        self.toggle_scope();
        self.overview();
        self.menu("undo");
        // The toolbar action is disabled for an operation outside the active scope.
        self.read(|v, _| {
            assert!(matches!(v.dialog, Some(Dialog::Display)));
            assert!(v.session().can_undo() && !v.session().can_undo_in(v.scope()));
            assert!(v.session().read_file_ids.contains(&test));
        });
        self.key("escape");
        self.key("cmd-z"); // The accelerator also rejects it and explains why.
        self.read(|v, _| assert!(v.message.contains("隐藏文件")));
        self.read(|v, _| {
            assert!(v.session().read_file_ids.contains(&test));
            assert_eq!(
                v.scope()
                    .progress(&v.snap().sorted, &v.session().read_file_ids),
                (2, 3)
            );
        });
        self.toggle_scope();
        self.read(|v, _| {
            assert_eq!(
                v.scope()
                    .progress(&v.snap().sorted, &v.session().read_file_ids),
                (3, 7)
            )
        });
        let (release, hold) = async_channel::bounded(1);
        let stale = self.act(|v, _, cx| {
            v.hold_file = Some(hold);
            v.open_file(FLAT, &test, None, cx);
            v.ignored_files
        });
        self.draw();
        self.toggle_scope();
        release.send(()).await.unwrap();
        self.until(|v| v.ignored_files > stale).await;
        self.overview();
        self.tap(("feature", 0usize));
        self.menu("edit-plan");
        self.read(|v, _| assert!(v.scope().active() && v.session().mode == Mode::Draft));
        self.tap("cancel-edit");
        self.toggle_scope();
        self.tap("library");
        self.import(".build/packages/scope").await;
        self.read(|v, _| {
            assert!(!v.scope().active());
            assert!(v.session().read_file_ids.contains(&test));
            assert_eq!(v.session().confirmed.as_ref(), Some(&original));
        });
        self.import(".build/packages/scope-empty").await;
        self.capture("scope-empty");
        self.tap("show-all");
        self.read(|v, _| assert_eq!(v.session().key(), "m-checks"));
        self.tap("flat");
        self.toggle_scope();
        self.overview();
        self.capture("scope-empty-flat");
        self.read(|v, _| assert!(v.visible_ids().is_empty()));
        self.read(|v, _| assert!(v.dialog.is_none() && v.session().read_file_ids.is_empty()));
        self.tap("show-all");
        self.read(|v, _| assert!(!v.scope().active()));
        println!(
            "Scope: preview, groups, guidance, flat, progress, undo, load cancellation, persistence and empty state passed"
        );
    }
    fn draft_clicks(&self) {
        self.coverage(2, 4, 1, 0);
        self.tap("edit");
        self.capture("edit");
        self.fill_title("输入去抖");
        self.read(|v, _| assert_eq!(v.session().current().unwrap().title, "输入去抖"));
        self.menu("undo");
        self.menu("redo");
        self.menu("undo");
        self.tap(("item", 0usize));
        self.tap("share");
        self.capture("share");
        self.tap("proceed");
        self.coverage(2, 5, 2, 0);
        self.menu("undo");
        self.tap(("item", 0usize));
        self.tap("move");
        self.tap("proceed");
        self.coverage(2, 4, 1, 0);
        self.read(|v, _| {
            let g = v.session().current().unwrap();
            assert!(g.pending && g.focus.len() == 1);
        });
        self.menu("undo");
        self.tap(("item", 0usize));
        self.tap("remove");
        self.tap("proceed");
        self.coverage(2, 3, 1, 1);
        self.tap("confirm");
        self.coverage(2, 3, 1, 1);
        self.tap("missing");
        self.tap(("item", 0usize));
        self.tap("move");
        self.tap("proceed");
        self.coverage(2, 4, 1, 0);
        self.menu("undo");
        self.menu("undo");
        self.tap(("group", 0usize));
        self.tap(("item", 0usize));
        self.tap("split");
        self.fill_title("输入事件");
        self.coverage(3, 4, 1, 0);
        self.menu("undo");
        self.coverage(2, 4, 1, 0);
        self.tap(("pick-group", 0usize));
        self.tap(("pick-group", 1usize));
        self.tap("feature-editor");
        self.act(|v, w, cx| {
            let Some(Dialog::Feature(fields)) = &v.dialog else {
                panic!()
            };
            fields[0].update(cx, |s, cx| s.set_value("调度", w, cx));
            fields[1].update(cx, |s, cx| s.set_value("输入和重试共用定时调度。", w, cx));
        });
        self.draw();
        self.tap("proceed");
        self.read(|v, _| {
            let list = features(v.session().plan(), v.scope());
            assert_eq!(
                (list.len(), list[0].files.len(), list[0].members.len()),
                (1, 3, 2)
            );
        });
        self.menu("undo");
        self.tap(("pick-group", 0usize));
        self.tap(("pick-group", 1usize));
        self.tap("merge");
        self.fill_title("两处调度");
        self.coverage(1, 3, 0, 0);
        self.menu("undo");
        self.coverage(2, 4, 1, 0);
        self.tap("flat");
        self.overview();
        self.read(|v, _| assert_eq!(v.session().mode, Mode::Flat));
        self.tap("to-plan");
        self.coverage(2, 4, 1, 0);
        self.tap("confirm");
        self.overview();
        self.read(|v, _| assert_eq!(v.session().mode, Mode::Modules));
        println!("A02-A05 native controls passed");
    }
    fn progress(&self, expected: [usize; 3]) {
        let actual = self.read(|v, _| {
            let r = &v.session().read_file_ids;
            let count = |i: usize| {
                v.session().plan().modules[i]
                    .file_ids
                    .iter()
                    .filter(|f| r.contains(*f))
                    .count()
            };
            [count(0), count(1), r.len()]
        });
        assert_eq!(actual, expected);
        println!("progress {actual:?} / [2, 2, 3]");
    }
    async fn reading_clicks(&self) {
        for i in [0usize, 1, 0] {
            self.tap(("feature", i));
            self.overview();
            self.read(|v, _| assert_eq!(v.visible_ids().len(), 2));
        }
        self.capture("overview");
        self.tap(("leaf", 0usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        let timer = self.get("timer.ts");
        self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
        self.capture("code");
        let pair = self.code(|v| v.diff.text.clone());
        self.key("end");
        let end = self.code(|v| v.top());
        assert!(end > 20);
        self.key("space");
        self.tap("next");
        assert_eq!(self.code(|v| v.top()), end);
        self.tap(("feature", 1usize));
        self.tap(("leaf", 1usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.read(|v, _| assert_eq!(v.session().key(), "m-retry"));
        self.code(|v| {
            assert_eq!(v.diff.text, pair);
            assert!(v.top() < end);
        });
        self.tap(("feature", 0usize));
        self.tap(("leaf", 0usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        assert_eq!(self.code(|v| v.top()), end);
        self.progress([0, 0, 0]);
        self.capture("marks-empty");
        self.tap(("leaf-read", 0usize));
        self.progress([1, 1, 1]);
        self.capture("marks-shared");
        for (i, expected) in [(0, [2, 1, 2]), (1, [2, 2, 3]), (0, [0, 1, 1])] {
            self.tap(("mark-group", i as usize));
            self.tap("proceed");
            self.progress(expected);
            if expected == [2, 1, 2] {
                self.capture("marks-first-complete");
            }
            self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
        }
        self.key("cmd-z");
        self.progress([2, 2, 3]);
        self.tap("all-files");
        self.tap(("leaf-read", 1usize));
        self.tap(("feature", 0usize));
        self.progress([1, 1, 2]);
        self.tap(("leaf", 0usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.tree_action("unread");
        self.tap("read");
        self.progress([2, 2, 3]);
        self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
        self.tap("clear-unread");
        self.menu("undo");
        self.progress([1, 1, 2]);
        self.key("escape");
        self.overview();
        self.menu("edit-plan");
        self.tap("edit");
        self.fill_title("临时修改");
        self.tap("cancel-edit");
        self.read(|v, _| assert_eq!(v.session().plan().modules[0].title, "输入校验"));
        self.menu("edit-plan");
        self.tap("edit");
        self.fill_title("重新校验");
        self.tap("confirm");
        self.read(|v, _| assert_eq!(v.session().plan().modules[0].title, "重新校验"));
        self.progress([1, 1, 2]);
        self.tap(("feature", 1usize));
        self.overview();
        self.tap("library");
        self.import("examples/packages/demo").await;
        self.overview();
        self.progress([1, 1, 2]);
        self.read(|v, _| assert_eq!(v.session().key(), "m-retry"));
        println!("A06-A10 + A14 native controls passed");
    }
}

impl Ui {
    fn rect(&self, id: impl Into<ElementId>) -> Bounds<Pixels> {
        let id = id.into();
        self.frame(|w, _| {
            w.qa_rect(&id)
                .unwrap_or_else(|| panic!("not rendered {id:?}"))
        })
    }
    fn send(&self, event: PlatformInput) {
        self.frame(|w, cx| w.qa_input(event, cx));
        self.draw();
    }
    fn modifiers(&self, down: bool) {
        self.send(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
            modifiers: Modifiers {
                platform: down,
                ..Default::default()
            },
            capslock: Default::default(),
        }));
    }
    fn move_mouse(&self, position: Point<Pixels>, cmd: bool, held: bool) {
        self.send(PlatformInput::MouseMove(MouseMoveEvent {
            modifiers: Modifiers {
                platform: cmd,
                ..Default::default()
            },
            position,
            pressed_button: held.then_some(MouseButton::Left),
        }));
    }
    fn press(&self, position: Point<Pixels>, cmd: bool, count: usize, release: bool) {
        let modifiers = Modifiers {
            platform: cmd,
            ..Default::default()
        };
        let button = MouseButton::Left;
        self.send(if release {
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                modifiers,
                button,
                click_count: count,
            })
        } else {
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                modifiers,
                button,
                click_count: count,
                first_mouse: false,
            })
        });
    }
    fn leaf(&self, path: &str) -> usize {
        self.read(|v, _| {
            v.explorer
                .rows
                .iter()
                .position(|e| e.path == path)
                .unwrap_or_else(|| panic!("missing {path}"))
        })
    }
    fn move_sidebar(&self, id: &'static str, shift: f32) {
        let start = self.rect(id).center();
        let end = start + point(px(shift), px(0.));
        self.move_mouse(start, false, false);
        self.press(start, false, 1, false);
        self.move_mouse(end, false, true);
        self.press(end, false, 1, true);
        let actual = self.rect(id).center();
        assert!(
            (actual.x - end.x).abs() < px(3.),
            "{id}: {start:?} -> {actual:?}, expected {end:?}"
        );
    }
    fn drag_compare(&self) {
        let center = self.rect("diff-sash").center();
        let end = center + point(px(67.), px(0.));
        self.move_mouse(center, false, false);
        self.press(center, false, 1, false);
        self.move_mouse(end, false, true);
        self.press(end, false, 1, true);
        let split = self.code(|c| c.split);
        self.read(|v, _| assert_eq!(split, v.session().split));
        println!("drag divider {center:?} → {end:?}, saved ratio {split}");
        assert!(split > 540);
        let moved = self.rect("diff-sash").center();
        assert!((moved.x - end.x).abs() < px(3.));
        self.capture("resized");
        self.press(moved, false, 1, false);
        let outside = self.rect("left-sash").center() - point(px(55.), px(0.));
        self.move_mouse(outside, false, true);
        self.press(outside, false, 1, true);
        self.read(|v, _| assert!(v.session().split < 310));
        let moved = self.rect("diff-sash").center();
        self.press(moved, false, 2, false);
        self.press(moved, false, 2, true);
        assert_eq!(self.code(|c| c.split), 500);
        self.read(|v, _| assert_eq!(v.session().split, 500));
    }
    async fn workspace_clicks(&self) {
        let path = PathBuf::from(fs::read_to_string(".build/frame-test/fixture-path").unwrap());
        let parent = path.parent().unwrap();
        self.import(parent.join("unprepared")).await;
        self.read(|v, _| {
            assert!(matches!(&v.dialog,Some(Dialog::Drafts(d)) if d.entries.is_empty()))
        });
        self.tap("refresh-drafts");
        self.until(|v| v.opening.is_none()).await;
        // A plain folder without .prouse/ drafts can be opened directly as a workspace.
        self.tap("open-folder");
        self.until(|v| v.opening.is_none() && !v.browse.scanning())
            .await;
        self.read(|v, _| {
            assert!(v.book().ephemeral && v.session().mode == Mode::Flat);
            assert_eq!(v.session().workspace.as_ref(), Some(&parent.join("unprepared")));
        });
        self.capture("folder-mode");
        self.tap("library");
        let multiple = parent.join("multiple");
        self.import(&multiple).await;
        let idx = self.read(|v, _| {
            let Some(Dialog::Drafts(d)) = &v.dialog else {
                panic!("expected draft picker")
            };
            assert_eq!((d.entries.len(), d.invalid), (2, 1));
            d.entries
                .iter()
                .position(|d| d.path.ends_with("filters"))
                .unwrap()
        });
        self.capture("workspace-choose");
        self.tap(("draft", idx));
        self.until(|v| v.opening.is_none() && !v.browse.scanning())
            .await;
        self.read(|v, _| assert_eq!(v.session().workspace.as_ref(), Some(&multiple)));
        self.import(&path).await;
        self.until(|v| !v.browse.scanning()).await;
        self.read(|v, _| {
            assert_eq!(v.session().mode, Mode::Draft);
            assert_eq!(features(v.session().plan(), v.scope()).len(), 3);
            let index = v.browse.catalog.workspace.as_ref().unwrap();
            assert_eq!(index.root, path);
            assert!(index.paths.contains("src/shared/format.ts"));
            assert!(
                !index
                    .paths
                    .iter()
                    .any(|p| p.starts_with(".prouse/") || p.starts_with("archive/") || p == ".env")
            );
        });
        // A failed rebind must not corrupt the existing, usable project.
        self.act(|v, _, cx| v.set_workspace(Some(path.join("missing-folder")), cx));
        self.until(|v| !v.browse.scanning()).await;
        self.read(|v, _| {
            assert_eq!(v.session().workspace.as_ref(), Some(&path));
            assert_eq!(v.browse.catalog.workspace.as_ref().unwrap().root, path);
        });
        self.act(|v, w, cx| {
            v.message.clear();
            v.style(13, Some(true), w, cx);
        });
        self.capture("feature-preview");
        self.tap("confirm");
        self.read(|v, _| assert_eq!(v.visible_ids().len(), 6));
        self.capture("feature-overview");
        // Verify setting a category shows the top-bar category switcher and lists plans in that category.
        let active_sid = self.read(|v, _| v.snap().manifest.snapshot_id.clone());
        self.act(|v, _, cx| {
            v.apply_category(&active_sid, Some("搜索迭代"), cx).unwrap();
        });
        self.draw();
        self.tap("category-switch");
        self.read(|v, _| {
            assert!(matches!(
                &v.dialog,
                Some(Dialog::CategorySwitch { category, items })
                    if category == "搜索迭代" && !items.is_empty() && items.iter().any(|i| i.current)
            ));
        });
        self.capture("category-switch");
        self.tap("dismiss");
        self.act(|v, _, cx| {
            v.apply_category(&active_sid, None, cx).unwrap();
        });
        self.draw();
        for (id, shift) in [("right-sash", -41.), ("left-sash", 26.)] {
            let initial = self.rect(id).center();
            self.move_sidebar(id, shift);
            let point = self.rect(id).center();
            self.press(point, false, 2, false);
            self.press(point, false, 2, true);
            assert_eq!(self.rect(id).center(), initial);
        }
        self.tap(("leaf", self.leaf("src/search/results")));
        self.tap(("tree-action", 2usize));
        self.until(|v| !v.browse.scanning()).await;
        self.read(|v, _| assert!(!v.explorer.rows.iter().any(|e| e.path.ends_with("Item.ts"))));
        self.tap(("leaf", self.leaf("src/search/results")));
        self.read(|v, _| {
            assert_eq!(
                v.explorer.rows[v
                    .explorer
                    .rows
                    .iter()
                    .position(|e| e.path.ends_with("size.ts"))
                    .unwrap()]
                .depth,
                4
            )
        });
        self.capture("selected-folder");
        // Hovering a folder reveals "全部已读"; clicking it opens confirmation without collapsing, and confirming marks & collapses.
        let dir_idx = self.leaf("src/search/results");
        let dir_center = self.rect(("leaf", dir_idx)).center();
        self.move_mouse(dir_center, false, false);
        self.draw();
        self.capture("folder-hover");
        self.tap(("dir-read", dir_idx));
        self.read(|v, _| assert!(matches!(v.dialog, Some(Dialog::Mark(ref ids)) if ids.len() == 4)));
        self.capture("folder-mark-confirm");
        self.tap("proceed");
        self.read(|v, _| {
            assert!(v.dialog.is_none());
            assert_eq!(v.session().read_file_ids.len(), 4);
        });
        self.act(|v, _, cx| {
            v.undo(false, cx);
            v.message.clear();
            v.explorer.invalidate();
            v.explorer.expand_check();
            v.explorer.hovered_dir = None;
            v.persist(cx);
        });
        self.draw();
        self.read(|v, _| assert!(v.session().read_file_ids.is_empty()));
        self.tap(("check", 1usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.read(|v, _| assert_eq!(v.visible_ids().len(), 2));
        self.capture("checkpoint");
        // Verify bottom "已阅读完成" / "全部已阅读" button advances through unread files and reopens sidebar.
        let cp_ids = self.read(|v, _| v.visible_ids());
        let first_file = self.read(|v, _| v.selection.file.clone().unwrap());
        self.key("cmd-b");
        self.read(|v, _| assert!(v.session().hidden && v.review_state() == Some(false)));
        self.capture("review-complete");
        self.tap("review-complete");
        self.until(|v| matches!(v.pane, Pane::Code(_)) && v.selection.file.as_deref() != Some(&first_file))
            .await;
        let second_file = self.read(|v, _| {
            assert!(v.session().read_file_ids.contains(&first_file));
            assert_eq!(v.review_state(), Some(false));
            v.selection.file.clone().unwrap()
        });
        self.tap("review-complete");
        self.read(|v, _| {
            assert!(v.session().read_file_ids.contains(&second_file));
            assert_eq!(v.selection.file.as_deref(), Some(second_file.as_str()));
            assert_eq!(v.review_state(), Some(true));
            assert!(v.session().hidden);
        });
        self.capture("review-done");
        self.tap("review-complete");
        self.read(|v, _| assert!(!v.session().hidden && !v.zen));
        self.act(|v, _, cx| {
            let delta = v.state().toggle(&cp_ids);
            assert!(!delta.new_value);
            v.explorer.invalidate();
            v.persist(cx);
        });
        self.tap("clear-checkpoint");
        self.read(|v, _| assert_eq!(v.visible_ids().len(), 6));
        self.tap(("leaf", self.leaf("src/search/index.ts")));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.capture("feature-diff");
        self.drag_compare();
        let point_for = |side: usize, line: usize, offset: f32| {
            let row = self.code(|c| c.diff.locate(side, line).unwrap());
            let hit = self.rect(("source-line", row * 2 + side));
            point(hit.left() + px(offset), hit.center().y)
        };
        // Plain single-click / double-click selects the word and highlights matches, never jumps or peeks.
        let pos = point_for(1, 1, 86.);
        self.move_mouse(pos, false, false);
        self.press(pos, false, 1, false);
        self.press(pos, false, 1, true);
        self.read(|v, _| assert!(!v.browse.peek_open() && v.browse.history.is_empty()));
        assert_eq!(self.code(|c| c.selected_word().map(str::to_owned)), Some("formatName".into()));
        self.key("cmd-c");
        self.read(|v, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("formatName".into())
            );
            assert!(v.message.is_empty());
        });
        self.capture("select-highlight");
        self.press(pos, false, 2, false);
        self.press(pos, false, 2, true);
        self.read(|v, _| assert!(!v.browse.peek_open() && v.browse.history.is_empty()));
        assert_eq!(self.code(|c| c.selected_word().map(str::to_owned)), Some("formatName".into()));
        self.key("cmd-c");
        self.read(|v, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("formatName".into())
            );
            assert!(v.message.is_empty());
        });
        // Command+F opens a floating find overlay without shifting code rows.
        self.key("cmd-f");
        self.read(|v, _| assert!(v.in_find_open));
        assert_eq!(point_for(1, 1, 86.), pos);
        assert_eq!(self.code(|c| c.find_status()), (1, 4));
        self.capture("in-find");
        // Clicking back into code (below the floating overlay) restores focus so Cmd+C copies the newly clicked word.
        let pos_below = point_for(1, 7, 86.);
        self.act(|_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
        self.press(pos_below, false, 1, false);
        self.press(pos_below, false, 1, true);
        self.key("cmd-c");
        self.read(|v, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("recent".into())
            );
            assert!(v.message.is_empty());
        });
        // Re-focus find bar to verify find controls and Esc closing still work.
        self.key("cmd-f");
        self.tap("find-next");
        assert_eq!(self.code(|c| c.find_status()), (2, 4));
        self.tap("find-prev");
        assert_eq!(self.code(|c| c.find_status()), (1, 4));
        self.tap("find-case");
        assert_eq!(self.code(|c| c.find_status()), (1, 4));
        self.act(|v, w, cx| {
            v.in_find
                .update(cx, |s, cx| s.set_value("formatname", w, cx))
        });
        assert_eq!(self.code(|c| c.find_status()), (0, 0));
        self.tap("find-case");
        assert_eq!(self.code(|c| c.find_status()), (1, 4));
        self.key("escape");
        self.read(|v, _| assert!(!v.in_find_open && matches!(v.pane, Pane::Code(_))));
        assert_eq!(self.code(|c| c.find_status()), (0, 0));
        // Clicking blank line clears the selected word highlight.
        let blank = point_for(1, 3, 20.);
        self.press(blank, false, 1, false);
        self.press(blank, false, 1, true);
        assert_eq!(self.code(|c| c.selected_word().map(str::to_owned)), None);
        // Only Command-hover previews definitions and Command-click jumps.
        self.move_mouse(pos, false, false);
        self.modifiers(true);
        self.until(|v| v.browse.previewed().is_some()).await;
        self.read(|v, _| {
            let dest = v.browse.previewed().unwrap();
            assert_eq!(dest.source.path, "src/shared/format.ts");
            assert_eq!(dest.source.origin, Origin::Workspace);
            assert_eq!(dest.line, 2);
        });
        self.capture("peek");
        let frame = self.rect("peek-source");
        assert!(frame.left() > self.rect("left-sash").right());
        assert!(frame.right() < self.rect("right-sash").left());
        self.modifiers(false);
        self.until(|v| v.browse.previewed().is_none()).await;
        self.modifiers(true);
        self.until(|v| v.browse.previewed().is_some()).await;
        self.press(pos, true, 1, false);
        self.press(pos, true, 1, true);
        self.modifiers(false);
        self.until(|v| v.browse.history.len() == 1).await;
        self.read(|v, cx| {
            assert_eq!(
                v.browse.path_field.read(cx).value().as_ref(),
                "src/shared/format.ts:2"
            );
        });
        self.tap("copy-source-path");
        self.read(|v, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("src/shared/format.ts:2".into())
            );
            assert!(v.message.is_empty());
        });
        self.capture("jump");
        // Command palette (⌘⇧P) opens, filters, navigates, executes actions, and closes cleanly.
        self.key("cmd-shift-p");
        self.read(|v, _| assert!(v.palette_open));
        self.capture("palette");
        self.act(|v, w, cx| {
            v.palette_field
                .update(cx, |s, cx| s.set_value("禅模式", w, cx))
        });
        self.key("enter");
        self.read(|v, _| assert!(!v.palette_open && v.zen));
        // Esc pops jumped source history first, then exits zen mode on the next Esc.
        self.key("escape");
        self.read(|v, _| assert!(v.browse.history.is_empty() && v.zen));
        self.key("escape");
        self.read(|v, _| assert!(!v.zen && matches!(v.pane, Pane::Code(_))));
        self.key("cmd-shift-p");
        self.read(|v, _| assert!(v.palette_open));
        self.act(|v, w, cx| {
            v.palette_field
                .update(cx, |s, cx| s.set_value("终端重开", w, cx))
        });
        self.key("enter");
        self.read(|v, cx| {
            assert!(!v.palette_open && v.message.is_empty());
            assert!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|text| text.contains("prouse"))
            );
        });
        let pos = point_for(0, 2, 92.);
        self.move_mouse(pos, true, false);
        self.press(pos, true, 1, false);
        self.press(pos, true, 1, true);
        self.modifiers(false);
        self.until(|v| !v.browse.history.is_empty()).await;
        self.read(|v, _| {
            let loc = &v.browse.history[0].0;
            assert_eq!(loc.source.path, "src/search/history.ts");
            assert_eq!(loc.source.origin, Origin::Before);
        });
        self.tap("go-back");
        self.key("cmd-shift-f");
        self.read(|v, _| assert!(v.browse.show_results()));
        self.act(|v, w, cx| {
            v.browse
                .field
                .update(cx, |s, cx| s.set_value("workspaceOnly", w, cx))
        });
        self.until(|v| v.browse.found_count() == Some(1)).await;
        self.capture("workspace-search");
        self.key("enter");
        self.until(|v| !v.browse.history.is_empty()).await;
        self.read(|v, _| {
            assert_eq!(v.browse.history[0].0.source.path, "src/shared/unchanged.ts");
            assert_eq!(v.visible_ids().len(), 6);
            assert!(v.session().read_file_ids.is_empty());
        });
        self.key("escape");
        self.read(|v, _| assert!(v.browse.show_results()));
        self.tap(("result", 0usize));
        self.until(|v| !v.browse.history.is_empty()).await;
        self.tap("go-back");
        self.key("escape");
        self.read(|v, _| {
            assert!(
                v.browse.history.is_empty()
                    && !v.browse.show_results()
                    && matches!(v.pane, Pane::Code(_))
            )
        });
        // Marking the final file in a subfolder auto-collapses that subfolder only.
        self.tap(("leaf-read", self.leaf("src/search/results/list/scroll.ts")));
        self.tap(("leaf-read", self.leaf("src/search/results/list/size.ts")));
        self.read(|v, _| {
            assert!(!v.explorer.rows.iter().any(|r| r.path.ends_with("scroll.ts")));
            assert!(v.explorer.rows.iter().any(|r| r.path == "src/search/results/list" && r.folder == Some(false)));
            assert!(v.explorer.rows.iter().any(|r| r.path == "src/search/results" && r.folder == Some(true)));
        });
        // Reopen and restore unread flags before the remaining checks.
        self.tap(("leaf", self.leaf("src/search/results/list")));
        self.tap(("leaf-read", self.leaf("src/search/results/list/scroll.ts")));
        self.tap(("leaf-read", self.leaf("src/search/results/list/size.ts")));
        self.tap(("leaf-read", self.leaf("src/search/index.ts")));
        assert_eq!(self.read(|v, _| v.session().read_file_ids.len()), 1);
        self.tap(("feature", 1usize));
        self.read(|v, _| {
            assert!(
                v.explorer
                    .rows
                    .iter()
                    .all(|row| row.path == "src" || row.path.starts_with("src/saved"))
            )
        });
        self.tap("all-files");
        self.tap(("leaf", self.leaf("src")));
        self.tap(("leaf", self.leaf("src/shared")));
        self.tap(("leaf", self.leaf("src/shared/unchanged.ts")));
        self.until(|v| !v.browse.history.is_empty()).await;
        self.capture("all-files");
        self.key("escape");
        self.key("cmd-f");
        self.act(|v, w, cx| {
            v.search
                .update(cx, |field, cx| field.set_value("long-component", w, cx))
        });
        self.until(|v| v.query == "long-component").await;
        self.read(|v, _| {
            assert!(v.explorer.finding);
            assert!(
                v.explorer
                    .rows
                    .iter()
                    .any(|e| e.path.ends_with("deeply-nested-long-component.ts")),
                "no matches for path filter among {} indexed files",
                v.browse.catalog.workspace.as_ref().unwrap().paths.len()
            );
        });
        self.capture("deep-tree");
        self.tap(("leaf", self.leaf("web")));
        self.read(|v, _| assert_eq!(v.explorer.rows.len(), 1));
        self.tap(("tree-action", 1usize));
        self.read(|v, _| assert_eq!(v.explorer.rows.len(), 11));
        self.key("escape");
        self.tree_action("unread");
        self.key("cmd-f");
        self.key("escape");
        self.read(|v, _| {
            assert!(v.only_unread && !v.explorer.finding);
            assert!(!v.explorer.rows.iter().any(|r| r.path == "web"));
        });
        self.tap("clear-unread");
        self.read(|v, _| assert!(v.explorer.rows.iter().any(|r| r.path == "web")));
        self.tap(("feature", 0usize));
        self.act(|v, w, cx| v.style(14, Some(false), w, cx));
        self.capture("feature-light");
        self.tap(("leaf", self.leaf("src/search/index.ts")));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.capture("feature-diff-light");
        self.tap("library");
        self.import(&path).await;
        self.read(|v, _| {
            assert_eq!(v.session().read_file_ids.len(), 1);
            assert_eq!(v.session().mode, Mode::Modules);
            assert_eq!(v.session().workspace.as_ref(), Some(&path));
        });
        // Verify deleting a plan from the More menu discovers the linked .prouse draft,
        // supports toggling draft deletion, and safely returns home without re-saving.
        let deleted_sid = self.read(|v, _| v.snap().manifest.snapshot_id.clone());
        self.tap("more");
        self.tap("delete-plan");
        self.until(|v| {
            matches!(
                &v.dialog,
                Some(Dialog::Forget(t))
                    if t.snapshot_id.as_deref() == Some(deleted_sid.as_str())
                        && t.draft_path.is_some()
                        && !t.remove_draft
            )
        })
        .await;
        self.capture("delete-plan");
        self.tap("toggle-delete-draft");
        self.read(|v, _| {
            assert!(matches!(&v.dialog, Some(Dialog::Forget(t)) if t.remove_draft))
        });
        self.tap("toggle-delete-draft");
        self.tap("delete-copy");
        self.read(|v, _| {
            assert!(v.book.is_none());
            assert!(v.dialog.is_none());
            assert!(!v.recent.iter().any(|r| r.snapshot_id == deleted_sid));
            assert!(!v.categories.contains_key(&deleted_sid));
        });
        assert!(path.join(".prouse").is_dir());
        println!(
            "Workspace discovery, feature and checkpoint trees, divider drag, hover + jump on both sides, search, mark, delete, persistence passed"
        );
    }
}
