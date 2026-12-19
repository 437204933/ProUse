//! One explorer for feature, checkpoint and whole-project views. No synthetic
//! directories or duplicate leaves for shared file IDs.
use std::collections::{BTreeMap, HashMap};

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
}
