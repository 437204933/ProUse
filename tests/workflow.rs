use prouse::{model::*, session::*, storage::*};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
fn demo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/packages/demo")
}
fn setup() -> (TempDir, Store, Book) {
    let temp = TempDir::new().unwrap();
    let store = Store::new(temp.path().join("private"));
    let b = store.open(&demo()).unwrap();
    (temp, store, b)
}
fn id(book: &Book, name: &str) -> String {
    book.snapshot
        .manifest
        .files
        .iter()
        .find(|f| f.path() == name)
        .unwrap()
        .id
        .clone()
}
fn stats(s: &Session) -> [usize; 3] {
    let count = |n: usize| {
        s.plan().modules[n]
            .file_ids
            .iter()
            .filter(|f| s.read_file_ids.contains(*f))
            .count()
    };
    [count(0), count(1), s.read_file_ids.len()]
}
fn edit(temp: &TempDir) -> PathBuf {
    let output = temp.path().join("incoming");
    fs::create_dir_all(output.join("blobs")).unwrap();
    for f in fs::read_dir(demo().join("blobs")).unwrap() {
        let f = f.unwrap();
        fs::copy(f.path(), output.join("blobs").join(f.file_name())).unwrap();
    }
    fs::copy(demo().join("manifest.json"), output.join("manifest.json")).unwrap();
    output
}
fn write(p: &Path, m: &Manifest) {
    fs::write(p.join("manifest.json"), serde_json::to_vec(m).unwrap()).unwrap();
}
#[test]
fn module_checkboxes_only_check_nonempty_complete_sets() {
    assert_eq!(Mark::of(&[], &Ids::default()), Mark::None);
    for (read, total, mark, symbol) in [
        (0, 0, Mark::None, ""),
        (0, 1, Mark::None, ""),
        (1, 2, Mark::None, ""),
        (99, 100, Mark::None, ""),
        (1, 1, Mark::All, "✓"),
        (2, 2, Mark::All, "✓"),
    ] {
        let value = Mark::of_counts(read, total);
        assert_eq!(value, mark, "{read}/{total}");
        assert_eq!(value.symbol(), symbol);
    }
}

#[test]
fn a02_a05_a08_a09_entire_sequence() {
    let (_t, store, mut book) = setup();
    let timer = id(&book, "timer.ts");
    let c = book.session.draft.coverage(&book.snapshot);
    assert_eq!(
        (c.owners.len(), c.references, c.shared, c.missing.len()),
        (3, 4, 1, 0)
    );
    assert!(book.session.confirmed.is_none());
    assert_eq!(book.session.mode, Mode::Draft);
    book.commit().unwrap();
    let s = &mut book.session;
    let [a, b] = [0, 1].map(|n| s.plan().modules[n].file_ids.clone());
    let single = std::slice::from_ref(&timer);
    let mut data = vec![];
    for (key, row) in [("m-input", 7), ("m-retry", 48)] {
        s.select(key);
        let f = book.snapshot.file(&timer).unwrap();
        let Content::Text(code) = load_content(&book.snapshot.folder, f).unwrap() else {
            panic!()
        };
        assert_eq!(code.adjacent(code.rows.len() - 1, true), None);
        let q = &s.current().unwrap().focus[0];
        assert_eq!(q.file_id, timer);
        let (side, line) = q.target().unwrap();
        assert!(code.locate(side, line).is_some());
        data.push((code.text, q.question.clone(), line));
        s.save_position(&timer, row);
    }
    assert_eq!(data[0].0, data[1].0);
    assert_ne!(data[0].1, data[1].1);
    assert_ne!(data[0].2, data[1].2);
    assert_eq!(stats(s), [0, 0, 0]);
    s.select("m-input");
    assert_eq!(s.position(&timer), Some(7));
    s.toggle(single);
    assert_eq!(stats(s), [1, 1, 1]);
    let marks = |s: &Session| [&a, &b].map(|ids| Mark::of(ids, &s.read_file_ids));
    assert_eq!(marks(s), [Mark::None, Mark::None]);
    assert_eq!(Mark::of(single, &s.read_file_ids), Mark::All);
    let effect = s.effect(&a);
    assert!(effect.new_value);
    assert_eq!(effect.ids.len(), 1);
    assert!(!effect.ids.contains(&timer));
    s.toggle(&a);
    assert_eq!(stats(s), [2, 1, 2]);
    assert_eq!(marks(s), [Mark::All, Mark::None]);
    s.toggle(&b);
    assert_eq!(stats(s), [2, 2, 3]);
    assert_eq!(marks(s), [Mark::All, Mark::All]);
    let delta = s.toggle(&a);
    assert_eq!(delta.affected.len(), 2);
    assert_eq!(stats(s), [0, 1, 1]);
    assert_eq!(marks(s), [Mark::None, Mark::None]);
    s.undo();
    assert_eq!(stats(s), [2, 2, 3]);
    assert_eq!(marks(s), [Mark::All, Mark::All]);
    s.flat();
    assert_eq!(book.snapshot.sorted.len(), 3);
    assert_eq!(s.position(&timer), None);
    s.toggle(single);
    s.modules();
    assert_eq!(stats(s), [1, 1, 2]);
    s.select("m-retry");
    s.collapsed.insert("m-input".into());
    book.save().unwrap();
    let local = book.snapshot.folder.clone();
    drop(book);
    let b = store.open(&local).unwrap();
    assert_eq!(stats(&b.session), [1, 1, 2]);
    assert_eq!(marks(&b.session), [Mark::None, Mark::None]);
    assert_eq!(b.session.position(&timer), Some(48));
    assert!(b.session.collapsed.contains("m-input"));
    assert_eq!(b.session.selected, "m-retry");
    assert_eq!(b.session.mode, Mode::Modules);
    assert!(Selection::default().file.is_none());
    let reopened = store.open(&demo()).unwrap();
    assert_eq!(stats(&reopened.session), [1, 1, 2]);
    assert!(reopened.session.candidate.is_none());
}
#[test]
fn a03_a04_a14_batch_edit_and_reconfirm() {
    let (_t, store, mut book) = setup();
    let timer = id(&book, "timer.ts");
    let validate = id(&book, "validate.ts");
    let snapshot = &book.snapshot.clone();
    let s = &mut book.session;
    let raw = s.draft.clone();
    s.change(snapshot, |p| {
        p.modules[0].title = "本机输入".into();
        p.shift("m-input", 1)
    })
    .unwrap();
    assert_eq!(s.draft.modules[1].id, "m-input");
    s.undo();
    assert_eq!(s.draft, raw);
    s.redo();
    s.undo();
    let one = Ids::from([validate.clone()]);
    s.change(snapshot, |p| {
        p.transfer("m-input", "m-retry", &one, Transfer::Share)
    })
    .unwrap();
    assert_eq!(s.draft.coverage(snapshot).shared, 2);
    s.change(snapshot, |p| {
        p.transfer("m-input", "m-retry", &one, Transfer::Move)
    })
    .unwrap();
    assert_eq!(s.draft.coverage(snapshot).references, 4);
    s.change(snapshot, |p| {
        p.transfer("m-retry", "", &one, Transfer::Remove)
    })
    .unwrap();
    assert_eq!(s.draft.coverage(snapshot).missing, vec![validate.clone()]);
    assert!(s.confirm(snapshot).is_err());
    s.flat();
    assert_eq!(snapshot.sorted.len(), 3);
    s.adjust();
    assert_eq!(s.draft.coverage(snapshot).missing.len(), 1);
    s.change(snapshot, |p| {
        p.transfer("", "m-input", &one, Transfer::Move)
    })
    .unwrap();
    s.change(snapshot, |p| {
        *p = raw.clone();
        Ok(())
    })
    .unwrap();
    let split = Module {
        id: "extra".into(),
        title: "计时".into(),
        importance: "low".into(),
        ..Default::default()
    };
    s.change(snapshot, |p| {
        p.split(
            "m-input",
            split,
            &Ids::from([timer.clone()]),
            &Ids::from([timer.clone()]),
        )
    })
    .unwrap();
    assert_eq!(s.draft.coverage(snapshot).references, 5);
    let selection = Ids::from(["m-input".into(), "extra".into(), "m-retry".into()]);
    assert_eq!(s.draft.union_stats(&selection), (3, 1));
    s.change(snapshot, |p| {
        p.merge(
            &selection,
            Module {
                id: "merged".into(),
                title: "计时调度".into(),
                importance: "high".into(),
                ..Default::default()
            },
        )
    })
    .unwrap();
    assert_eq!(s.draft.modules[0].focus.len(), 4);
    assert_eq!(s.draft.modules.len(), 1);
    s.undo();
    s.undo();
    s.change(snapshot, |p| {
        p.transfer(
            "m-input",
            "m-retry",
            &Ids::from([timer.clone()]),
            Transfer::Move,
        )
    })
    .unwrap();
    let g = &s.draft.modules[0];
    assert!(g.missing());
    assert!(g.focus.iter().all(|q| q.file_id != timer));
    let wanted = s.draft.clone();
    book.commit().unwrap();
    assert_eq!(book.session.confirmed, Some(wanted.clone()));
    book.session.toggle(std::slice::from_ref(&timer));
    book.session.adjust();
    book.session
        .change(snapshot, |p| p.shift("m-input", 1))
        .unwrap();
    book.session.cancel();
    assert_eq!(book.session.confirmed, Some(wanted.clone()));
    assert_eq!(book.session.draft, wanted);
    book.session.adjust();
    book.session
        .change(snapshot, |p| p.shift("m-input", 1))
        .unwrap();
    let next = book.session.draft.clone();
    book.save().unwrap();
    let mut b = store.open(&demo()).unwrap();
    assert_eq!(b.session.mode, Mode::Draft);
    assert_eq!(b.session.draft, next);
    b.commit().unwrap();
    assert_eq!(b.session.confirmed, Some(next));
    assert!(b.session.read_file_ids.contains(&timer));
}
#[test]
fn a11_only_current_request_may_publish() {
    let mut current = Selection::default();
    for _ in 0..100 {
        let a = current.set(Some("A".into()));
        let b = current.set(Some("B".into()));
        let c = current.set(Some("C".into()));
        assert!(current.accepts(c));
        assert!(!current.accepts(a));
        assert!(!current.accepts(b));
        assert_eq!(current.file.as_deref(), Some("C"));
        current.set(None);
        assert!(!current.accepts(c));
    }
}
#[test]
fn a13_malformed_input_never_replaces_existing_progress() {
    let (t, store, mut b) = setup();
    b.commit().unwrap();
    b.session.toggle(&[id(&b, "timer.ts")]);
    b.save().unwrap();
    let p = edit(&t);
    let normal = b.snapshot.manifest.clone();
    for mutate in 0..9 {
        let mut m = normal.clone();
        match mutate {
            0 => m.schema_version = 8,
            1 => m.files[0].old_path = Some("../secret".into()),
            2 => m.files[0].after_ref = Some("/tmp/data".into()),
            3 => m.snapshot_id = "s-../".into(),
            4 => m.plan.modules[1].file_ids.push("unknown".into()),
            5 => m.files[0].new_path = Some("/absolute".into()),
            6 => m.files.clear(),
            7 => m.files.push(m.files[0].clone()),
            _ => m.plan.modules[0]
                .file_ids
                .push(normal.plan.modules[0].file_ids[0].clone()),
        }
        write(&p, &m);
        assert!(store.open(&p).is_err(), "mutation {mutate}");
    }
    let mut m = serde_json::to_value(&normal).unwrap();
    m["command"] = json!("forbidden");
    fs::write(p.join("manifest.json"), m.to_string()).unwrap();
    assert!(store.open(&p).is_err());
    write(&p, &normal);
    let blob = PathBuf::from("blobs").join(normal.files[0].before_ref.as_ref().unwrap());
    fs::write(p.join(&blob), "tampered").unwrap();
    assert!(store.open(&p).is_err());
    fs::remove_file(p.join(&blob)).unwrap();
    assert!(store.open(&p).is_err());
    symlink(demo().join(&blob), p.join(&blob)).unwrap();
    assert!(store.open(&p).is_err());
    fs::rename(p.join("blobs"), p.join("backup")).unwrap();
    symlink(demo().join("blobs"), p.join("blobs")).unwrap();
    assert!(store.open(&p).is_err());
    assert_eq!(store.open(&demo()).unwrap().session.read_file_ids.len(), 1);
    fs::write(b.snapshot.folder.join(&blob), "bad").unwrap();
    assert!(load_content(&b.snapshot.folder, &normal.files[0]).is_err());
    assert!(store.open(&b.snapshot.folder).is_err());
    let recovered = store.open(&demo()).unwrap();
    assert_eq!(recovered.session.read_file_ids.len(), 1);
    assert!(load_content(&recovered.snapshot.folder, &normal.files[0]).is_ok());
}
#[test]
fn candidate_is_quarantined_and_invalid_links_removed() {
    let (t, store, mut b) = setup();
    b.commit().unwrap();
    let src = edit(&t);
    let mut m = b.snapshot.manifest.clone();
    m.plan.modules[0].title = "候选边界".into();
    m.plan.modules[0].focus[0].line = Some(9000);
    m.plan.modules[1].focus[1].file_id = m.plan.modules[0].file_ids[0].clone();
    write(&src, &m);
    let mut next = store.open(&src).unwrap();
    assert!(next.session.candidate_is_stale());
    assert_eq!(next.session.confirmed, b.session.confirmed);
    assert_eq!(next.session.draft, b.session.draft);
    let plan = next.session.candidate.as_ref().unwrap();
    assert_eq!(plan.modules[0].focus[0].target(), None);
    assert_eq!(plan.modules[1].focus.len(), 1);
    // Even an explicit attempt to apply an older plan must not change the draft.
    assert!(next.session.accept_candidate(&next.snapshot).is_err());
    assert_eq!(next.session.mode, Mode::Modules);
    assert_eq!(next.session.draft, b.session.draft);
    assert_eq!(next.session.confirmed, b.session.confirmed);
    assert!(next.session.candidate.is_some());
    let copy = next.handoff().unwrap();
    assert!(copy.is_file());
}
#[test]
fn failed_commit_and_private_cleanup() {
    let (_t, store, mut b) = setup();
    b.commit().unwrap();
    let previous = b.session.confirmed.clone();
    b.session.adjust();
    b.session
        .change(&b.snapshot, |p| p.shift("m-input", 1))
        .unwrap();
    let saved = b.snapshot.folder.clone();
    b.snapshot.folder = saved.join("missing");
    assert!(b.commit().is_err());
    assert_eq!(b.session.confirmed, previous);
    assert_eq!(b.session.mode, Mode::Draft);
    let id = b.session.snapshot_id.clone();
    store.forget(&id, false).unwrap();
    assert!(saved.exists());
    assert!(store.recent().unwrap().is_empty());
    store.open(&demo()).unwrap();
    store.forget(&id, true).unwrap();
    assert!(!saved.exists());
    assert!(demo().join("manifest.json").exists());
}
#[test]
fn a12_special_files() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("sample");
    assert!(
        Command::new("python3")
            .args(["-B", "tools/samples.py"])
            .arg(&path)
            .args(["--kind", "edge"])
            .status()
            .unwrap()
            .success()
    );
    let b = Store::new(temp.path().join("private")).open(&path).unwrap();
    for f in &b.snapshot.manifest.files {
        match load_content(&b.snapshot.folder, f).unwrap() {
            Content::Binary => assert!(matches!(f.path(), "icon.bin" | "raw.dat")),
            Content::Text(c) => match f.path() {
                "one/name.ts" => assert!(c.rows[0].lines[0].is_none()),
                "two/name.ts" => assert_eq!(c.locate(0, 2), Some(1)),
                "new/place.md" => assert!(c.changes.is_empty()),
                "many/long.ts" => assert!(c.text[1][0].ends_with("新尾")),
                "empty.txt" => assert!(c.rows.is_empty()),
                "newline.js" => assert_eq!(c.changes, vec![0]),
                _ => assert!(!c.changes.is_empty()),
            },
        }
    }
}

#[test]
fn a15_explicit_flat_draft_and_optional_grouping() {
    let t = TempDir::new().unwrap();
    let src = t.path().join("flat");
    let result = Command::new("python3")
        .args(["-B", "tools/samples.py"])
        .arg(&src)
        .args(["--kind", "flat"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let store = Store::new(t.path().join("store"));
    let mut b = store.open(&src).unwrap();
    assert!(b.session.draft.prefer_flat);
    assert_eq!(b.session.mode, Mode::Draft);
    assert!(b.session.confirmed.is_none());
    assert!(b.commit().is_err());
    b.session.flat();
    let id = b.snapshot.sorted[0].clone();
    b.session.toggle(std::slice::from_ref(&id));
    b.save().unwrap();
    let mut again = store.open(&b.snapshot.folder).unwrap();
    assert_eq!(again.session.mode, Mode::Flat);
    assert!(again.session.read_file_ids.contains(&id));
    again.session.adjust();
    let all = again.snapshot.sorted.clone();
    again
        .session
        .change(&again.snapshot, |p| {
            p.modules.push(Module {
                id: "mine".into(),
                title: "手工划分".into(),
                importance: "medium".into(),
                file_ids: all,
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    assert!(!again.session.draft.prefer_flat);
    again.session.undo();
    assert!(again.session.draft.prefer_flat);
    again.session.redo();
    let exact = again.session.draft.clone();
    again.commit().unwrap();
    assert_eq!(again.session.confirmed, Some(exact));
    assert!(again.session.read_file_ids.contains(&id));
}

#[test]
fn handoff_roundtrip_does_not_edit_confirmed_plan() {
    let (temp, store, mut book) = setup();
    book.commit().unwrap();
    let file = id(&book, "timer.ts");
    book.session.toggle(std::slice::from_ref(&file));
    book.session.adjust();
    book.session
        .change(&book.snapshot, |p| {
            p.modules[0].title = "保留手工改名".into();
            p.modules[0].pending = true;
            p.modules[0].reason.clear();
            Ok(())
        })
        .unwrap();
    book.save().unwrap();
    let base = book.handoff().unwrap();
    let before = fs::read(&base).unwrap();
    let mut next = book.session.draft.clone();
    next.parent_revision = Some(next.revision);
    next.revision += 1;
    next.modules[0].reason = "旧任务延迟完成会覆盖新结果。".into();
    next.modules[0].pending = false;
    let plan = temp.path().join("update.json");
    fs::write(&plan, serde_json::to_vec(&next).unwrap()).unwrap();
    let candidate = temp.path().join("candidate");
    let status = Command::new("python3")
        .args(["-B", "skills/prouse/scripts/pack.py", "revise"])
        .args([&base, &plan, &candidate])
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert_eq!(before, fs::read(&base).unwrap());
    let mut reopened = store.open(&candidate).unwrap();
    assert_eq!(reopened.session.confirmed, book.session.confirmed);
    assert_eq!(reopened.session.draft, book.session.draft);
    assert!(!reopened.session.candidate_is_stale());
    assert_eq!(reopened.session.candidate.as_ref(), Some(&next));
    reopened
        .session
        .accept_candidate(&reopened.snapshot)
        .unwrap();
    assert_eq!(reopened.session.draft.modules, next.modules);
    assert_eq!(reopened.session.mode, Mode::Draft);
    assert_eq!(reopened.session.confirmed, book.session.confirmed);
    assert!(reopened.session.read_file_ids.contains(&file));
    reopened.session.cancel();
    assert_eq!(reopened.session.mode, Mode::Modules);
    assert_eq!(reopened.session.confirmed, book.session.confirmed);
}

#[test]
fn late_candidate_does_not_replace_newer_edits() {
    let (_t, store, mut book) = setup();
    book.commit().unwrap();
    let confirmed = book.session.confirmed.clone();
    let mut candidate = book.session.draft.clone();
    candidate.parent_revision = Some(candidate.revision);
    candidate.revision += 1;
    candidate.modules[0].purpose = "补充之前生成的说明".into();
    book.session.adjust();
    book.session
        .change(&book.snapshot, |p| {
            p.modules[1].title = "新的手工标题".into();
            Ok(())
        })
        .unwrap();
    let latest = book.session.draft.clone();
    book.session.receive(candidate.clone());
    assert!(book.session.candidate_is_stale());
    assert!(book.session.accept_candidate(&book.snapshot).is_err());
    book.save().unwrap();
    let mut again = store.open(&book.snapshot.folder).unwrap();
    assert_eq!(again.session.candidate.as_ref(), Some(&candidate));
    assert_eq!(again.session.draft, latest);
    assert_eq!(again.session.confirmed, confirmed);
    candidate.revision += 20;
    again.session.receive(candidate);
    assert!(again.session.candidate_is_stale());
    assert!(again.session.accept_candidate(&again.snapshot).is_err());
    assert_eq!(again.session.draft, latest);
    let mut unlinked = latest.clone();
    unlinked.parent_revision = None;
    unlinked.revision += 2;
    again.session.receive(unlinked);
    assert!(again.session.candidate_is_stale());
    assert!(again.session.accept_candidate(&again.snapshot).is_err());
    let mut fresh = latest.clone();
    fresh.parent_revision = Some(latest.revision);
    fresh.revision += 1;
    fresh.modules[0].reason = "本次补充的理由".into();
    again.session.receive(fresh.clone());
    assert!(!again.session.candidate_is_stale());
    again.session.accept_candidate(&again.snapshot).unwrap();
    assert_eq!(again.session.draft.modules, fresh.modules);
    again.session.undo();
    assert_eq!(again.session.draft, latest);
    assert_eq!(again.session.confirmed, confirmed);
}

#[test]
fn no_original_package_required_after_import() {
    let temp = TempDir::new().unwrap();
    let input = edit(&temp);
    let store = Store::new(temp.path().join("store"));
    let book = store.open(&input).unwrap();
    let saved = book.snapshot.folder.clone();
    let raw = fs::read(input.join("manifest.json")).unwrap();
    let manifest: Manifest = serde_json::from_slice(&raw).unwrap();
    fs::remove_dir_all(&input).unwrap();
    drop(book);
    let again = store.open(&saved.join("manifest.json")).unwrap();
    assert!(again.session.confirmed.is_none());
    assert_eq!(again.session.mode, Mode::Draft);
    for file in &manifest.files {
        assert!(load_content(&saved, file).is_ok());
    }
    assert_eq!(again.session.draft, manifest.plan);
}

// Use the demo's synthetic bytes with additional file IDs. Both persisted
// plans and the original package must stay complete while the view narrows.
fn scope_book() -> (TempDir, Store, Book) {
    let temp = TempDir::new().unwrap();
    let store = Store::new(temp.path().join("reader"));
    let input = edit(&temp);
    let mut manifest: Manifest =
        serde_json::from_slice(&fs::read(input.join("manifest.json")).unwrap()).unwrap();
    let mut excluded = vec![];
    for path in ["src/validator.SPEC.ts", "docs/guide.md"] {
        let mut f = manifest.files[0].clone();
        f.old_path = Some(path.into());
        f.new_path = Some(path.into());
        f.kind = "modified".into();
        f.id = f.key();
        excluded.push(f.id.clone());
        manifest.files.push(f);
    }
    manifest.plan.modules[0].file_ids.extend(excluded.clone());
    manifest.plan.modules.insert(
        0,
        Module {
            id: "hidden".into(),
            title: "仅测试与文档".into(),
            importance: "low".into(),
            file_ids: excluded,
            ..Module::default()
        },
    );
    manifest.snapshot_id = manifest.key();
    write(&input, &manifest);
    let book = store.open(&input).unwrap();
    (temp, store, book)
}

#[test]
fn scope_is_reversible_and_keeps_validation_global() {
    let (temp, store, mut book) = scope_book();
    let original = book.snapshot.manifest.clone();
    let snap = &book.snapshot;
    let s = &mut book.session;
    assert_eq!(s.key(), "m-input");
    let c = s.plan().coverage_in(snap, s.scope(snap));
    assert_eq!((c.owners.len(), c.references, c.shared), (3, 4, 1));
    let full = s.plan().coverage(snap);
    assert_eq!((full.owners.len(), full.references, full.shared), (5, 8, 3));
    assert!(s.mark_targets(snap, FLAT).is_empty());
    let hidden = s.draft.group("hidden").unwrap().file_ids.clone();
    s.draft.modules[0].file_ids.clear();
    assert!(s.scope(snap).show_group(&s.draft.modules[0]));
    assert!(s.confirm(snap).is_err());
    s.draft.modules.remove(0);
    s.draft.modules[0]
        .file_ids
        .retain(|id| !hidden.contains(id));
    assert!(s.draft.coverage_in(snap, s.scope(snap)).missing.is_empty());
    assert!(s.confirm(snap).is_err());
    s.draft = original.plan.clone();
    book.commit().unwrap();
    assert_eq!(book.session.confirmed.as_ref(), Some(&original.plan));
    assert_eq!(book.session.key(), "m-input");
    let snap = &book.snapshot;
    let s = &mut book.session;
    assert!(s.mark_targets(snap, "hidden").is_empty());
    let files = s.mark_targets(snap, "m-input");
    assert_eq!(files.len(), 2);
    s.toggle(&files);
    assert_eq!(Mark::of(&files, &s.read_file_ids), Mark::All);
    let other = s.mark_targets(snap, "m-retry");
    assert_eq!(s.scope(snap).progress(&other, &s.read_file_ids), (1, 2));
    assert_eq!(Mark::of(&other, &s.read_file_ids), Mark::None);
    assert_eq!(
        s.scope(snap).progress(&snap.sorted, &s.read_file_ids),
        (2, 3)
    );
    s.flat();
    let all = s.mark_targets(snap, FLAT);
    assert_eq!(all.len(), 3);
    s.toggle(&all);
    assert!(s.can_undo_in(s.scope(snap)));
    assert_eq!(s.read_file_ids.len(), 3);
    s.undo();
    s.features_only = false;
    s.toggle(&hidden);
    s.save_position(&hidden[0], 5);
    s.features_only = true;
    assert!(!s.can_undo_in(s.scope(snap)));
    assert_eq!(
        s.scope(snap).progress(&snap.sorted, &s.read_file_ids),
        (2, 3)
    );
    s.toggle(&all);
    s.toggle(&all);
    assert_eq!(s.read_file_ids, Ids::from_iter(hidden));
    s.features_only = false;
    assert_eq!(
        s.scope(snap).progress(&snap.sorted, &s.read_file_ids),
        (2, 5)
    );
    book.save().unwrap();
    let resumed = store.open(&temp.path().join("incoming")).unwrap();
    assert_eq!(resumed.session, book.session);
    assert_eq!(resumed.snapshot.manifest, original);
    assert!(!resumed.session.scope(&resumed.snapshot).active());
    assert_eq!(
        resumed.session.mark_targets(&resumed.snapshot, FLAT).len(),
        5
    );
}

#[test]
fn existing_session_gains_a_scope_without_rewriting_its_history() {
    let (_temp, store, mut book) = scope_book();
    let test = id(&book, "src/validator.SPEC.ts");
    book.commit().unwrap();
    let s = &mut book.session;
    s.features_only = false;
    s.select("hidden");
    s.save_position(&test, 4);
    s.toggle(std::slice::from_ref(&test));
    let mut saved = serde_json::to_value(&s).unwrap();
    saved
        .as_object_mut()
        .unwrap()
        .remove("featuresOnly")
        .unwrap();
    let root = &book.snapshot.folder;
    fs::write(
        root.join("session.json"),
        serde_json::to_vec(&saved).unwrap(),
    )
    .unwrap();
    let mut reopened = store.open(root).unwrap();
    let snap = &reopened.snapshot;
    let restored = &mut reopened.session;
    assert!(restored.scope(snap).active());
    assert_eq!(restored.key(), "m-input");
    assert_eq!(
        restored
            .scope(snap)
            .progress(&snap.sorted, &restored.read_file_ids),
        (0, 3)
    );
    assert_eq!(restored.confirmed, s.confirmed);
    restored.features_only = false;
    restored.align_scope(snap);
    assert_eq!(restored.key(), "hidden");
    assert_eq!(restored.position(&test), Some(4));
    assert_eq!(restored.read_file_ids, s.read_file_ids);
    assert!(restored.can_undo_in(restored.scope(snap)));
    restored.undo();
    assert!(restored.read_file_ids.is_empty());
}

#[test]
fn a_new_choice_or_new_plan_supersedes_a_temporarily_hidden_group() {
    let (_temp, _store, mut book) = scope_book();
    let snap = &book.snapshot;
    let s = &mut book.session;
    let mut candidate = s.draft.clone();
    candidate.parent_revision = Some(s.draft.revision);
    candidate.revision += 1;
    candidate.modules[1].id = "revised".into();
    s.receive(candidate);
    s.accept_candidate(snap).unwrap();
    assert_eq!(s.key(), "revised");
    s.features_only = false;
    s.align_scope(snap);
    assert_eq!(s.key(), "revised");
    s.select("hidden");
    s.features_only = true;
    s.align_scope(snap);
    assert_eq!(s.key(), "revised");
    s.select("m-retry");
    s.features_only = false;
    s.align_scope(snap);
    assert_eq!(s.key(), "m-retry");
}

#[test]
fn an_older_import_cannot_evict_a_reviewable_candidate() {
    let (_dir, _store, mut book) = setup();
    let s = &mut book.session;
    let mut good = s.draft.clone();
    good.parent_revision = Some(good.revision);
    good.revision += 2;
    s.receive(good.clone());
    for (parent, revision) in [
        (None, good.revision + 1),
        (good.parent_revision, good.revision - 1),
    ] {
        let mut other = good.clone();
        other.parent_revision = parent;
        other.revision = revision;
        other.modules[0].purpose = "早期草案".into();
        s.receive(other);
        assert_eq!(s.candidate.as_ref(), Some(&good));
        assert!(!s.candidate_is_stale());
    }
    s.accept_candidate(&book.snapshot).unwrap();
}

#[test]
fn preserve_pending_symbol_and_flat_mode_across_another_adjustment() {
    let (_dir, _store, mut b) = setup();
    let s = &mut b.session;
    s.confirm(&b.snapshot).unwrap();
    s.adjust();
    s.change(&b.snapshot, |d| {
        let q = &mut d.modules[0].focus[0];
        q.symbol = Some("validateInput".into());
        q.side = None;
        q.line = None;
        Ok(())
    })
    .unwrap();
    s.flat();
    let edited = s.draft.clone();
    assert!(edited.modules[0].pending);
    assert_eq!(
        edited.modules[0].focus[0].symbol.as_deref(),
        Some("validateInput")
    );
    s.adjust();
    s.change(&b.snapshot, |d| {
        d.modules[0].title = "临时".into();
        Ok(())
    })
    .unwrap();
    s.cancel();
    assert_eq!(s.mode, Mode::Flat);
    assert_eq!(s.draft, edited);
    assert!(s.confirmed.is_some());
}

#[test]
fn old_confirmed_titles_remain_readable_but_invalid_coverage_does_not() {
    let (_dir, _store, mut b) = setup();
    let s = &mut b.session;
    s.confirm(&b.snapshot).unwrap();
    for title in ["双向\u{fe0f}", " 原有标题 ", "..."] {
        let confirmed = s.confirmed.as_mut().unwrap();
        confirmed.modules[0].title = title.into();
        assert!(!confirmed.errors(&b.snapshot).is_empty());
        s.validate(&b.snapshot).unwrap();
        assert_eq!(s.confirmed.as_ref().unwrap().modules[0].title, title);
    }
    s.confirmed.as_mut().unwrap().modules[0].file_ids.clear();
    assert!(s.validate(&b.snapshot).is_err());
}

#[test]
fn checks_follow_their_primary_file_on_move_and_split() {
    let (_dir, _store, book) = setup();
    let mut p = book.session.draft;
    let owner = p.modules[0].id.clone();
    let other = p.modules[1].id.clone();
    let f = p.modules[0].file_ids[0].clone();
    let related = p.modules[0].file_ids[1].clone();
    p.modules[0].focus = vec![Focus {
        id: "q-1".into(),
        question: "切换时保留输入吗？".into(),
        file_id: f.clone(),
        related_file_ids: vec![related.clone()],
        ..Default::default()
    }];
    p.modules[0].shared_reasons.insert(f.clone(), "输入".into());
    let mut split = p.clone();
    let mut moved = Ids::new();
    moved.insert(f.clone());
    p.transfer(&owner, &other, &moved, Transfer::Move).unwrap();
    p.validate_refs(&book.snapshot).unwrap();
    assert!(p.group(&owner).unwrap().focus.is_empty());
    let target = p.group(&other).unwrap();
    assert!(
        target
            .focus
            .iter()
            .any(|q| q.question == "切换时保留输入吗？")
    );
    assert!(target.shared_reasons[&f].contains("输入"));
    let fresh = Module {
        id: "new".into(),
        title: "单独检查".into(),
        importance: "high".into(),
        ..Default::default()
    };
    split.split(&owner, fresh, &moved, &Ids::new()).unwrap();
    split.validate_refs(&book.snapshot).unwrap();
    let q = &split.group("new").unwrap().focus[0];
    assert_eq!(q.file_id, f);
    assert!(q.related_file_ids.is_empty());
}

#[test]
fn assigning_one_file_keeps_the_unassigned_panel_until_empty() {
    let (_temp, _store, mut b) = setup();
    let a = Ids::from([id(&b, "validate.ts")]);
    let c = Ids::from([id(&b, "retry.ts")]);
    let (s, snap) = (&mut b.session, &b.snapshot);
    s.change(snap, |p| {
        p.transfer("m-input", "", &a, Transfer::Remove)?;
        p.transfer("m-retry", "", &c, Transfer::Remove)
    })
    .unwrap();
    s.select("");
    assert_eq!(s.draft.coverage(snap).missing.len(), 2);
    s.change(snap, |p| p.transfer("", "m-input", &a, Transfer::Move))
        .unwrap();
    assert!(s.selected.is_empty());
    s.undo();
    s.align_scope(snap);
    assert!(s.selected.is_empty());
    s.redo();
    s.align_scope(snap);
    assert!(s.selected.is_empty());
    s.change(snap, |p| p.transfer("", "m-retry", &c, Transfer::Move))
        .unwrap();
    assert!(s.draft.coverage(snap).missing.is_empty());
    assert!(s.current().is_some());
}

#[test]
fn broken_checkpoint_structure_never_becomes_an_applicable_revision() {
    let (tmp, store, b) = setup();
    let src = edit(&tmp);
    let mut clean = b.snapshot.manifest.clone();
    clean.plan.parent_revision = Some(b.session.draft.revision);
    clean.plan.revision += 1;
    let before = fs::read(b.snapshot.folder.join("session.json")).unwrap();
    let invalid = Store::new(tmp.path().join("other"));
    for i in 0..5 {
        let mut m = clean.clone();
        let q = &mut m.plan.modules[0].focus;
        match i {
            0 => q[1].id = q[0].id.clone(),
            1 => q[0].file_id = id(&b, "retry.ts"),
            2 => q[0].question = "  ".into(),
            3 => q[0].id = "../q".into(),
            _ => q[0].related_file_ids = vec![q[0].file_id.clone()],
        }
        write(&src, &m);
        assert!(store.open(&src).is_err());
        assert!(invalid.open(&src).is_err());
        assert_eq!(
            fs::read(b.snapshot.folder.join("session.json")).unwrap(),
            before
        );
    }
    write(&src, &clean);
    assert!(store.open(&src).unwrap().session.candidate.is_some());
    assert!(invalid.open(&src).is_ok());
}

#[test]
fn deleting_the_same_checkpoint_twice_never_removes_a_neighbor() {
    let (_dir, _store, mut b) = setup();
    let group = &mut b.session.draft.modules[0];
    let first = group.focus[0].id.clone();
    let second = group.focus[1].id.clone();
    group.remove_check(&first).unwrap();
    assert!(group.pending && group.remove_check(&first).is_err());
    assert_eq!(group.focus[0].id, second);
}

#[test]
fn excessive_or_linked_manifests_leave_progress_untouched() {
    let (tmp, store, b) = setup();
    let src = edit(&tmp);
    let input = src.join("manifest.json");
    let prior = fs::read(b.snapshot.folder.join("session.json")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&input)
        .unwrap()
        .set_len(32 * 1024 * 1024 + 1)
        .unwrap();
    assert!(store.open(&src).is_err());
    fs::remove_file(&input).unwrap();
    symlink(demo().join("manifest.json"), &input).unwrap();
    assert!(store.open(&src).is_err());
    assert_eq!(
        fs::read(b.snapshot.folder.join("session.json")).unwrap(),
        prior
    );
}
