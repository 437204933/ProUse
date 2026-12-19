//! Project discovery is deliberately separate from importing a package. A manifest
//! cannot nominate a directory to scan. Only a chosen folder (or an ancestor of a
//! user-opened .prouse package) can provide a workspace.
use crate::model::{checked_dir, open_dir, open_regular, read_source, relative, snapshot_key};
use anyhow::{Context, Result, ensure};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{BufReader, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

#[derive(Debug, Clone)]
pub struct Draft {
    pub path: PathBuf,
    pub title: String,
    pub version: String,
    pub modified: SystemTime,
}
#[derive(Debug, Clone)]
pub struct Drafts {
    pub root: PathBuf,
    pub entries: Vec<Draft>,
    pub invalid: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    title: String,
    after_label: String,
    snapshot_id: String,
}

pub enum Start {
    Package(PathBuf, Option<PathBuf>),
    Workspace(Drafts),
}

fn project(path: &Path) -> Result<PathBuf> {
    checked_dir(path)?;
    let root = path.canonicalize().context("无法打开工作区")?;
    ensure!(
        root.parent().is_some()
            && std::env::var_os("HOME").map(PathBuf::from).as_ref() != Some(&root),
        "请选择具体的项目目录"
    );
    Ok(root)
}

fn header(package: &Path) -> Result<Draft> {
    checked_dir(package)?;
    checked_dir(&package.join("blobs"))?;
    let file = open_regular(&open_dir(package)?, "manifest.json")?;
    let modified = file.metadata()?.modified()?;
    let h: Header = serde_json::from_reader(BufReader::new(file.take(32 * 1024 * 1024)))?;
    ensure!(
        snapshot_key(&h.snapshot_id) && !h.title.trim().is_empty(),
        "无效的草稿"
    );
    Ok(Draft {
        path: package.to_owned(),
        title: h.title,
        version: h.after_label,
        modified,
    })
}

pub fn drafts(path: &Path) -> Result<Drafts> {
    let root = project(path)?;
    let container = root.join(".prouse");
    let mut entries = Vec::new();
    let mut invalid = 0;
    if fs::symlink_metadata(&container).is_ok() {
        checked_dir(&container).context("请使用工作区内的普通 .prouse 目录")?;
        if container.join("manifest.json").is_file() {
            match header(&container) {
                Ok(d) => entries.push(d),
                Err(_) => invalid += 1,
            }
        }
        for entry in fs::read_dir(&container)? {
            let item = entry?;
            if item.file_name().to_string_lossy().starts_with('.') || item.file_name() == "blobs" {
                continue;
            }
            if !item.file_type()?.is_dir() {
                continue;
            }
            match header(&item.path()) {
                Ok(d) => entries.push(d),
                Err(_) => invalid += 1,
            }
        }
    }
    entries.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.title.cmp(&b.title)));
    Ok(Drafts {
        root,
        entries,
        invalid,
    })
}

pub fn discover(path: &Path) -> Result<Start> {
    let path = std::path::absolute(path)?;
    let dir = if path.file_name().is_some_and(|n| n == "manifest.json") && !path.is_dir() {
        path.parent().context("找不到清单的上级目录")?.to_owned()
    } else {
        path.clone()
    };
    if !dir.is_dir() {
        return Ok(Start::Package(path, None));
    }
    checked_dir(&dir)?;
    let is_container = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(".prouse"))
    };
    if is_container(&dir)
        || dir.join(".prouse").symlink_metadata().is_ok()
        || (path.is_dir()
            && !dir.parent().is_some_and(is_container)
            && !(dir.join("manifest.json").is_file() && dir.join("blobs").is_dir()))
    {
        let root = if is_container(&dir) {
            dir.parent().context("找不到项目目录")?
        } else {
            &dir
        };
        let mut found = drafts(root)?;
        if found.entries.len() == 1 && found.invalid == 0 {
            return Ok(Start::Package(
                found.entries.remove(0).path,
                Some(found.root),
            ));
        }
        return Ok(Start::Workspace(found));
    }
    let root = if let Some(parent) = dir.parent().filter(|p| is_container(p)) {
        checked_dir(parent)?;
        Some(project(parent.parent().context("缺少工作区")?)?)
    } else {
        None
    };
    Ok(Start::Package(path, root))
}

pub fn from_cwd() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    for dir in cwd.ancestors() {
        if dir.join(".prouse").is_dir() {
            return project(dir).ok();
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    None
}

#[derive(Debug)]
pub struct Workspace {
    pub root: PathBuf,
    handle: File,
    pub paths: BTreeSet<String>,
    pub skipped: usize,
}

fn allowed(name: &str, dir: bool) -> bool {
    if dir {
        !matches!(
            name,
            ".git"
                | ".prouse"
                | ".hg"
                | ".svn"
                | ".ssh"
                | "node_modules"
                | ".build"
                | "target"
                | ".venv"
                | "__pycache__"
                | ".next"
                | ".cache"
        )
    } else {
        !matches!(
            name,
            ".ds_store" | ".env" | ".netrc" | ".npmrc" | "id_rsa" | "id_ed25519"
        ) && !name.starts_with(".env.")
            && !name.ends_with(".pem")
            && !name.ends_with(".key")
    }
}

// Walk from an open descriptor. WalkBuilder checks parent ignore files even
// with parents(false) in ignore 0.4.23. Besides escaping the chosen scope,
// probing e.g. ~/Desktop/.gitignore may block on a macOS privacy prompt.
#[derive(Default)]
struct Scan {
    paths: BTreeSet<String>,
    skipped: usize,
    // .ignore takes precedence over .gitignore. The closest directory wins
    // within each kind, including explicit !whitelist rules.
    rules: [Vec<Gitignore>; 2],
}

impl Scan {
    fn ignored(&self, path: &str, is_dir: bool) -> bool {
        for group in &self.rules {
            for rules in group.iter().rev() {
                let result = rules.matched(path, is_dir);
                if !result.is_none() {
                    return result.is_ignore();
                }
            }
        }
        false
    }

    fn load_rules(
        &mut self,
        dir: &File,
        prefix: &str,
        name: &str,
        stop: &AtomicBool,
    ) -> Result<Gitignore> {
        let bytes = read_source(open_regular(dir, name)?)?;
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let mut rules = GitignoreBuilder::new(if prefix.is_empty() { "." } else { prefix });
        for raw in bytes.split(|&b| b == b'\n') {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            // A legacy-encoded comment is inert. Never lose an undecodable
            // exclusion by silently skipping a non-comment line.
            if raw.first() == Some(&b'#') {
                continue;
            }
            let line = std::str::from_utf8(raw.strip_suffix(b"\r").unwrap_or(raw))?;
            if rules.add_line(None, line).is_err() {
                self.skipped += 1;
            }
        }
        Ok(rules.build()?)
    }

    fn directory(&mut self, dir: &File, prefix: &str, stop: &AtomicBool) -> Result<()> {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        let mut entries = Vec::new();
        let mut files = [false; 2];
        for item in Dir::read_from(dir)? {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            let item = item?;
            let Ok(name) = item.file_name().to_str() else {
                self.skipped += 1;
                continue;
            };
            if matches!(name, "." | "..") {
                continue;
            }
            let kind = if item.file_type() == FileType::Unknown {
                let Ok(meta) = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
                    self.skipped += 1;
                    continue;
                };
                FileType::from_raw_mode(meta.st_mode)
            } else {
                item.file_type()
            };
            let is_dir = match kind {
                FileType::RegularFile => false,
                FileType::Directory => true,
                _ => continue, // links, sockets, pipes and devices
            };
            if !allowed(&name.to_ascii_lowercase(), is_dir) {
                continue;
            }
            if !is_dir {
                files[0] |= name == ".ignore";
                files[1] |= name == ".gitignore";
            }
            entries.push((name.to_owned(), is_dir));
        }
        let before = self.rules.each_ref().map(Vec::len);
        // Resolve both before pushing, so an unreadable child rule cannot
        // leak into a sibling's decisions.
        let mut local = [None, None];
        for (index, name) in [".ignore", ".gitignore"].iter().enumerate() {
            if files[index] {
                local[index] = Some(
                    self.load_rules(dir, prefix, name, stop)
                        .with_context(|| format!("无法读取 {name}，请检查权限、大小和规则编码"))?,
                );
            }
        }
        for (group, matcher) in self.rules.iter_mut().zip(local) {
            group.extend(matcher);
        }
        for (name, is_dir) in entries {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if !relative(&path) {
                self.skipped += 1;
                continue;
            }
            if self.ignored(&path, is_dir) {
                continue;
            }
            if !is_dir {
                self.paths.insert(path);
                continue;
            }
            let flags = OFlags::RDONLY
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC
                | OFlags::NONBLOCK
                | OFlags::DIRECTORY;
            // Limit open descriptors and stack usage on pathological trees.
            if path.matches('/').count() >= 128 {
                self.skipped += 1;
                continue;
            }
            let Ok(child) = openat(dir, name.as_str(), flags, Mode::empty()) else {
                self.skipped += 1;
                continue;
            };
            if self.directory(&File::from(child), &path, stop).is_err() {
                ensure!(!stop.load(Ordering::Relaxed), "已取消");
                self.skipped += 1;
            }
        }
        for (group, len) in self.rules.iter_mut().zip(before) {
            group.truncate(len);
        }
        Ok(())
    }
}

impl Workspace {
    pub fn scan(path: &Path, stop: &AtomicBool) -> Result<Self> {
        let root = project(path)?;
        let handle = open_dir(&root)?;
        let mut scan = Scan::default();
        scan.directory(&handle, "", stop)?;
        let Scan { paths, skipped, .. } = scan;
        let now = fs::symlink_metadata(&root)?;
        let old = handle.metadata()?;
        ensure!(
            now.is_dir() && (old.dev(), old.ino()) == (now.dev(), now.ino()),
            "工作区已变更，请刷新"
        );
        Ok(Self {
            root,
            handle,
            paths,
            skipped,
        })
    }

    /// Open only an indexed file. Pin each directory so even a newly replaced
    /// symlink cannot redirect a request outside the project.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        ensure!(
            self.paths.contains(path) && relative(path),
            "文件不在工作区索引中"
        );
        let mut parts = path.split('/').peekable();
        let mut parent = None;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        while let Some(part) = parts.next() {
            let current = parent.as_ref().unwrap_or(&self.handle);
            if parts.peek().is_some() {
                parent = Some(File::from(openat(
                    current,
                    part,
                    flags | OFlags::DIRECTORY,
                    Mode::empty(),
                )?));
            } else {
                return read_source(open_regular(current, part)?);
            }
        }
        anyhow::bail!("缺少文件路径")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    #[test]
    fn project_with_its_own_manifest_is_not_a_package() {
        let t = tempfile::tempdir().unwrap();
        let manifest = t.path().join("manifest.json");
        fs::write(&manifest, "{}").unwrap();
        assert!(matches!(discover(t.path()).unwrap(), Start::Workspace(d) if d.entries.is_empty()));
        assert!(matches!(
            discover(&manifest).unwrap(),
            Start::Package(_, None)
        ));
        fs::create_dir(t.path().join(".prouse")).unwrap();
        fs::create_dir(t.path().join(".prouse/bad")).unwrap();
        assert!(matches!(discover(t.path()).unwrap(), Start::Workspace(d) if d.invalid == 1));
    }

    #[test]
    fn workspace_lists_multiple_packages_but_never_follows_aliases() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        let c = r.join(".prouse");
        fs::create_dir(&c).unwrap();
        assert!(matches!(discover(r).unwrap(),Start::Workspace(x) if x.entries.is_empty()));
        for s in ["one", "two"] {
            let d = c.join(s);
            fs::create_dir_all(d.join("blobs")).unwrap();
            fs::write(
                d.join("manifest.json"),
                include_bytes!("../examples/packages/demo/manifest.json"),
            )
            .unwrap();
            assert!(
                matches!(discover(&d).unwrap(),Start::Package(_,Some(root)) if root==r.canonicalize().unwrap())
            );
            if s == "one" {
                assert!(matches!(discover(r).unwrap(), Start::Package(_, Some(_))));
            }
        }
        symlink(c.join("one"), c.join("escape")).unwrap();
        assert!(discover(&c.join("escape")).is_err());
        assert!(matches!(discover(&c).unwrap(),Start::Workspace(x) if x.entries.len()==2));
        assert!(matches!(discover(r).unwrap(),Start::Workspace(x) if x.entries.len()==2));
    }
    #[test]
    fn ignore_legacy_comments_but_never_silently_lose_a_rule() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let stop = AtomicBool::new(false);
        fs::write(
            root.join(".gitignore"),
            b"\xef\xbb\xbf# \x80\x81\r\n/skip.rs\r\n",
        )
        .unwrap();
        fs::write(root.join("skip.rs"), "").unwrap();
        fs::write(root.join("show.rs"), "").unwrap();
        let index = Workspace::scan(root, &stop).unwrap();
        assert!(index.paths.contains("show.rs"));
        assert!(!index.paths.contains("skip.rs"));
        fs::write(root.join(".gitignore"), b"\x80bad").unwrap();
        assert!(Workspace::scan(root, &stop).is_err());
    }

    #[test]
    fn nested_ignores_are_local_and_ignore_links_are_never_opened() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        fs::write(dir.path().join(".gitignore"), "*.rs\n").unwrap();
        for folder in ["src", "lib", "other"] {
            fs::create_dir_all(root.join(folder)).unwrap();
            for name in ["keep.rs", "extra.rs", "log.tmp", "ok.tmp", "also.tmp"] {
                fs::write(root.join(folder).join(name), "").unwrap();
            }
        }
        fs::write(root.join(".gitignore"), "*.tmp\n/lib/extra.rs\n").unwrap();
        fs::write(root.join(".ignore"), "also.tmp\n").unwrap();
        fs::write(
            root.join("src/.gitignore"),
            "!.foo\n!ok.tmp\n!also.tmp\n/extra.rs\n",
        )
        .unwrap();
        symlink(dir.path().join(".gitignore"), root.join("other/.gitignore")).unwrap();
        let stop = AtomicBool::new(false);
        let w = Workspace::scan(&root, &stop).unwrap();
        for visible in [
            "src/keep.rs",
            "src/ok.tmp",
            "other/keep.rs",
            "other/extra.rs",
            "lib/keep.rs",
        ] {
            assert!(w.paths.contains(visible), "{visible}");
        }
        for hidden in [
            "src/extra.rs",
            "src/log.tmp",
            "lib/ok.tmp",
            "other/.gitignore",
            "src/also.tmp",
            "lib/extra.rs",
        ] {
            assert!(!w.paths.contains(hidden), "{hidden}");
        }
        stop.store(true, Ordering::Relaxed);
        assert!(Workspace::scan(&root, &stop).is_err());
    }

    #[test]
    fn excludes_ignored_files_secrets_and_symlinks_including_after_scan() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        for d in ["src", "generated", ".prouse", "node_modules"] {
            fs::create_dir(r.join(d)).unwrap();
            fs::write(r.join(d).join("a.js"), d).unwrap();
        }
        fs::write(r.join(".gitignore"), "generated/\n").unwrap();
        fs::write(r.join(".env.local"), "never index").unwrap();
        symlink(r.join("generated"), r.join("alias")).unwrap();
        let w = Workspace::scan(r, &AtomicBool::new(false)).unwrap();
        assert_eq!(w.read("src/a.js").unwrap(), b"src");
        for s in [
            "generated/a.js",
            ".prouse/a.js",
            "node_modules/a.js",
            ".env.local",
            "alias/a.js",
            "../a.js",
        ] {
            assert!(w.read(s).is_err());
        }
        fs::rename(r.join("src"), r.join("old")).unwrap();
        symlink(r.join("generated"), r.join("src")).unwrap();
        assert!(w.read("src/a.js").is_err());
    }
}
