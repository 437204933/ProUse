//! One explorer for feature, checkpoint and whole-project views. No synthetic
//! directories or duplicate leaves for shared file IDs.
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, Default)]
pub struct FileTree {
    directories: BTreeMap<String, FileTree>,
    files: BTreeMap<String, Option<String>>,
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub depth: usize,
    pub folder: Option<bool>,
    pub id: Option<String>,
}

#[derive(Default)]
pub struct Folders {
    toggled: HashMap<String, bool>,
    filtered: HashMap<String, bool>,
    collapse_results: bool,
    pub expanded: bool,
}
impl Folders {
    pub fn toggle(&mut self, path: &str, open: bool) {
        self.toggled.insert(path.to_owned(), open);
    }
    pub fn set_filter_expanded(&mut self, expanded: bool) {
        self.filtered.clear();
        self.collapse_results = !expanded;
    }
    pub fn toggle_result(&mut self, path: &str, open: bool) {
        self.filtered.insert(path.into(), open);
    }
    pub fn reset(&mut self, expanded: bool) {
        self.toggled.clear();
        self.expanded = expanded;
    }
    pub fn reveal(&mut self, path: &str) {
        for (i, _) in path.match_indices('/') {
            self.toggle(&path[..i], true);
            self.toggle_result(&path[..i], true);
        }
    }
}

impl FileTree {
    pub fn insert(&mut self, path: &str, id: Option<String>) {
        let mut folder = self;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            if parts.peek().is_none() {
                if let Some(value) = id {
                    folder.files.insert(name.into(), Some(value));
                } else {
                    folder.files.entry(name.into()).or_insert(None);
                }
                return;
            }
            folder = folder.directories.entry(name.to_string()).or_default();
        }
    }
    pub fn rows(&self, state: &Folders, query: &str) -> Vec<Entry> {
        let mut out = vec![];
        self.flatten(&mut out, 0, "", query, state);
        out
    }
    /// Collapse every directory whose descendant leaves are all tracked review
    /// files and every one is present in `read`. Directories with no tracked
    /// files or containing untracked workspace entries are left untouched.
    pub fn collapse_completed(&self, state: &mut Folders, read: &BTreeSet<String>) {
        self.collapse_subtree("", state, read);
    }
    /// Collapse only ancestors of `file_path` that are now completely read,
    /// leaving manually re-opened sibling folders untouched.
    pub fn collapse_ancestors_if_read(
        &self,
        file_path: &str,
        state: &mut Folders,
        read: &BTreeSet<String>,
    ) {
        let mut ancestors: Vec<&str> = file_path
            .match_indices('/')
            .map(|(i, _)| &file_path[..i])
            .collect();
        ancestors.reverse();
        for dir in ancestors {
            let Some(node) = self.subtree(dir) else {
                break;
            };
            if node.all_tracked_read(read) == Some(true) {
                state.toggle(dir, false);
            } else {
                break;
            }
        }
    }
    fn subtree(&self, path: &str) -> Option<&FileTree> {
        let mut cur = self;
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            cur = cur.directories.get(seg)?;
        }
        Some(cur)
    }
    fn all_tracked_read(&self, read: &BTreeSet<String>) -> Option<bool> {
        let mut has_tracked = false;
        let mut all_read = true;
        for child in self.directories.values() {
            if let Some(sub) = child.all_tracked_read(read) {
                has_tracked = true;
                all_read &= sub;
            }
        }
        for id in self.files.values() {
            match id {
                Some(file_id) => {
                    has_tracked = true;
                    if !read.contains(file_id) {
                        all_read = false;
                    }
                }
                None => return Some(false),
            }
        }
        has_tracked.then_some(all_read)
    }
    fn collapse_subtree(
        &self,
        prefix: &str,
        state: &mut Folders,
        read: &BTreeSet<String>,
    ) -> Option<bool> {
        let mut has_tracked = false;
        let mut all_read = true;
        for (dir, child) in &self.directories {
            let path = format!("{prefix}{dir}");
            if let Some(sub) = child.collapse_subtree(&format!("{path}/"), state, read) {
                has_tracked = true;
                if sub {
                    state.toggle(&path, false);
                } else {
                    all_read = false;
                }
            }
        }
        for id in self.files.values() {
            match id {
                Some(file_id) => {
                    has_tracked = true;
                    if !read.contains(file_id) {
                        all_read = false;
                    }
                }
                None => all_read = false,
            }
        }
        has_tracked.then_some(all_read)
    }
    fn flatten(
        &self,
        out: &mut Vec<Entry>,
        depth: usize,
        prefix: &str,
        query: &str,
        state: &Folders,
    ) {
        for (dir, child) in &self.directories {
            let path = format!("{prefix}{dir}");
            let open = if query.is_empty() {
                state.toggled.get(&path).copied().unwrap_or(state.expanded)
            } else {
                state
                    .filtered
                    .get(&path)
                    .copied()
                    .unwrap_or(!state.collapse_results)
            };
            let pos = out.len();
            out.push(Entry {
                path: path.clone(),
                depth,
                folder: Some(open),
                id: None,
            });
            if open || !query.is_empty() {
                child.flatten(out, depth + 1, &format!("{path}/"), query, state);
                if !query.is_empty() && out.len() == pos + 1 {
                    out.pop();
                } else if !open {
                    // Keep a collapsed matching directory, hide its descendants.
                    out.truncate(pos + 1);
                }
            }
        }
        for (name, id) in &self.files {
            let path = format!("{prefix}{name}");
            if query.is_empty() || path.to_lowercase().contains(query) {
                out.push(Entry {
                    path,
                    depth,
                    folder: None,
                    id: id.clone(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ancestors_stay_aligned_and_workspace_cannot_hide_a_changed_file() {
        let mut tree = FileTree::default();
        let mut f = Folders::default();
        tree.insert("ui/editor/menu.ts", Some("a".into()));
        tree.insert("ui/editor/menu.ts", None);
        tree.insert("ui/page.ts", Some("b".into()));
        tree.insert("README.md", None);
        let rows = tree.rows(&f, "");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, "ui");
        let matches = tree.rows(&f, "menu");
        assert_eq!(matches.len(), 3);
        assert_eq!(matches[2].depth, 2);
        assert_eq!(matches[2].id.as_deref(), Some("a"));
        f.toggle_result("ui", false);
        let hit = tree.rows(&f, "menu");
        assert_eq!((hit.len(), hit[0].folder), (1, Some(false)));
        assert!(tree.rows(&f, "missing").is_empty());
        f.set_filter_expanded(true);
        assert_eq!(tree.rows(&f, "menu").len(), 3);
        f.set_filter_expanded(false);
        f.toggle_result("ui", false);
        f.reveal("ui/editor/menu.ts");
        assert_eq!(tree.rows(&f, "menu").len(), 3);
        let rows = tree.rows(&f, "");
        assert_eq!(
            rows.iter().map(|e| e.depth).collect::<Vec<_>>(),
            [0, 1, 2, 1, 0]
        );
        f.toggle("ui", false);
        assert_eq!(tree.rows(&f, "").len(), 2);
    }

    #[test]
    fn auto_collapses_only_fully_read_tracked_folders() {
        let mut tree = FileTree::default();
        let mut folders = Folders::default();
        folders.reset(true);
        tree.insert("src/a/sub/one.ts", Some("1".into()));
        tree.insert("src/a/two.ts", Some("2".into()));
        tree.insert("src/b/three.ts", Some("3".into()));
        tree.insert("src/b/untracked.ts", None);
        let mut read = BTreeSet::new();
        read.insert("1".into());
        tree.collapse_ancestors_if_read("src/a/sub/one.ts", &mut folders, &read);
        let rows = tree.rows(&folders, "");
        let state_of = |p: &str| rows.iter().find(|e| e.path == p).and_then(|e| e.folder);
        assert_eq!(state_of("src/a/sub"), Some(false));
        assert_eq!(state_of("src/a"), Some(true));
        // Re-opening a completed folder must survive marking an unrelated sibling.
        folders.toggle("src/a/sub", true);
        read.insert("3".into());
        tree.collapse_ancestors_if_read("src/b/three.ts", &mut folders, &read);
        let rows = tree.rows(&folders, "");
        let state_of = |p: &str| rows.iter().find(|e| e.path == p).and_then(|e| e.folder);
        assert_eq!(state_of("src/a/sub"), Some(true));
        assert_eq!(state_of("src/b"), Some(true));
        // Marking the final tracked file in `src/a` collapses `src/a` too.
        read.insert("2".into());
        tree.collapse_ancestors_if_read("src/a/two.ts", &mut folders, &read);
        let rows = tree.rows(&folders, "");
        let state_of = |p: &str| rows.iter().find(|e| e.path == p).and_then(|e| e.folder);
        assert_eq!(state_of("src/a"), Some(false));
        assert_eq!(state_of("src"), Some(true));
    }
}
