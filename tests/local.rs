//! The application consumes the actual path draft from the Python producer.
use prouse::{
    model::*,
    session::Mode,
    storage::Store,
    workspace::{Start, discover},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

fn create() -> (TempDir, Store, PathBuf, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap().join("project");
    let portable = t.path().join("portable");
    for (output, kind) in [(&root, "project"), (&portable, "workspace")] {
        let result = Command::new("python3")
            .args(["-B", "tools/samples.py"])
            .arg(output)
            .args(["--kind", kind])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let store = Store::new(t.path().join("library"));
    (t, store, root.join(".prouse/search"), portable)
}

fn raw(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap()
}
fn change(dir: &Path, value: &Value) {
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(value).unwrap(),
    )
    .unwrap();
}
fn root(dir: &Path) -> &Path {
    dir.ancestors().nth(2).unwrap()
}
fn target(dir: &Path) -> PathBuf {
    root(dir).join("src/search/index.ts")
}

#[test]
fn directories_are_discovered_and_both_transports_resume_the_same_review() {
    let (_t, store, p, portable) = create();
    assert!(!p.join("blobs").exists());
    assert_eq!(raw(&p)["schemaVersion"], 2);
    assert!(
        matches!(discover(root(&p)).unwrap(),Start::Package(path,Some(workspace)) if path==p&&workspace==root(&p))
    );
    let mut b = store.open(&p).unwrap();
    let m: Manifest = serde_json::from_value(raw(&portable)).unwrap();
    assert_eq!(m, b.snapshot.manifest);
    assert_eq!(b.session.mode, Mode::Draft);
    for entry in &m.files {
        for h in entry.refs().into_iter().flatten() {
            assert_eq!(
                read_blob(&b.snapshot.folder, h).unwrap(),
                read_blob(&portable, h).unwrap()
            );
        }
        load_content(&b.snapshot.folder, entry).unwrap();
    }
    let id = m.files[0].id.clone();
    b.commit().unwrap();
    b.session.toggle(std::slice::from_ref(&id));
    b.save().unwrap();
    let b = store.open(&portable).unwrap();
    assert!(b.session.read_file_ids.contains(&id));
    assert_eq!(b.session.mode, Mode::Modules);
    fs::write(target(&p), "different version").unwrap();
    let b = store.open(&p).unwrap();
    assert!(b.session.read_file_ids.contains(&id));
    let saved = b.snapshot.folder.clone();
    // Losing the checkout after import cannot change the approved version.
    fs::remove_dir_all(root(&p)).unwrap();
    let offline = store.open(&saved).unwrap();
    assert!(offline.session.read_file_ids.contains(&id));
    assert_eq!(offline.snapshot.manifest, m);
    assert_eq!(store.recent().unwrap().len(), 1);
}

#[test]
fn first_import_refuses_edits_and_symlink_redirects_without_registering_a_book() {
    let (t, store, p, _) = create();
    let file = target(&p);
    let original = fs::read(&file).unwrap();
    fs::write(&file, "other branch").unwrap();
    assert!(store.open(&p).is_err());
    assert!(store.recent().unwrap().is_empty());
    let elsewhere = t.path().join("outside");
    fs::write(&elsewhere, &original).unwrap();
    fs::remove_file(&file).unwrap();
    symlink(&elsewhere, &file).unwrap();
    assert!(store.open(&p).is_err());
    fs::remove_file(&file).unwrap();
    fs::write(&file, &original).unwrap();
    let dir = file.parent().unwrap();
    let moved = t.path().join("moved");
    fs::rename(dir, &moved).unwrap();
    symlink(&moved, dir).unwrap();
    assert!(store.open(&p).is_err());
    fs::remove_file(dir).unwrap();
    fs::rename(moved, dir).unwrap();
    assert!(store.recent().unwrap().is_empty());
    assert!(store.open(&p).is_ok());
}

#[test]
fn corrupt_basis_and_foreign_folders_are_rejected() {
    let (t, store, p, _) = create();
    let file = p.join("basis.bin");
    let data = fs::read(&file).unwrap();
    let mut mismatch = data.clone();
    mismatch[0] ^= 1;
    for bad in [
        &data[1..],
        &mismatch,
        [&data[..], b"extra"].concat().as_slice(),
    ] {
        fs::write(&file, bad).unwrap();
        assert!(store.open(&p).is_err());
    }
    let link = t.path().join("linked");
    fs::write(&link, &data).unwrap();
    fs::remove_file(&file).unwrap();
    symlink(&link, &file).unwrap();
    assert!(store.open(&p).is_err());
    fs::remove_file(&file).unwrap();
    fs::write(&file, &data).unwrap();
    let other = root(&p).join("output");
    fs::rename(&p, &other).unwrap();
    assert!(matches!(discover(&other).unwrap(), Start::Package(_, None)));
    assert!(store.open(&other).is_err());
    assert!(store.recent().unwrap().is_empty());
}

#[test]
fn malformed_indexes_cannot_inject_path_or_plan_choices() {
    let (_t, store, p, _) = create();
    let good = raw(&p);
    for (ptr, value) in [
        ("/files/0/path", json!("../source")),
        ("/files/0/path", json!("/etc/hosts")),
        ("/files/0/path", json!(".git/config")),
        ("/plan/modules/0/fileIds/0", json!("00")),
        ("/plan/modules/0/fileIds/0", json!("9912312")),
        ("/files/0/before/1", json!(u64::MAX)),
        ("/files/0/after/0", json!("wrong")),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(ptr).unwrap() = value;
        change(&p, &bad);
        assert!(store.open(&p).is_err(), "{ptr}");
    }
    assert!(store.recent().unwrap().is_empty());
    change(&p, &good);
    store.open(&p).unwrap();
}

#[test]
fn additions_and_pure_renames_need_a_manifest_only() {
    let t = tempfile::tempdir().unwrap();
    let project = t.path().canonicalize().unwrap().join("project");
    let base = t.path().join("previous");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&base).unwrap();
    fs::write(base.join("moved.ts"), b"moved\n").unwrap();
    fs::write(project.join("now.ts"), b"moved\n").unwrap();
    fs::write(project.join("new.ts"), b"new\n").unwrap();
    let spec = json!({"title":"Search","beforeLabel":"baseline","files":[{"oldPath":"moved.ts","newPath":"now.ts"},{"newPath":"new.ts"}],
        "features":[{"title":"Search","summary":"Show search hits","files":["now.ts","new.ts"]}]});
    let input = t.path().join("plan.json");
    fs::write(&input, serde_json::to_vec(&spec).unwrap()).unwrap();
    let out = project.join(".prouse/direct");
    let result = Command::new("python3")
        .args(["-B", "skills/prouse/scripts/workspace.py"])
        .arg(input)
        .arg(&out)
        .arg("--before-dir")
        .arg(base)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    fs::write(out.join("basis.bin"), b"unexpected").unwrap();
    let store = Store::new(t.path().join("library"));
    assert!(store.open(&out).is_err());
    fs::remove_file(out.join("basis.bin")).unwrap();
    let book = store.open(&out).unwrap();
    assert_eq!(book.snapshot.manifest.files[0].status(), "仅重命名");
    assert_eq!(book.snapshot.manifest.files[1].status(), "新增");
    assert!(book.session.confirmed.is_none());
}

#[test]
fn cached_drafts_keep_their_read_state_and_receive_only_a_candidate() {
    let (_t, store, p, _) = create();
    let mut book = store.open(&p).unwrap();
    let id = book.snapshot.manifest.files[0].id.clone();
    book.commit().unwrap();
    book.session.toggle(std::slice::from_ref(&id));
    book.save().unwrap();
    let original = book.session.draft.clone();
    let mut draft = raw(&p);
    draft["plan"]["parentRevision"] = json!(original.revision);
    draft["plan"]["revision"] = json!(original.revision + 1);
    change(&p, &draft);
    fs::remove_file(p.join("basis.bin")).unwrap();
    fs::remove_file(target(&p)).unwrap();
    for path in [&p, &book.snapshot.folder] {
        let open = store.open(path).unwrap();
        assert_eq!(open.session.mode, Mode::Modules);
        assert_eq!(open.session.draft, original);
        assert!(open.session.read_file_ids.contains(&id));
        assert_eq!(
            open.session.candidate.unwrap().revision,
            original.revision + 1
        );
    }
}

#[test]
fn limit_supplement_allocations_and_diagnose_incomplete_packages() {
    let (_t, store, p, portable) = create();
    let mut draft = raw(&p);
    let n = 64 * 1024 * 1024 + 1;
    draft["files"][0]["before"][1] = json!(n);
    change(&p, &draft);
    fs::File::create(p.join("basis.bin"))
        .unwrap()
        .set_len(n)
        .unwrap();
    let error = store.open(&p).err().unwrap();
    assert!(format!("{error:#}").contains("补充数据段过大"));
    fs::remove_dir_all(portable.join("blobs")).unwrap();
    assert!(matches!(
        discover(&portable).unwrap(),
        Start::Package(_, None)
    ));
    assert!(store.open(&portable).is_err());
    assert!(store.recent().unwrap().is_empty());
}

#[test]
fn reject_ambiguous_containers_and_broad_workspace_roots() {
    let (t, _store, p, _) = create();
    let moved = root(&p).join(".ProUse");
    let scratch = root(&p).join("change-spelling");
    fs::rename(p.parent().unwrap(), &scratch).unwrap();
    fs::rename(&scratch, &moved).unwrap();
    assert!(
        fs::read_dir(root(&p))
            .unwrap()
            .any(|e| e.unwrap().file_name() == ".ProUse")
    );
    assert!(discover(root(&p)).is_err());
    if p.exists() {
        assert!(discover(&p).is_err());
    }
    assert!(_store.open(&p).is_err());
    assert!(discover(&moved).is_err());
    assert!(discover(&moved.join("search")).is_err());
    assert!(discover(std::env::temp_dir().as_path()).is_err());
    assert!(matches!(discover(t.path()).unwrap(), Start::Workspace(_)));
}

#[test]
fn named_drafts_and_legacy_flat_manifests_open_unambiguously() {
    let (_t, store, p, portable) = create();
    assert!(discover(&p.join("..")).is_err());
    let other = p.with_file_name("blobs");
    fs::rename(&p, &other).unwrap();
    assert!(matches!(discover(root(&p)).unwrap(), Start::Package(x, _) if x == other));
    store.open(&other).unwrap();
    fs::rename(&other, &p).unwrap();
    let flat = p.parent().unwrap();
    for name in ["manifest.json", "blobs"] {
        fs::rename(portable.join(name), flat.join(name)).unwrap();
    }
    let original = flat.join("manifest.json");
    assert!(
        matches!(discover(&original).unwrap(), Start::Package(x, Some(r)) if x==original && r == root(&p))
    );
    assert!(
        matches!(discover(flat).unwrap(), Start::Workspace(d) if d.entries.len()==2 && d.invalid==0)
    );
}

#[test]
fn expanded_id_budget_is_checked_before_loading_the_source_files() {
    let (_t, store, p, _) = create();
    let mut draft = raw(&p);
    draft["plan"]["modules"][0]["fileIds"] = json!(vec!["0"; 32 * 1024 * 1024 / 66 + 1]);
    change(&p, &draft);
    let error = store.open(&p).err().unwrap();
    assert!(format!("{error:#}").contains("展开后超过"));
    assert!(store.recent().unwrap().is_empty());
}

#[test]
fn cached_identical_draft_does_not_replace_the_session_file() {
    use std::os::unix::fs::MetadataExt;
    let (_t, store, p, _) = create();
    let first = store.open(&p).unwrap();
    let file = first.snapshot.folder.join("session.json");
    store.open(&p).unwrap();
    let original = fs::File::open(&file).unwrap();
    let state = fs::read(&file).unwrap();
    store.open(&p).unwrap();
    assert_eq!(
        original.metadata().unwrap().ino(),
        fs::metadata(&file).unwrap().ino()
    );
    assert_eq!(state, fs::read(file).unwrap());
}

#[test]
fn explicit_manifest_takes_priority_over_workspace_discovery() {
    let (_t, store, p, portable) = create();
    for name in ["manifest.json", "blobs"] {
        fs::rename(portable.join(name), root(&p).join(name)).unwrap();
    }
    let direct = root(&p).join("manifest.json");
    assert!(matches!(discover(&direct).unwrap(), Start::Package(x, None) if x == direct));
    store.open(&direct).unwrap();
    assert!(matches!(discover(root(&p)).unwrap(), Start::Package(x, Some(_)) if x == p));
}

#[test]
fn cached_repairs_restore_missing_bytes_but_leave_links_untouched() {
    let (t, store, p, _) = create();
    let first = store.open(&p).unwrap();
    let folder = &first.snapshot.folder;
    let path = folder
        .join("blobs")
        .join(first.snapshot.details.keys().next().unwrap());
    let progress = fs::read(folder.join("session.json")).unwrap();
    let original = fs::read(&path).unwrap();
    let elsewhere = t.path().join("unrelated");
    fs::remove_file(&path).unwrap();
    symlink(&elsewhere, &path).unwrap();
    for exists in [false, true] {
        if exists {
            fs::write(&elsewhere, b"outside").unwrap();
        }
        let error = store.open(&p).err().unwrap();
        assert!(format!("{error:#}").contains("符号链接"));
        assert!(path.is_symlink());
        assert_eq!(fs::read(folder.join("session.json")).unwrap(), progress);
        assert_eq!(elsewhere.exists(), exists);
    }
    assert_eq!(fs::read(elsewhere).unwrap(), b"outside");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let error = store.open(&p).err().unwrap();
    assert!(format!("{error:#}").contains("本机内容位置异常"));
    fs::remove_dir(&path).unwrap();
    store.open(&p).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, b"broken content").unwrap();
    store.open(&p).unwrap();
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn category_subfolders_discover_open_and_persist_in_store() {
    use std::os::unix::fs::DirBuilderExt;
    let (_t, store, p, _) = create();
    let project = root(&p).to_owned();
    let cat_dir = project.join(".prouse/搜索功能");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&cat_dir)
        .unwrap();
    let nested = cat_dir.join("local-diff");
    fs::rename(&p, &nested).unwrap();

    assert_eq!(
        prouse::workspace::inferred_category(&nested).as_deref(),
        Some("搜索功能")
    );
    let found = prouse::workspace::drafts(&project).unwrap();
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.invalid, 0);
    assert_eq!(found.entries[0].category.as_deref(), Some("搜索功能"));

    // Selecting either project root or .prouse/<category> opens the single categorized draft.
    assert!(
        matches!(discover(&project).unwrap(), Start::Package(x, Some(r)) if x == nested && r == project.canonicalize().unwrap())
    );
    assert!(
        matches!(discover(&cat_dir).unwrap(), Start::Package(x, Some(r)) if x == nested && r == project.canonicalize().unwrap())
    );

    let book = store.open(&nested).unwrap();
    let sid = &book.snapshot.manifest.snapshot_id;
    store.set_category(sid, Some("搜索功能")).unwrap();
    assert_eq!(
        store.categories().unwrap().get(sid).map(String::as_str),
        Some("搜索功能")
    );
    store.forget(sid, true).unwrap();
    assert!(store.categories().unwrap().is_empty());
}

#[test]
fn delete_draft_validates_boundary_cleans_empty_category_and_keeps_siblings() {
    use std::os::unix::fs::DirBuilderExt;
    let (_t, store, p, _) = create();
    let project = root(&p).to_owned();
    let cat_dir = project.join(".prouse/资料库");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&cat_dir)
        .unwrap();
    let target = cat_dir.join("draft-a");
    fs::rename(&p, &target).unwrap();

    let mut book = store.open(&target).unwrap();
    let sid = book.snapshot.manifest.snapshot_id.clone();
    book.session.workspace = Some(project.clone());
    book.save().unwrap();
    assert_eq!(
        store.workspace_of(&sid).as_deref(),
        Some(project.as_path())
    );
    assert_eq!(
        prouse::workspace::find_draft(&project, &sid).as_deref(),
        Some(target.as_path())
    );
    assert_eq!(
        prouse::workspace::draft_label(&target),
        ".prouse/资料库/draft-a"
    );

    // Reject container root, non-.prouse folder, parent traversal, and mismatched snapshot ID.
    assert!(prouse::workspace::delete_draft(&project.join(".prouse"), None).is_err());
    assert!(prouse::workspace::delete_draft(&project, None).is_err());
    assert!(
        prouse::workspace::delete_draft(&cat_dir.join("../资料库/draft-a"), Some(&sid)).is_err()
    );
    let wrong_id = format!("s-{}", "0".repeat(64));
    assert!(prouse::workspace::delete_draft(&target, Some(&wrong_id)).is_err());
    assert!(target.is_dir());

    // Delete with matching ID removes the draft and cleans the now-empty category dir, keeping .prouse/.
    prouse::workspace::delete_draft(&target, Some(&sid)).unwrap();
    assert!(!target.exists());
    assert!(!cat_dir.exists());
    assert!(project.join(".prouse").is_dir());

    // Reject deleting a category dir containing a non-draft sibling file.
    let other_cat = project.join(".prouse/keep");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&other_cat)
        .unwrap();
    let fake = other_cat.join("not-a-draft");
    fs::create_dir(&fake).unwrap();
    fs::write(fake.join("notes.txt"), "keep").unwrap();
    assert!(prouse::workspace::delete_draft(&fake, None).is_err());
    assert!(fake.join("notes.txt").is_file());

    store.forget(&sid, true).unwrap();
    assert!(store.workspace_of(&sid).is_none());
}
