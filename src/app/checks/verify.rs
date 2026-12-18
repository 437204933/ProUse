use super::*;
use std::process::Command;

fn rss_kib() -> usize {
    let out = Command::new("/bin/ps")
        .args(["-p", &std::process::id().to_string(), "-o", "rss="])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}
fn summary(label: &str, mut data: Vec<f64>) {
    println!("{label}_samples_ms={data:.3?}");
    data.sort_by(f64::total_cmp);
    println!(
        "{label} ms n={} median={:.3} p95={:.3} max={:.3}",
        data.len(),
        (data[(data.len() - 1) / 2] + data[data.len() / 2]) / 2.,
        data[(data.len() * 95).div_ceil(100) - 1],
        data.last().unwrap()
    );
}
fn check_progress(ui: &Ui, expected: [usize; 3]) {
    ui.read(|v, _| {
        let s = v.session();
        let r = &s.read_file_ids;
        let count = |i: usize| {
            s.plan().modules[i]
                .file_ids
                .iter()
                .filter(|f| r.contains(*f))
                .count()
        };
        let progress = [count(0), count(1), r.len()];
        println!("progress={progress:?} / [2, 2, 3]");
        assert_eq!(progress, expected);
    });
}
async fn progress(ui: &Ui, start: bool) {
    if !start {
        let local = ui.read(|v, _| v.store.path(&v.recent[0].snapshot_id).unwrap());
        ui.import(local).await;
        ui.overview();
        check_progress(ui, [1, 1, 2]);
        ui.read(|v, _| {
            assert_eq!(v.session().key(), "m-retry");
            assert!(v.session().collapsed.contains("m-input"));
        });
        let timer = ui.get("timer.ts");
        ui.file("m-input", &timer, None).await;
        assert!(ui.code(|c| c.top()) > 20);
        ui.file("m-retry", &timer, None).await;
        assert!(ui.code(|c| c.top()) < 20);
        println!(
            "reopen private copy in fresh process OK; last module, expansion, independent positions OK"
        );
        return;
    }
    ui.import("examples/packages/demo").await;
    ui.confirm();
    ui.module("m-input");
    ui.module("m-retry");
    ui.module("m-input");
    let timer = ui.get("timer.ts");
    ui.file("m-input", &timer, None).await;
    ui.key("end");
    let last = ui.code(|c| c.top());
    assert!(last > 20);
    ui.key("space");
    assert_eq!(last, ui.code(|c| c.top()));
    check_progress(ui, [0, 0, 0]);
    ui.act(|v, _, cx| v.toggle_one(&timer, cx));
    check_progress(ui, [1, 1, 1]);
    for (m, expect) in [
        ("m-input", [2, 1, 2]),
        ("m-retry", [2, 2, 3]),
        ("m-input", [0, 1, 1]),
    ] {
        ui.act(|v, _, cx| {
            let ids = v.session().plan().group(m).unwrap().file_ids.clone();
            v.state().toggle(&ids);
            v.persist(cx);
        });
        check_progress(ui, expect);
    }
    ui.key("cmd-z");
    check_progress(ui, [2, 2, 3]);
    ui.act(|v, w, cx| v.switch(w, cx, Session::flat));
    ui.act(|v, _, cx| v.toggle_one(&timer, cx));
    ui.act(|v, w, cx| v.switch(w, cx, Session::modules));
    check_progress(ui, [1, 1, 2]);
    ui.file("m-retry", &timer, Some((1, 8))).await;
    ui.act(|v, _, cx| {
        v.state().collapsed.insert("m-input".into());
        assert!(v.persist(cx));
    });
    println!("seed independently persisted");
}
async fn failures(ui: &Ui) {
    ui.import("examples/packages/demo").await;
    ui.confirm();
    let timer = ui.get("timer.ts");
    let other = ui.get("validate.ts");
    let retry = ui.get("retry.ts");
    for overview in [false, true] {
        let (release, hold) = async_channel::bounded(1);
        let original = ui.act(|v, _, cx| {
            v.hold_file = Some(hold);
            v.open_file("m-input", &other, None, cx);
            v.ignored_files
        });
        ui.draw();
        ui.read(|v, _| assert!(matches!(v.pane, Pane::Loading)));
        ui.file("m-retry", &retry, None).await;
        ui.file("m-input", &timer, None).await;
        if overview {
            ui.module("m-retry");
        }
        release.try_send(()).unwrap();
        ui.until(|v| v.ignored_files > original).await;
        if overview {
            ui.overview();
        } else {
            ui.read(|v, _| assert_eq!(v.selection.file.as_ref(), Some(&timer)));
            ui.code(|v| assert_eq!(v.paths[1].as_deref(), Some("timer.ts")));
        }
    }
    println!(
        "A11 native asynchronous A held, B and C completed, A rejected after C and after module overview"
    );
    let file = ui.read(|v, _| {
        v.snap()
            .folder
            .join("blobs")
            .join(v.snap().file(&other).unwrap().after_ref.as_ref().unwrap())
    });
    ui.act(|v, _, cx| v.toggle_one(&timer, cx));
    let original = fs::read(&file).unwrap();
    fs::write(&file, b"broken synthetic data").unwrap();
    ui.act(|v, _, cx| v.open_file("m-input", &other, None, cx));
    ui.until(|v| matches!(v.pane, Pane::Failed(_))).await;
    ui.read(|v, _| {
        assert_eq!(v.selection.file.as_ref(), Some(&other));
        assert!(v.session().read_file_ids.contains(&timer));
    });
    ui.act(|v, _, cx| v.import(v.snap().folder.clone(), cx));
    ui.until(|v| v.opening.is_none()).await;
    ui.read(|v, _| assert!(!v.failure.is_empty() && v.retry.is_some()));
    ui.import("examples/packages/demo").await;
    assert_eq!(fs::read(&file).unwrap(), original);
    ui.file("m-input", &other, None).await;
    ui.read(|v, _| assert!(v.session().read_file_ids.contains(&timer)));
    println!(
        "A13 selected file hash failure + invalid import + same snapshot repair, progress retained"
    );
}
async fn edges(ui: &Ui) {
    ui.import(".build/packages/edge").await;
    ui.read(|v, _| assert_eq!(v.scope().documents, 1));
    ui.act(|v, _, cx| v.toggle_scope(cx)); // Include the renamed Markdown edge case.
    ui.confirm();
    let files = ui.read(|v, _| v.snap().manifest.files.clone());
    for f in files {
        ui.file("m-edge", &f.id, None).await;
        if matches!(f.path(), "icon.bin" | "raw.dat") {
            ui.read(|v, _| assert!(matches!(v.pane, Pane::Binary)));
            continue;
        }
        ui.code(|c| {
            assert_eq!(c.paths, f.paths());
            match f.path() {
                "one/name.ts" => {
                    assert!(c.diff.text[0].is_empty() && c.diff.text[1][0].contains('🌱'))
                }
                "two/name.ts" => {
                    assert!(c.diff.text[1].is_empty() && c.diff.locate(0, 2).is_some())
                }
                "new/place.md" => assert!(c.diff.changes.is_empty() && c.paths[0] != c.paths[1]),
                "many/long.ts" => {
                    assert!(c.diff.text[1][0].ends_with("新尾") && c.diff.text[1][0].len() > 90000)
                }
                "中文/名字.ts" => assert!(c.diff.text[1][0].contains("📘")),
                _ => (),
            }
        });
    }
    let one = ui.get("one/name.ts");
    let two = ui.get("two/name.ts");
    ui.act(|v, _, cx| v.toggle_one(&one, cx));
    ui.read(|v, _| assert!(!v.session().read_file_ids.contains(&two)));
    println!("A12 all 11 edge cases opened, duplicate basename independent");
}
async fn bench(ui: &Ui) {
    let ms = ui.import(".build/packages/large").await;
    ui.overview();
    let (groups, shared) = ui.read(|v, _| {
        assert_eq!(v.snap().sorted.len(), 300);
        let draft = &v.session().draft;
        (draft.modules.clone(), draft.coverage(v.snap()).shared)
    });
    assert_eq!(groups.len(), 30);
    println!(
        "cold private import to interactive draft ms={ms:.3} files=300 modules=30 shared={shared} code_views=0"
    );
    ui.confirm();
    let switches = groups.iter().map(|g| ui.module(&g.id)).collect();
    summary("module", switches);
    let mut views = vec![];
    let mut rss = vec![rss_kib()];
    let mut times = vec![];
    for i in 0..100 {
        let g = &groups[i % 30];
        let index = i / 30;
        times.push(ui.file(&g.id, &g.file_ids[index], None).await);
        ui.code(|v| {
            assert!(v.diff.text[1][4].contains(&((i % 30) * 10 + index + 100).to_string()))
        });
        if let Some(last) = views.last() {
            assert!(
                WeakEntity::<CodeView>::upgrade(last).is_none(),
                "previous view leaked"
            );
        }
        views.push(ui.read(|v, _| {
            if let Pane::Code(c) = &v.pane {
                c.downgrade()
            } else {
                unreachable!()
            }
        }));
        if (i + 1) % 10 == 0 {
            rss.push(rss_kib());
        }
    }
    println!(
        "first_normal_ms={:.3}; RSS_KiB_at_0_10_to_100={rss:?}",
        times[0]
    );
    summary("file", times);
    ui.module("m29");
    let alive = views.iter().filter(|e| e.upgrade().is_some()).count();
    assert_eq!(alive, 0);
    println!(
        "100 selections verified by path and distinct content, old views live after overview={alive}"
    );
    let id = &groups[29].file_ids[9];
    let big = ui.file("m29", id, Some((1, 10000))).await;
    ui.code(|c| {
        assert_eq!(c.diff.text[1].len(), 10000);
        assert!(c.diff.locate(1, 10000).is_some());
        assert!(c.top() > 9900);
    });
    println!(
        "10000-line file + final target ms={big:.3}, first visible aligned row={}",
        ui.code(|c| c.top() + 1)
    );
    ui.key("end");
    let end = ui.code(|c| c.top());
    for _ in 0..8 {
        ui.key("space");
    }
    assert_eq!(end, ui.code(|c| c.top()));
    ui.key("escape");
    ui.overview();
}
// Explicit local-package diagnostic. Never confirm a plan, persist a reading
// position, enumerate file names in output or dispatch UI interaction to files.
// The second process receives only the path of an isolated library.
async fn check_draft(ui: &Ui, reopen: bool) {
    assert!(std::env::var_os("READER_QA_STORE").is_some());
    let path = if reopen {
        assert!(std::env::var_os("READER_QA_PACKAGE").is_none());
        ui.read(|r, _| {
            assert_eq!(r.recent.len(), 1);
            r.store.path(&r.recent[0].snapshot_id).unwrap()
        })
    } else {
        assert!(ui.read(|r, _| r.recent.is_empty()));
        PathBuf::from(std::env::var_os("READER_QA_PACKAGE").expect("local package required"))
    };
    ui.import(path).await;
    ui.overview();
    let snap = ui.read(|r, _| {
        let s = r.session();
        assert_eq!(s.mode, Mode::Draft);
        assert!(s.confirmed.is_none() && s.read_file_ids.is_empty());
        assert!(s.draft == r.snap().manifest.plan);
        assert!(s.draft.prefer_flat || s.draft.errors(r.snap()).is_empty());
        r.snap().clone()
    });
    if !reopen {
        println!("Private local draft import OK. No confirmation, no reads.");
        return;
    }
    // Exercise the same lazy single-file code as the real UI. Do not pass
    // application data to the rendering test or an assertion formatter.
    let mut simplified = 0usize;
    for file in &snap.manifest.files {
        let Ok(content) = load_content(&snap.folder, file) else {
            panic!("unreadable local content")
        };
        let hints = snap
            .manifest
            .plan
            .modules
            .iter()
            .flat_map(|m| &m.focus)
            .filter(|q| q.file_id == file.id)
            .filter_map(Focus::target);
        match content {
            Content::Text(diff) => {
                simplified += usize::from(diff.simplified);
                for (side, hash) in file.refs().into_iter().enumerate() {
                    let bytes = hash
                        .map(|h| {
                            read_blob(&snap.folder, h)
                                .unwrap_or_else(|_| panic!("corrupted private copy"))
                        })
                        .unwrap_or_default();
                    let text = std::str::from_utf8(&bytes).expect("unexpected non-text");
                    assert!(
                        text.split_terminator('\n')
                            .eq(diff.text[side].iter().map(String::as_str))
                    );
                    assert!(text.ends_with('\n') == diff.final_lf[side]);
                    let mut original = 0;
                    for (row_idx, row) in diff.rows.iter().enumerate() {
                        if let Some(n) = row.lines[side] {
                            original += 1;
                            assert!(n == original && diff.locate(side, n) == Some(row_idx));
                            assert!(
                                row.spans[side]
                                    .iter()
                                    .all(|r| diff.text[side][n - 1].get(r.clone()).is_some())
                            );
                        }
                    }
                    assert!(original == diff.text[side].len());
                }
                for (side, line) in hints {
                    assert!(diff.locate(side, line).is_some());
                }
            }
            Content::Binary => assert!(hints.count() == 0),
        }
    }
    ui.read(|r, _| {
        assert!(r.session().confirmed.is_none() && r.session().read_file_ids.is_empty())
    });
    println!(
        "Reopened from private copy alone. All files, both sides, line mappings and targets OK. Simplified comparisons={simplified}. No confirmation, no reads."
    );
}

pub(super) async fn exercise(ui: &Ui) {
    match std::env::args().nth(2).as_deref() {
        Some("--draft-copy") => check_draft(ui, false).await,
        Some("--draft-reopen") => check_draft(ui, true).await,
        Some("--seed") => progress(ui, true).await,
        Some("--resume") => progress(ui, false).await,
        Some("--bench") => bench(ui).await,
        _ => {
            bench(ui).await;
            failures(ui).await;
            edges(ui).await;
        }
    }
}
