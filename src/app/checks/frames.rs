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
    ui.capture("home");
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
    ui.tap("undo");
    ui.read(|v, _| assert_eq!(v.session().draft, original));
    ui.draft_clicks();
    ui.reading_clicks().await;
    ui.act(|v, w, cx| v.style(18, Some(true), w, cx));
    let t = ui.get("timer.ts");
    ui.file("m-retry", &t, Some((1, 62))).await;
    ui.capture("dark");
    ui.act(|v, w, cx| v.style(14, Some(false), w, cx));
    ui.capture("light");
    ui.tap("hide");
    ui.capture("hidden");
    ui.tap("show-tree");
    ui.tap("overview");
    ui.overview();
    ui.tap("whole");
    ui.capture("batch");
    ui.key("escape");
    ui.tap("mode");
    ui.capture("flat");
    ui.overview();
    ui.import(".build/packages/edge").await;
    ui.read(|v, _| assert_eq!(v.scope().documents, 1));
    ui.tap("features-only");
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
    ui.tap("col-end");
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
    println!("native click sequence complete");
}

impl Ui {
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
        self.tap("edit-all");
        self.tap(("group", 0usize));
        self.tap(("item", 0usize));
        self.tap(("pick-group", 0usize));
        self.read(|v, _| assert!(!v.chosen.is_empty() && !v.merge_groups.is_empty()));
        self.tap("features-only");
        self.read(|v, _| {
            assert!(v.chosen.is_empty() && v.merge_groups.is_empty());
            assert_eq!(v.session().key(), "m-input");
            assert_eq!(v.session().draft, original);
        });
        self.tap("features-only");
        self.read(|v, _| assert_eq!(v.session().key(), "m-checks"));
        self.tap("features-only");
        self.tap("confirm");
        self.overview();
        self.read(|v, _| assert_eq!(v.session().confirmed.as_ref(), Some(&original)));
        self.capture("scope-overview");
        self.act(|v, w, cx| v.style(14, Some(false), w, cx));
        self.capture("overview-daylight");
        // An excluded checkpoint precedes the first visible one in the original.
        self.tap(("go", 0usize));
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
        self.tap("reset-filter");
        self.key("down");
        self.key("space");
        self.read(|v, _| {
            assert!(
                matches!(&v.dialog, Some(Dialog::Mark(ids)) if ids.len()==2 && !ids.contains(&test))
            )
        });
        self.key("escape");
        self.key("down");
        self.key("enter");
        self.until(|v| !matches!(v.pane, Pane::Loading)).await;
        let source = self.get("validate.ts");
        self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&source)));
        self.tap("overview");
        self.tap(("open-group", 3usize));
        self.capture("scope-no-hints");
        self.tap(("open-group", 0usize));
        self.tap("mode");
        self.tap("unread");
        self.key("down");
        self.key("space");
        self.key("space");
        self.read(|v, _| {
            assert_eq!(v.session().read_file_ids.len(), 1);
            assert!(v.nav.is_none());
        });
        self.key("cmd-z");
        self.tap("unread");
        self.key("down");
        self.tap("hide");
        self.key("down");
        self.key("space");
        self.key("enter");
        self.overview();
        self.read(|v, _| assert!(v.nav.is_none() && v.session().read_file_ids.is_empty()));
        self.tap("show-tree");
        self.tap("mode");
        self.tap("whole");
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
        self.tap("mode");
        self.tap("unread");
        self.tap("all");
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
        self.tap("unread");
        self.capture("scope-flat");
        self.file(FLAT, &timer, None).await;
        self.key("end");
        let end = self.code(|c| c.top());
        self.tap("features-only");
        assert_eq!(self.code(|c| c.top()), end);
        self.file(FLAT, &test, None).await;
        self.tap("read");
        self.tap("features-only");
        self.overview();
        self.tap("undo");
        self.read(|v, _| assert!(v.message.contains("隐藏文件")));
        self.key("cmd-z"); // No undo across a hidden change.
        self.read(|v, _| {
            assert!(v.session().read_file_ids.contains(&test));
            assert_eq!(
                v.scope()
                    .progress(&v.snap().sorted, &v.session().read_file_ids),
                (2, 3)
            );
        });
        self.tap("features-only");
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
        self.tap("features-only");
        release.send(()).await.unwrap();
        self.until(|v| v.ignored_files > stale).await;
        self.overview();
        self.tap("mode");
        self.tap("edit-plan");
        self.read(|v, _| assert!(v.scope().active() && v.session().mode == Mode::Draft));
        self.tap("cancel-edit");
        self.tap("features-only");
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
        self.tap("features-only");
        self.overview();
        self.capture("scope-empty-flat");
        self.act(|v, _, _| v.ask_mark(FLAT));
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
        self.tap("undo");
        self.tap("redo");
        self.tap("undo");
        self.tap(("item", 0usize));
        self.tap("share");
        self.capture("share");
        self.tap("proceed");
        self.coverage(2, 5, 2, 0);
        self.tap("undo");
        self.tap(("item", 0usize));
        self.tap("move");
        self.tap("proceed");
        self.coverage(2, 4, 1, 0);
        self.read(|v, _| {
            let g = v.session().current().unwrap();
            assert!(g.pending && g.focus.len() == 1);
        });
        self.tap("undo");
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
        self.tap("undo");
        self.tap("undo");
        self.tap(("group", 0usize));
        self.tap(("item", 0usize));
        self.tap("split");
        self.fill_title("输入事件");
        self.coverage(3, 4, 1, 0);
        self.tap("undo");
        self.coverage(2, 4, 1, 0);
        self.tap(("pick-group", 0usize));
        self.tap(("pick-group", 1usize));
        self.tap("merge");
        self.fill_title("两处调度");
        self.coverage(1, 3, 0, 0);
        self.tap("undo");
        self.coverage(2, 4, 1, 0);
        self.tap("flat");
        self.overview();
        self.read(|v, _| assert_eq!(v.session().mode, Mode::Flat));
        self.tap("mode");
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
        for i in [0, 3, 0] {
            self.tap(("open-group", i as usize));
            self.overview();
        }
        self.capture("overview");
        self.tap(("open-file", 2usize));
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
        self.tap(("expand", 3usize));
        assert_eq!(self.code(|v| v.top()), end);
        self.tap(("expand", 3usize));
        self.tap(("open-file", 5usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.read(|v, _| assert_eq!(v.session().key(), "m-retry"));
        self.code(|v| {
            assert_eq!(v.diff.text, pair);
            assert!(v.top() < end);
        });
        self.tap(("open-file", 2usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        assert_eq!(self.code(|v| v.top()), end);
        self.progress([0, 0, 0]);
        self.tap(("mark", 2usize));
        self.progress([1, 1, 1]);
        for (i, expected) in [(0, [2, 1, 2]), (3, [2, 2, 3]), (0, [0, 1, 1])] {
            self.tap(("group-mark", i as usize));
            self.tap("proceed");
            self.progress(expected);
            self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
        }
        self.key("cmd-z");
        self.progress([2, 2, 3]);
        self.tap("mode");
        self.tap(("mark", 1usize));
        self.tap("mode");
        self.progress([1, 1, 2]);
        self.tap(("open-file", 2usize));
        self.until(|v| matches!(v.pane, Pane::Code(_))).await;
        self.tap("unread");
        self.tap("read");
        self.progress([2, 2, 3]);
        self.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
        self.tap("show-file");
        self.tap("undo");
        self.progress([1, 1, 2]);
        self.key("escape");
        self.overview();
        self.tap("edit-plan");
        self.tap("edit");
        self.fill_title("临时修改");
        self.tap("cancel-edit");
        self.read(|v, _| assert_eq!(v.session().plan().modules[0].title, "输入校验"));
        self.tap("edit-plan");
        self.tap("edit");
        self.fill_title("重新校验");
        self.tap("confirm");
        self.read(|v, _| assert_eq!(v.session().plan().modules[0].title, "重新校验"));
        self.progress([1, 1, 2]);
        self.tap(("open-group", 3usize));
        self.overview();
        self.tap("library");
        self.import("examples/packages/demo").await;
        self.overview();
        self.progress([1, 1, 2]);
        self.read(|v, _| assert_eq!(v.session().key(), "m-retry"));
        println!("A06-A10 + A14 native controls passed");
    }
}
