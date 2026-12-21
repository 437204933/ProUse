//! Read-only source lookup. The version of a changed file always comes from the
//! selected snapshot side. Unchanged workspace matches are labelled separately.
use crate::{
    i18n::tr,
    model::{Snapshot, blob},
    resolve::TsIndex,
    workspace::{Workspace, is_package_path},
};
use anyhow::{Context, Result, ensure};
use regex::{Regex, RegexBuilder};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    Before,
    #[default]
    After,
    Workspace,
}

impl Origin {
    pub fn side(self) -> Option<usize> {
        match self {
            Self::Before => Some(0),
            Self::After => Some(1),
            Self::Workspace => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Before => tr("旧版", "Old"),
            Self::After => tr("新版", "New"),
            Self::Workspace => tr("工作区", "Workspace"),
        }
    }
    pub fn at(side: usize) -> Self {
        if side == 0 { Self::Before } else { Self::After }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Source {
    /// Actual bytes to display, also shown in the source label.
    pub origin: Origin,
    /// Keep the selected side through hops via unchanged workspace files.
    pub version: Origin,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub source: Source,
    pub line: usize,
    pub column: usize,
}
impl Source {
    pub fn at(self, line: usize, column: usize) -> Location {
        Location {
            source: self,
            line,
            column,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub range: Range<usize>,
    pub path: bool,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn quoted_range(text: &str, byte: usize) -> Option<Range<usize>> {
    let mut opened = None;
    let mut escape = false;
    for (i, c) in text.char_indices() {
        if let Some((ch, start)) = opened {
            if !escape && c == ch {
                if byte >= start && byte < i {
                    return Some(start..i);
                }
                opened = None;
            }
            escape = !escape && c == '\\';
        } else if i >= byte {
            break;
        } else if matches!(c, '"' | '\'' | '\x60') {
            opened = Some((c, i + 1));
        }
    }
    None
}

pub fn token_at(text: &str, byte: usize) -> Option<Token> {
    if byte >= text.len() || !text.is_char_boundary(byte) {
        return None;
    }
    if let Some(range) = quoted_range(text, byte) {
        let raw = &text[range.clone()];
        let prefix = text[..range.start - 1].trim_end();
        if raw.len() <= 512
            && (raw.contains('/')
                || raw.contains('.')
                || prefix.ends_with("from")
                || prefix.ends_with("require(")
                || prefix.ends_with("import("))
        {
            return Some(Token {
                text: raw.into(),
                range,
                path: true,
            });
        }
    }
    let ch = text[byte..].chars().next()?;
    if !word_char(ch) {
        return None;
    }
    let start = text[..byte]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| word_char(*ch))
        .last()
        .map_or(byte, |(i, _)| i);
    let end = text[byte..]
        .find(|c: char| !word_char(c))
        .map_or(text.len(), |i| byte + i);
    let name = &text[start..end];
    if (end - start) > 160
        || name.chars().all(|c| c.is_ascii_digit())
        || matches!(
            name,
            "if" | "else"
                | "for"
                | "in"
                | "of"
                | "this"
                | "fn"
                | "impl"
                | "pub"
                | "let"
                | "const"
                | "return"
                | "from"
                | "import"
                | "export"
                | "function"
                | "true"
                | "false"
                | "void"
                | "var"
                | "async"
                | "await"
                | "null"
                | "undefined"
                | "def"
                | "class"
                | "new"
                | "match"
                | "struct"
                | "self"
        )
    {
        return None;
    }
    Some(Token {
        text: name.into(),
        range: start..end,
        path: false,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub source: Source,
    pub line: usize,
    pub token: Token,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub location: Location,
    pub snippet: String,
    pub matched: Range<usize>,
}

#[derive(Default, Debug)]
pub struct Matches {
    pub hits: Vec<Hit>,
    pub skipped: usize,
    pub limited: bool,
}

fn excerpt(line: &str, span: Range<usize>) -> (String, Range<usize>) {
    let start = line.floor_char_boundary(span.start.saturating_sub(70));
    let end = line.ceil_char_boundary((span.end + 150).min(line.len()));
    let raw = &line[start..end];
    let trim = raw.len() - raw.trim_start().len();
    let l = start + trim.min(span.start - start);
    (
        line[l..end].replace(['\t', '\r'], " "),
        span.start - l..span.end - l,
    )
}

/// Retain a small window from the same read that resolved a symbol. Never
/// treat a partial hover scan as an unambiguous result for a later click.
#[derive(Default)]
pub struct DefinitionPreview {
    pub first: usize,
    pub lines: Vec<String>,
    pub limited: bool,
}
impl DefinitionPreview {
    fn capture(slot: &mut Option<&mut Self>, text: &str, line: usize) {
        if let Some(p) = slot
            && p.first == 0
        {
            p.first = line.saturating_sub(2).max(1);
            p.lines = text
                .lines()
                .skip(p.first - 1)
                .take(8)
                .map(|s| {
                    s.chars()
                        .take(240)
                        .collect::<String>()
                        .replace('\t', "    ")
                })
                .collect();
        }
    }
}
#[derive(Clone, Default)]
pub struct Catalog {
    folder: PathBuf,
    versions: [BTreeMap<String, String>; 2],
    pub workspace: Option<Arc<Workspace>>,
    ts_indexes: [Arc<OnceLock<TsIndex>>; 3],
}

impl Catalog {
    pub fn new(snap: &Snapshot) -> Self {
        let mut catalog = Self {
            folder: snap.folder.clone(),
            ..Default::default()
        };
        for f in &snap.manifest.files {
            for (side, path) in f.paths().into_iter().enumerate() {
                if let (Some(path), Some(h)) = (path, f.refs()[side]) {
                    catalog.versions[side].insert(path, h.into());
                }
            }
        }
        catalog
    }
    pub fn set_workspace(&mut self, workspace: Option<Arc<Workspace>>) {
        self.workspace = workspace;
        self.ts_indexes = Default::default();
    }
    fn ts_slot(origin: Origin) -> usize {
        match origin {
            Origin::Before => 0,
            Origin::After => 1,
            Origin::Workspace => 2,
        }
    }
    fn ts_index(&self, origin: Origin) -> &TsIndex {
        self.ts_indexes[Self::ts_slot(origin)].get_or_init(|| {
            let paths: BTreeSet<&str> = self.project_paths(origin).collect();
            TsIndex::build(paths, |p| {
                self.source(origin, p).and_then(|s| self.read(&s).ok())
            })
        })
    }
    pub fn paths(&self, origin: Origin) -> Box<dyn Iterator<Item = &str> + '_> {
        if let Some(side) = origin.side() {
            Box::new(self.versions[side].keys().map(String::as_str))
        } else {
            Box::new(
                self.workspace
                    .iter()
                    .flat_map(|w| w.paths.iter().map(String::as_str)),
            )
        }
    }
    pub fn read(&self, s: &Source) -> Result<String> {
        let bytes = if let Some(side) = s.origin.side() {
            let h = self.versions[side]
                .get(&s.path)
                .context("当前版本不包含这个文件")?;
            blob(&self.folder, h, true)?
        } else {
            let ws = self.workspace.as_ref().context("尚未关联工作区")?;
            if is_package_path(&s.path) {
                ws.read_package_file(&s.path)?
            } else {
                ws.read(&s.path)?
            }
        };
        ensure!(!bytes.contains(&0), "二进制文件，无法显示文本");
        String::from_utf8(bytes).context("非 UTF-8 文件，无法显示文本")
    }
    /// Each hit represents a matching source line, not an occurrence.
    pub fn search(
        &self,
        query: &str,
        origin: Origin,
        sensitive: bool,
        stop: &AtomicBool,
    ) -> Result<Matches> {
        let mut results = Matches::default();
        if query.trim().is_empty() {
            return Ok(results);
        }
        ensure!(
            query.len() <= 1024 && !query.contains(['\r', '\n']),
            "请输入不超过 1024 字节的单行文本"
        );
        let pattern = RegexBuilder::new(&regex::escape(query))
            .case_insensitive(!sensitive)
            .build()?;
        for path in self.paths(origin) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let source = Source {
                version: origin,
                origin,
                path: path.to_owned(),
            };
            let Ok(text) = self.read(&source) else {
                results.skipped += 1;
                continue;
            };
            // One pass over the text. Skip past the previous matching line
            // to avoid resampling long lines containing many occurrences.
            let mut offset = 0;
            let mut idx = 0;
            while offset < text.len() {
                if stop.load(Ordering::Relaxed) {
                    return Ok(results);
                }
                let Some(found) = pattern.find_at(&text, offset) else {
                    break;
                };
                let before = &text[offset..found.start()];
                idx += before.as_bytes().iter().filter(|&&c| c == b'\n').count();
                let start = before.rfind('\n').map_or(offset, |pos| offset + pos + 1);
                let end = text[found.end()..]
                    .find('\n')
                    .map_or(text.len(), |n| found.end() + n);
                let line = &text[start..end];
                if results.hits.len() >= 300 {
                    results.limited = true;
                    return Ok(results);
                }
                let (snippet, matched) = excerpt(line, found.start() - start..found.end() - start);
                results.hits.push(Hit {
                    location: source.clone().at(idx + 1, found.start() - start),
                    snippet,
                    matched,
                });
                offset = end + 1;
                idx += 1;
            }
        }
        Ok(results)
    }
    fn source(&self, origin: Origin, path: &str) -> Option<Source> {
        let actual = if let Some(s) = origin.side() {
            if self.versions[s].contains_key(path) {
                origin
            } else if self.versions[1 - s].contains_key(path) {
                return None;
            } else {
                Origin::Workspace
            }
        } else {
            Origin::Workspace
        };
        if actual == Origin::Workspace
            && !self
                .workspace
                .as_ref()
                .is_some_and(|w| w.paths.contains(path))
        {
            return None;
        }
        Some(Source {
            path: path.into(),
            origin: actual,
            version: origin,
        })
    }
    fn project_paths(&self, origin: Origin) -> impl Iterator<Item = &str> {
        self.paths(origin)
            .chain(self.paths(Origin::Workspace).filter(move |path| {
                origin != Origin::Workspace && self.versions.iter().all(|s| !s.contains_key(*path))
            }))
    }

    fn resolve_path(&self, from: &Source, raw: &str) -> Option<Source> {
        let exists = |path: &str| self.source(from.version, path).is_some();
        let resolved =
            self.ts_index(from.version)
                .resolve(&from.path, raw, &exists, self.workspace.as_deref())?;
        if is_package_path(&resolved) {
            Some(Source {
                origin: Origin::Workspace,
                version: from.version,
                path: resolved,
            })
        } else {
            self.source(from.version, &resolved)
        }
    }

    /// Follow named, default, and `export *` re-exports, cycle-safe with depth bound.
    fn follow_export(
        &self,
        source: &Source,
        text: &str,
        name: &str,
        stop: &AtomicBool,
        preview: &mut Option<&mut DefinitionPreview>,
    ) -> Option<Vec<Location>> {
        let mut seen = BTreeSet::new();
        self.follow_export_inner(source, text, name, stop, preview, &mut seen, 0)
    }

    fn follow_export_inner(
        &self,
        source: &Source,
        text: &str,
        name: &str,
        stop: &AtomicBool,
        preview: &mut Option<&mut DefinitionPreview>,
        seen: &mut BTreeSet<(Source, String)>,
        depth: usize,
    ) -> Option<Vec<Location>> {
        if stop.load(Ordering::Relaxed)
            || depth >= 12
            || !seen.insert((source.clone(), name.to_owned()))
        {
            return Some(vec![]);
        }
        let view = script_view(text, &source.path);
        let reexports = parse_reexports(&view, &source.path, stop);

        // 1. Exact named re-export (`export { a as b, default as Foo } from '...'`).
        if let Some((raw, remote)) = reexports
            .named
            .iter()
            .find(|(_, local, _)| local == name)
            .map(|(remote, _, raw)| (raw, remote))
        {
            let Some(dest) = self.resolve_path(source, raw) else {
                return Some(vec![]);
            };
            let Ok(data) = self.read(&dest) else {
                return Some(vec![]);
            };
            if remote == "*" {
                DefinitionPreview::capture(preview, &data, 1);
                return Some(vec![dest.at(1, 0)]);
            }
            if let Some(hits) =
                self.follow_export_inner(&dest, &data, remote, stop, preview, seen, depth + 1)
            {
                return Some(hits);
            }
            return self.resolve_in_module(&dest, &data, remote, false, stop, preview);
        }

        // 2. `export default` handling when requested symbol is `default`.
        if name == "default" {
            if let Some((ident, _line)) = &reexports.default_ident {
                let mut hits = find_js_or_regex_definitions(text, source, ident, stop);
                if !hits.is_empty() {
                    DefinitionPreview::capture(preview, text, hits[0].line);
                    return Some(hits);
                }
                if let Some(binding) = find_file_binding(&view, &source.path, ident, stop)
                    && let Some(dest) = self.resolve_path(source, &binding.path)
                    && let Ok(data) = self.read(&dest)
                    && let Some(found) = self.follow_export_inner(
                        &dest,
                        &data,
                        &binding.name,
                        stop,
                        preview,
                        seen,
                        depth + 1,
                    )
                    && !found.is_empty()
                {
                    return Some(found);
                }
                hits = reexports
                    .default_line
                    .map(|l| vec![source.clone().at(l, 0)])
                    .unwrap_or_default();
                if let Some(hit) = hits.first() {
                    DefinitionPreview::capture(preview, text, hit.line);
                    return Some(hits);
                }
            } else if let Some(line) = reexports.default_line {
                DefinitionPreview::capture(preview, text, line);
                return Some(vec![source.clone().at(line, 0)]);
            }
        }

        // 3. Direct declaration inside this file (for depth > 0).
        if depth > 0 {
            let hits = find_js_or_regex_definitions(text, source, name, stop);
            if let Some(hit) = hits.first() {
                DefinitionPreview::capture(preview, text, hit.line);
                return Some(hits);
            }
        }

        // 4. Barrel star re-exports (`export * from './sub'`, skipping `default`).
        if name != "default" {
            let mut saw_cycle = false;
            for raw in &reexports.stars {
                let Some(dest) = self.resolve_path(source, raw) else {
                    continue;
                };
                if seen.contains(&(dest.clone(), name.to_owned())) {
                    saw_cycle = true;
                    continue;
                }
                let Ok(data) = self.read(&dest) else {
                    continue;
                };
                if let Some(found) =
                    self.follow_export_inner(&dest, &data, name, stop, preview, seen, depth + 1)
                    && !found.is_empty()
                {
                    return Some(found);
                }
            }
            if saw_cycle {
                return Some(vec![]);
            }
        }

        if depth == 0 {
            None
        } else {
            Some(vec![])
        }
    }

    fn resolve_in_module(
        &self,
        target: &Source,
        text: &str,
        symbol: &str,
        default_import: bool,
        stop: &AtomicBool,
        preview: &mut Option<&mut DefinitionPreview>,
    ) -> Option<Vec<Location>> {
        if symbol == "*" {
            DefinitionPreview::capture(preview, text, 1);
            return Some(vec![target.clone().at(1, 0)]);
        }
        if let Some(loc) = self.follow_export(target, text, symbol, stop, preview) {
            if !loc.is_empty() {
                return Some(loc);
            }
            if !default_import && is_js_like(&target.path) {
                return Some(vec![]);
            }
        }
        let matches = find_js_or_regex_definitions(text, target, symbol, stop);
        if let Some(hit) = matches.first() {
            DefinitionPreview::capture(preview, text, hit.line);
            return Some(matches);
        }
        if default_import {
            let reexports = parse_reexports(&script_view(text, &target.path), &target.path, stop);
            if let Some(ident) = reexports.default_ident.as_ref().map(|(id, _)| id.as_str()) {
                let hits = find_js_or_regex_definitions(text, target, ident, stop);
                if let Some(hit) = hits.first() {
                    DefinitionPreview::capture(preview, text, hit.line);
                    return Some(hits);
                }
                if let Some(binding) =
                    find_file_binding(&script_view(text, &target.path), &target.path, ident, stop)
                    && let Some(dest) = self.resolve_path(target, &binding.path)
                    && let Ok(data) = self.read(&dest)
                    && let Some(hits) =
                        self.resolve_in_module(&dest, &data, &binding.name, binding.default, stop, preview)
                    && !hits.is_empty()
                {
                    return Some(hits);
                }
            }
            let line = reexports.default_line.unwrap_or(1);
            DefinitionPreview::capture(preview, text, line);
            return Some(vec![target.clone().at(line, 0)]);
        }
        // For non-JS/TS modules (e.g. `.less`, `.css`, `.json`), land on line 1.
        if !is_js_like(&target.path) {
            DefinitionPreview::capture(preview, text, 1);
            return Some(vec![target.clone().at(1, 0)]);
        }
        None
    }

    fn resolve_class_member(
        &self,
        source: &Source,
        text: &str,
        class_name: &str,
        member: &str,
        include_self: bool,
        stop: &AtomicBool,
        preview: &mut Option<&mut DefinitionPreview>,
        depth: usize,
    ) -> Vec<Location> {
        if depth >= 6 || stop.load(Ordering::Relaxed) {
            return vec![];
        }
        let view = script_view(text, &source.path);
        let Some((class_start, super_name)) = find_class_info(&view, class_name, stop) else {
            return vec![];
        };
        if include_self
            && let Some(hit) = find_member_in_class(&view, source, class_start, member, stop)
        {
            DefinitionPreview::capture(preview, text, hit.line);
            return vec![hit];
        }
        let Some(super_name) = super_name else {
            return vec![];
        };
        let local = self.resolve_class_member(
            source,
            text,
            &super_name,
            member,
            true,
            stop,
            preview,
            depth + 1,
        );
        if !local.is_empty() {
            return local;
        }
        if let Some(binding) = find_file_binding(&view, &source.path, &super_name, stop)
            && let Some(dest) = self.resolve_path(source, &binding.path)
            && let Ok(data) = self.read(&dest)
        {
            let target_name = if binding.default {
                find_default_class_name(&script_view(&data, &dest.path)).unwrap_or(binding.name)
            } else {
                binding.name
            };
            let found = self.resolve_class_member(
                &dest,
                &data,
                &target_name,
                member,
                true,
                stop,
                preview,
                depth + 1,
            );
            if !found.is_empty() {
                return found;
            }
            if let Some(hit) = find_js_or_regex_definitions(&data, &dest, member, stop).into_iter().next() {
                DefinitionPreview::capture(preview, &data, hit.line);
                return vec![hit];
            }
        }
        vec![]
    }

    /// Resolution uses TypeScript-style module resolution plus structural JS/TS/SFC
    /// parsing. Prefer explicit imports, `this`/`super` inheritance, member targets,
    /// then local declarations/params before falling back to project-wide lookup.
    pub fn definitions(
        &self,
        link: &Link,
        stop: &AtomicBool,
        mut preview: Option<&mut DefinitionPreview>,
    ) -> Vec<Location> {
        if stop.load(Ordering::Relaxed) {
            return vec![];
        }
        let name = &link.token.text;
        let origin = link.source.version;
        if link.token.path {
            let line = name
                .split_once("#L")
                .and_then(|(_, l)| l.split('-').next()?.parse().ok())
                .filter(|&n| n > 0)
                .unwrap_or(1);
            return self
                .resolve_path(&link.source, name)
                .map(|dest| {
                    if (preview.is_some() || line > 1)
                        && let Ok(text) = self.read(&dest)
                    {
                        let n = line.min(text.lines().count().max(1));
                        DefinitionPreview::capture(&mut preview, &text, n);
                        return dest.at(n, 0);
                    }
                    dest.at(line, 0)
                })
                .into_iter()
                .collect();
        }
        let Ok(current) = self.read(&link.source) else {
            return vec![];
        };
        if declarations(name).is_none() {
            return vec![];
        }
        let current_view = script_view(&current, &link.source.path);

        // 1. Check `this.<member>` / `super.<member>` / `<obj>.<member>`.
        if is_js_like(&link.source.path)
            && let Some(receiver) = member_receiver(&current, link)
        {
            if receiver == "this" || receiver == "super" {
                if let Some(cls) = enclosing_class(&current_view, link.line, stop) {
                    let hits = self.resolve_class_member(
                        &link.source,
                        &current,
                        &cls,
                        name,
                        receiver == "this",
                        stop,
                        &mut preview,
                        0,
                    );
                    if !hits.is_empty() {
                        return hits;
                    }
                }
                if receiver == "this"
                    && let Some(hit) =
                        find_member_or_prop(&current_view, &link.source, name, stop)
                {
                    DefinitionPreview::capture(&mut preview, &current, hit.line);
                    return vec![hit];
                }
            } else if let Some(binding) =
                find_file_binding(&current_view, &link.source.path, &receiver, stop)
                && let Some(target) = self.resolve_path(&link.source, &binding.path)
                && let Ok(text) = self.read(&target)
            {
                // If the imported binding is an instance (`export const x = new Cls()`),
                // follow `Cls` first to jump straight to the method definition.
                let target_view = script_view(&text, &target.path);
                if let Some(cls) = find_new_instance_class(&target_view, &binding.name) {
                    let hits = self.resolve_class_member(
                        &target,
                        &text,
                        &cls,
                        name,
                        true,
                        stop,
                        &mut preview,
                        0,
                    );
                    if !hits.is_empty() {
                        return hits;
                    }
                    if let Some(cls_bind) = find_file_binding(&target_view, &target.path, &cls, stop)
                        && let Some(cls_src) = self.resolve_path(&target, &cls_bind.path)
                        && let Ok(cls_text) = self.read(&cls_src)
                    {
                        let hits = self.resolve_class_member(
                            &cls_src,
                            &cls_text,
                            &cls_bind.name,
                            name,
                            true,
                            stop,
                            &mut preview,
                            0,
                        );
                        if !hits.is_empty() {
                            return hits;
                        }
                    }
                }
                if let Some(hits) =
                    self.resolve_in_module(&target, &text, name, false, stop, &mut preview)
                    && !hits.is_empty()
                {
                    return hits;
                }
            }
        }

        // 2. Explicit import/export/require binding for the clicked identifier.
        if let Some(binding) = binding_for(&current_view, name, link, stop) {
            if stop.load(Ordering::Relaxed) {
                return vec![];
            }
            let Some(target) = self.resolve_path(&link.source, &binding.path) else {
                return vec![];
            };
            let Ok(text) = self.read(&target) else {
                return vec![];
            };
            if let Some(hits) = self.resolve_in_module(
                &target,
                &text,
                &binding.name,
                binding.default,
                stop,
                &mut preview,
            ) {
                return hits;
            }
            // Target file exists and wasn't cyclic: land on line 1 rather than
            // returning empty on dynamic/CJS exports.
            if !is_js_like(&target.path) || binding.default {
                DefinitionPreview::capture(&mut preview, &text, 1);
                return vec![target.at(1, 0)];
            }
            return vec![target.at(1, 0)];
        }

        // 3. Local declaration in the same file (prefer closest line).
        let mut local = find_js_or_regex_definitions(&current, &link.source, name, stop);
        local.sort_by_key(|loc| loc.line.abs_diff(link.line));
        if let Some(hit) = local.first() {
            DefinitionPreview::capture(&mut preview, &current, hit.line);
            return local;
        }

        // 4. Function/method parameter in enclosing signature.
        if is_js_like(&link.source.path)
            && let Some(param) = find_enclosing_param(&current_view, &link.source, link.line, name, stop)
        {
            DefinitionPreview::capture(&mut preview, &current, param.line);
            return vec![param];
        }

        // 5. Project-wide fallback (with existing bounded budget for hover).
        let began = std::time::Instant::now();
        let (mut files, mut bytes) = (0, 0);
        let mut out = vec![];
        let mut seen = BTreeSet::new();
        for path in self.project_paths(origin) {
            if stop.load(Ordering::Relaxed) {
                return vec![];
            }
            if path == link.source.path || !is_code(path) {
                continue;
            }
            let Some(s) = self.source(origin, path) else {
                continue;
            };
            if let Some(p) = &mut preview
                && (files >= 192 || bytes >= 6 * 1024 * 1024 || began.elapsed().as_millis() >= 150)
            {
                p.limited = true;
                break;
            }
            files += 1;
            if let Ok(text) = self.read(&s) {
                bytes += text.len();
                if !text.contains(name) {
                    continue;
                }
                for def in find_js_or_regex_definitions(&text, &s, name, stop) {
                    if seen.insert((def.source.clone(), def.line)) {
                        DefinitionPreview::capture(&mut preview, &text, def.line);
                        out.push(def);
                    }
                    if out.len() >= 32 {
                        return out;
                    }
                }
            }
        }
        out
    }
}

fn is_js_like(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".d.ts")
        || lower.ends_with(".d.mts")
        || lower.ends_with(".d.cts")
        || lower.rsplit('.').next().is_some_and(|ext| {
            matches!(
                ext,
                "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "vue" | "san"
                    | "svelte"
            )
        })
}

/// For `.vue` / `.san` / `.svelte`, keep only `<script>` blocks while preserving
/// exact byte offsets and newlines so line/column coordinates match the original file.
fn script_view<'a>(text: &'a str, path: &str) -> Cow<'a, str> {
    let lower = path.to_lowercase();
    if !(lower.ends_with(".vue") || lower.ends_with(".san") || lower.ends_with(".svelte")) {
        return Cow::Borrowed(text);
    }
    static SCRIPT_OPEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<script\b[^>]*>").unwrap());
    static SCRIPT_CLOSE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)</script\s*>").unwrap());
    let mut out = vec![b' '; text.len()];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            out[i] = b'\n';
        }
    }
    let mut cursor = 0;
    let mut found_any = false;
    while let Some(open) = SCRIPT_OPEN.find_at(text, cursor) {
        let content_start = open.end();
        let Some(close) = SCRIPT_CLOSE.find_at(text, content_start) else {
            break;
        };
        out[content_start..close.start()].copy_from_slice(&text.as_bytes()[content_start..close.start()]);
        cursor = close.end();
        found_any = true;
    }
    if !found_any {
        return Cow::Borrowed(text);
    }
    Cow::Owned(String::from_utf8(out).unwrap_or_else(|_| text.to_owned()))
}

fn is_code(path: &str) -> bool {
    let lower = path.to_lowercase();
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts") {
        return true;
    }
    lower.rsplit('.').next().is_some_and(|ext| {
        matches!(
            ext,
            "rs" | "go"
                | "py"
                | "rb"
                | "sh"
                | "vue"
                | "san"
                | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "mts"
                | "cts"
                | "swift"
                | "kt"
                | "java"
                | "php"
                | "cs"
                | "cpp"
                | "c"
                | "h"
                | "hpp"
                | "scala"
                | "svelte"
                | "mdx"
                | "css"
                | "less"
                | "scss"
                | "html"
        )
    })
}

#[cfg(test)]
fn join(parent: &str, path: &str) -> Option<String> {
    use crate::model::relative;
    let mut parts: Vec<_> = parent.split('/').filter(|p| !p.is_empty()).collect();
    for segment in path.split('/') {
        match segment {
            "" | "." => (),
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let full = parts.join("/");
    relative(&full).then_some(full)
}

/// Remove non-code while preserving line starts and UTF-8 byte offsets for
/// GPUI. This is a lexical filter, not a full language server.
fn mask_literals(text: &str, path: &str, stop: &AtomicBool) -> String {
    let hash = matches!(
        path.rsplit('.').next(),
        Some("py" | "rb" | "sh" | "yaml" | "yml" | "toml" | "php")
    );
    let mut out = text.as_bytes().to_vec();
    let mut i = 0;
    let mut check_at = 0;
    while i < out.len() {
        if i >= check_at {
            if stop.load(Ordering::Relaxed) {
                return String::new();
            }
            check_at = i + 16384;
        }
        if path.ends_with(".rs")
            && out[i] == b'\''
            && out
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            && out.get(i + 2) != Some(&b'\'')
        {
            i += 1;
            continue;
        }
        let line = (hash && out[i] == b'#') || out[i..].starts_with(b"//");
        let block = out[i..].starts_with(b"/*");
        let ch = out[i];
        if !line && !block && !matches!(ch, b'\'' | b'"' | b'\x60') {
            i += 1;
            continue;
        }
        let start = i;
        if line {
            i += out[i..]
                .iter()
                .position(|b| *b == b'\n')
                .unwrap_or(out.len() - i);
        } else if block {
            i += 2;
            while i < out.len() && !out[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(out.len());
        } else {
            let triple = hash && out[i..].starts_with(&[ch; 3]);
            let step = if triple { 3 } else { 1 };
            i += step;
            while i < out.len() {
                if out[i] == b'\\' {
                    i = (i + 2).min(out.len());
                    continue;
                }
                if !triple && out[i] == b'\n' && ch != b'\x60' {
                    break;
                }
                if out[i] == ch && (!triple || out[i..].starts_with(&[ch; 3])) {
                    i += step;
                    break;
                }
                i += 1;
            }
        }
        for byte in &mut out[start..i] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    String::from_utf8(out).expect("only whole string and comment ranges are masked")
}

#[derive(Default)]
struct Reexports {
    named: Vec<(String, String, String)>, // (remote, local, specifier)
    stars: Vec<String>,
    default_ident: Option<(String, usize)>,
    default_line: Option<usize>,
}

fn line_number_at(text: &str, byte: usize) -> usize {
    text.as_bytes()[..byte.min(text.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn line_start_of(text: &str, line: usize) -> Option<usize> {
    match line {
        0 => None,
        1 => Some(0),
        n => text.match_indices('\n').nth(n - 2).map(|(i, _)| i + 1),
    }
}

fn parse_reexports(text: &str, path: &str, stop: &AtomicBool) -> Reexports {
    static EXPORT_NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)\bexport\s+(?:type\s+)?\{(?P<names>[^}]*)\}\s*from\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
    });
    static EXPORT_STAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)\bexport\s+(?:type\s+)?\*(?:\s+as\s+(?P<ns>[\w$]+))?\s+from\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
    });
    static EXPORT_DEFAULT_IDENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)\bexport\s+default\s+(?P<id>[A-Za-z_$][\w$]*)\s*[;\r\n$]"#).unwrap()
    });
    static EXPORT_EQUALS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)\bexport\s*=\s*(?P<id>[A-Za-z_$][\w$]*)"#).unwrap()
    });
    static EXPORT_DEFAULT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)\bexport\s+default\b"#).unwrap());
    let mut out = Reexports::default();
    let clean = mask_literals(text, path, stop);
    if clean.is_empty() && !text.is_empty() {
        return out;
    }
    let clean_bytes = clean.as_bytes();
    for caps in EXPORT_NAMED.captures_iter(text) {
        let pos = caps.get(0).unwrap().start();
        if clean_bytes.get(pos) == Some(&b' ') {
            continue;
        }
        let spec = caps["path"].to_string();
        let names_cap = caps.name("names").unwrap();
        let cleaned_names = &clean[names_cap.start()..names_cap.end()];
        for part in cleaned_names.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let trimmed = trimmed.strip_prefix("type ").unwrap_or(trimmed).trim();
            let (remote, local) = trimmed.split_once(" as ").unwrap_or((trimmed, trimmed));
            let (remote, local) = (remote.trim(), local.trim());
            if !remote.is_empty() && !local.is_empty() {
                out.named
                    .push((remote.to_owned(), local.to_owned(), spec.clone()));
            }
        }
    }
    for caps in EXPORT_STAR.captures_iter(text) {
        let pos = caps.get(0).unwrap().start();
        if clean_bytes.get(pos) == Some(&b' ') {
            continue;
        }
        let spec = caps["path"].to_string();
        if let Some(ns) = caps.name("ns") {
            out.named.push(("*".to_owned(), ns.as_str().to_owned(), spec));
        } else {
            out.stars.push(spec);
        }
    }
    for caps in EXPORT_DEFAULT.captures_iter(&clean) {
        out.default_line = Some(line_number_at(&clean, caps.get(0).unwrap().start()));
        break;
    }
    for caps in EXPORT_DEFAULT_IDENT
        .captures_iter(&clean)
        .chain(EXPORT_EQUALS.captures_iter(&clean))
    {
        let id = &caps["id"];
        if !matches!(
            id,
            "class"
                | "function"
                | "async"
                | "abstract"
                | "interface"
                | "type"
                | "enum"
                | "const"
                | "let"
                | "var"
                | "new"
                | "true"
                | "false"
                | "null"
                | "undefined"
                | "void"
        ) {
            out.default_ident = Some((id.to_owned(), line_number_at(&clean, caps.get(0).unwrap().start())));
            break;
        }
    }
    out
}

fn find_js_or_regex_definitions(
    text: &str,
    source: &Source,
    name: &str,
    stop: &AtomicBool,
) -> Vec<Location> {
    let Some(re) = declarations(name) else {
        return vec![];
    };
    let view = script_view(text, &source.path);
    let mut hits = find_definitions(&view, source, name, &re, stop);
    if !is_js_like(&source.path) {
        return hits;
    }
    let clean = mask_literals(&view, &source.path, stop);
    if clean.is_empty() && !view.is_empty() {
        return hits;
    }
    // Also detect destructured `const { a, b: c } = ...` / `const [a, b] = ...`,
    // multi-line class/object methods, and typed class fields.
    if hits.is_empty() {
        hits.extend(find_destructured_definitions(&clean, source, name));
    }
    if hits.is_empty() {
        hits.extend(find_multiline_methods(&clean, source, name));
    }
    hits.sort_by_key(|l| (l.line, l.column));
    hits.dedup_by_key(|l| l.line);
    hits
}

fn find_destructured_definitions(clean: &str, source: &Source, name: &str) -> Vec<Location> {
    static DESTRUCTURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)\b(?:const|let|var)\s+(?P<pat>\{[^;={}]*\}|\[[^;=]*\])\s*(?::[^=]+)?=").unwrap()
    });
    let mut out = Vec::new();
    for caps in DESTRUCTURE.captures_iter(clean) {
        let pat = caps.name("pat").unwrap();
        let inner = pat.as_str();
        let inner = &inner[1..inner.len() - 1];
        let mut cursor = pat.start() + 1;
        for part in inner.split(',') {
            let trimmed = part.trim();
            if let Some(lhs) = trimmed.split('=').next() {
                let lhs = lhs.trim().strip_prefix("...").unwrap_or(lhs.trim());
                let binding = lhs.split_once(':').map_or(lhs, |(_, alias)| alias).trim();
                if binding == name {
                    if let Some(rel) = part.rfind(name) {
                        let abs = cursor + rel;
                        let ls = clean[..abs].rfind('\n').map_or(0, |i| i + 1);
                        out.push(source.clone().at(line_number_at(clean, abs), abs - ls));
                    }
                }
            }
            cursor += part.len() + 1;
        }
    }
    out
}

fn find_multiline_methods(clean: &str, source: &Source, name: &str) -> Vec<Location> {
    let escaped = regex::escape(name);
    let Ok(re) = Regex::new(&format!(
        r"(?m)^[ \t]*(?:(?:public|protected|private|static|async|override|final|readonly|abstract|get|set)\s+)*(?P<m>{escaped})\s*(?:<[^;{{}}]+>)?\s*\("
    )) else {
        return vec![];
    };
    let mut out = Vec::new();
    for caps in re.captures_iter(clean) {
        let m = caps.name("m").unwrap();
        let open_paren = caps.get(0).unwrap().end() - 1;
        let bytes = clean.as_bytes();
        let mut depth = 0usize;
        let mut i = open_paren;
        while i < bytes.len() && i < open_paren + 2048 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if depth != 0 {
            continue;
        }
        // Skip whitespace and optional return type annotation `: ...`, then expect `{`.
        let tail = &clean[i..clean.len().min(i + 256)];
        let trimmed = tail.trim_start();
        let is_method = if trimmed.starts_with('{') {
            true
        } else if trimmed.starts_with(':') {
            trimmed
                .find(['{', ';', '\n'])
                .is_some_and(|idx| trimmed.as_bytes()[idx] == b'{')
        } else {
            false
        };
        if is_method {
            let ls = clean[..m.start()].rfind('\n').map_or(0, |k| k + 1);
            out.push(source.clone().at(line_number_at(clean, m.start()), m.start() - ls));
        }
    }
    out
}

fn find_member_or_prop(
    clean_or_view: &str,
    source: &Source,
    name: &str,
    stop: &AtomicBool,
) -> Option<Location> {
    let clean = mask_literals(clean_or_view, &source.path, stop);
    if let Some(hit) = find_multiline_methods(&clean, source, name).into_iter().next() {
        return Some(hit);
    }
    let escaped = regex::escape(name);
    let prop_re = Regex::new(&format!(
        r"(?m)^[ \t]*(?:(?:public|protected|private|static|readonly|override|declare)\s+)*(?P<p>{escaped})\s*(?:\?|\!)?\s*(?::|=)"
    ))
    .ok()?;
    let m = prop_re.captures(&clean)?.name("p")?;
    let ls = clean[..m.start()].rfind('\n').map_or(0, |k| k + 1);
    Some(source.clone().at(line_number_at(&clean, m.start()), m.start() - ls))
}

fn find_class_info(view: &str, class_name: &str, stop: &AtomicBool) -> Option<(usize, Option<String>)> {
    let clean = mask_literals(view, "file.ts", stop);
    let escaped = regex::escape(class_name);
    let re = Regex::new(&format!(
        r"\bclass\s+{escaped}\b(?:\s*<[^>]+>)?(?:\s+extends\s+(?P<sup_name>[A-Za-z_$][\w$]*))?"
    ))
    .ok()?;
    let caps = re.captures(&clean)?;
    let start = caps.get(0)?.start();
    let brace = clean[start..].find('{').map(|rel| start + rel)?;
    Some((brace, caps.name("sup_name").map(|m| m.as_str().to_owned())))
}

fn find_default_class_name(view: &str) -> Option<String> {
    static DEF_CLS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bexport\s+default\s+(?:abstract\s+)?class\s+(?P<n>[A-Za-z_$][\w$]*)").unwrap());
    DEF_CLS.captures(view).map(|c| c["n"].to_owned())
}

fn enclosing_class(view: &str, line: usize, stop: &AtomicBool) -> Option<String> {
    static CLS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bclass\s+(?P<n>[A-Za-z_$][\w$]*)").unwrap());
    let clean = mask_literals(view, "file.ts", stop);
    let at = line_start_of(&clean, line)?;
    let mut best = None;
    for caps in CLS.captures_iter(&clean) {
        let pos = caps.get(0)?.start();
        if pos > at {
            break;
        }
        best = Some(caps["n"].to_owned());
    }
    best
}

fn find_member_in_class(
    view: &str,
    source: &Source,
    class_brace: usize,
    member: &str,
    stop: &AtomicBool,
) -> Option<Location> {
    let clean = mask_literals(view, &source.path, stop);
    let bytes = clean.as_bytes();
    let mut depth = 0usize;
    let mut end = bytes.len();
    for (i, &b) in bytes.iter().enumerate().skip(class_brace) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = i + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let slice = &clean[class_brace..end];
    let base_line = line_number_at(&clean, class_brace) - 1;
    let escaped = regex::escape(member);
    let re = Regex::new(&format!(
        r"(?m)^[ \t]*(?:(?:public|protected|private|static|async|override|readonly|declare|get|set)\s+)*(?P<m>{escaped})\s*(?:<[^;{{}}]+>)?\s*(?:\(|\?|\!|:|=)"
    ))
    .ok()?;
    for caps in re.captures_iter(slice) {
        let m = caps.name("m")?;
        let line_off = line_number_at(slice, m.start());
        let ls = slice[..m.start()].rfind('\n').map_or(0, |k| k + 1);
        return Some(source.clone().at(base_line + line_off, m.start() - ls));
    }
    None
}

fn find_new_instance_class(view: &str, ident: &str) -> Option<String> {
    let escaped = regex::escape(ident);
    let new_re = Regex::new(&format!(
        r"\b(?:const|let|var)\s+{escaped}\s*(?::[^=]+)?=\s*new\s+(?P<cls>[A-Za-z_$][\w$]*)"
    ))
    .ok()?;
    if let Some(c) = new_re.captures(view) {
        return Some(c["cls"].to_owned());
    }
    let typed_re = Regex::new(&format!(
        r"\b(?:declare\s+)?(?:const|let|var)\s+{escaped}\s*:\s*(?P<cls>[A-Za-z_$][\w$]*)"
    ))
    .ok()?;
    typed_re
        .captures(view)
        .map(|c| c["cls"].to_owned())
        .filter(|cls| {
            !matches!(
                cls.as_str(),
                "string" | "number" | "boolean" | "any" | "unknown" | "object" | "void" | "never"
            )
        })
}

fn find_enclosing_param(
    view: &str,
    source: &Source,
    line: usize,
    name: &str,
    stop: &AtomicBool,
) -> Option<Location> {
    static FN_SIG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)(?:function\b[^{};()]*|\b[A-Za-z_$][\w$]*\s*)\((?P<params>[^()]{1,512})\)\s*(?::[^{;=]{0,120})?(?:\{|=>)").unwrap());
    let clean = mask_literals(view, &source.path, stop);
    let at = line_start_of(&clean, line)?;
    let mut best: Option<Location> = None;
    let escaped = regex::escape(name);
    let param_re = Regex::new(&format!(r"(?:^|[,{{\s])(?P<p>{escaped})\s*(?:\?|:|,|=|$)")).ok()?;
    for caps in FN_SIG.captures_iter(&clean) {
        let start = caps.get(0)?.start();
        if start > at + 160 {
            break;
        }
        let params = caps.name("params")?;
        if let Some(m) = param_re.captures(params.as_str()).and_then(|c| c.name("p")) {
            let abs = params.start() + m.start();
            let ls = clean[..abs].rfind('\n').map_or(0, |k| k + 1);
            best = Some(source.clone().at(line_number_at(&clean, abs), abs - ls));
        }
    }
    best
}

fn member_receiver(text: &str, link: &Link) -> Option<String> {
    let start = line_start_of(text, link.line)?;
    let before = text.get(start..start + link.token.range.start)?.trim_end();
    let stem = before.strip_suffix('.')?.trim_end();
    let recv_start = stem
        .char_indices()
        .rev()
        .take_while(|(_, ch)| word_char(*ch))
        .last()
        .map_or(stem.len(), |(i, _)| i);
    let recv = &stem[recv_start..];
    (!recv.is_empty()).then(|| recv.to_owned())
}

fn declarations(name: &str) -> Option<Regex> {
    if matches!(
        name,
        "if" | "else"
            | "while"
            | "switch"
            | "for"
            | "catch"
            | "match"
            | "try"
            | "return"
            | "do"
            | "with"
    ) {
        return None;
    }
    let name = regex::escape(name);
    Regex::new(&format!(r"(?x)
        \b(?:function\s*\*?|abstract\s+class|class|interface|type|enum|trait|struct|union|namespace|module|const|let|var|fn|def|func|mod|static|val|record|protocol|actor|object)\s+(?:mut\s+)?(?P<n>{name})(?:[^\w$]|$)
        | ^\s*(?:(?:pub|protected|public|private|static|async|override|final|readonly|get|set)\s+)*(?P<m>{name})\s*(?:<[^;{{}}]+>)?\s*\([^;{{}}]*\)\s*(?::[^;{{}}]+)?\s*\{{
        | ^\s*(?:(?:public|protected|private|static|readonly|override|declare)\s+)+(?P<f>{name})\s*(?:\?|\!)?\s*(?::|=)
        | ^\s*(?P<t>{name})\s*\?\s*:
        | ^\s*(?P<p>{name})\s*:\s*(?:function\b|(?:async\s+)?\([^\)]*\)\s*=>)
    ")).ok()
}
fn find_definitions(
    text: &str,
    source: &Source,
    name: &str,
    re: &Regex,
    stop: &AtomicBool,
) -> Vec<Location> {
    let mut found = vec![];
    let python = source.path.ends_with(".py");
    for (i, line) in mask_literals(text, &source.path, stop)
        .split_terminator('\n')
        .enumerate()
    {
        if i % 512 == 0 && stop.load(Ordering::Relaxed) {
            return vec![];
        }
        if !line.contains(name) {
            continue;
        }
        if let Some(m) = re.captures(line).and_then(|c| {
            c.name("n")
                .or_else(|| c.name("m"))
                .or_else(|| c.name("f"))
                .or_else(|| c.name("t"))
                .or_else(|| c.name("p"))
        }) {
            found.push(source.clone().at(i + 1, m.start()));
        } else if python
            && found.is_empty()
            && line
                .strip_prefix(name)
                .map(str::trim_start)
                .is_some_and(|tail| tail.starts_with('=') && !tail.starts_with("=="))
        {
            found.push(source.clone().at(i + 1, 0));
        }
        if found.len() >= 32 {
            break;
        }
    }
    found
}
struct Binding {
    path: String,
    name: String,
    default: bool,
}
fn find_file_binding(text: &str, file_path: &str, name: &str, stop: &AtomicBool) -> Option<Binding> {
    binding_match(text, file_path, name, None, stop)
}
fn binding_for(text: &str, name: &str, link: &Link, stop: &AtomicBool) -> Option<Binding> {
    let start = line_start_of(text, link.line)?;
    let at = start + link.token.range.start;
    let prefix = text.get(start..at).unwrap_or_default();
    binding_match(text, &link.source.path, name, Some((at, prefix)), stop)
}
fn binding_match(
    text: &str,
    file_path: &str,
    name: &str,
    cursor: Option<(usize, &str)>,
    stop: &AtomicBool,
) -> Option<Binding> {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?s)\b(?:import|export)\s+(?:type\s+)?(?P<names>(?:[\w$\s{},*]|/\*[^*]*\*/)+?)\s+from\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
    });
    static REQUIRE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?s)\b(?:const|let|var)\s+(?P<names>[\w$\s{},:]+)=\s*require\s*\(\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
    });
    // The spelling before "as" is local to its import clause, even when
    // another clause introduces a local with that spelling.
    let mut fallback = None;
    let mut mask = None;
    for found in IMPORT
        .captures_iter(text)
        .chain(REQUIRE.captures_iter(text))
    {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let pos = found.get(0).unwrap().start();
        let clean = mask.get_or_insert_with(|| mask_literals(text, file_path, stop));
        if *clean.as_bytes().get(pos)? == b' ' {
            continue;
        }
        let path = &found["path"];
        let capture = found.name("names")?;
        let names = &clean[capture.start()..capture.end()];
        let mut base = capture.start();
        let exporting = found[0].starts_with("export");
        for part in names.split(',') {
            let inside = cursor.is_some_and(|(at, _)| (base..base + part.len()).contains(&at));
            base += part.len() + 1;
            let trimmed = part.trim().trim_matches(['{', '}']).trim();
            if trimmed.is_empty() {
                continue;
            }
            let trimmed = trimmed.strip_prefix("type ").unwrap_or(trimmed).trim();
            let (remote, local) = trimmed
                .split_once(" as ")
                .or_else(|| trimmed.split_once(':'))
                .unwrap_or((trimmed, trimmed));
            let local = local.trim();
            let remote = remote.trim();
            if local == name || (inside && remote == name) {
                let is_default = (!part.contains('{')
                    && !names.trim_start().starts_with('{')
                    && names.split(',').next() == Some(part)
                    && remote != "*")
                    || remote == "default";
                let binding = Binding {
                    path: path.into(),
                    name: remote.into(),
                    default: is_default,
                };
                if inside {
                    return Some(binding);
                }
                if !exporting {
                    fallback.get_or_insert(binding);
                }
            }
            if !exporting
                && !local.is_empty()
                && cursor.is_some_and(|(_, prefix)| {
                    prefix
                        .trim_end()
                        .strip_suffix(&format!("{local}."))
                        .is_some_and(|prefix| !prefix.chars().next_back().is_some_and(word_char))
                })
            {
                return Some(Binding {
                    path: path.into(),
                    name: name.into(),
                    default: false,
                });
            }
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::digest;
    use std::fs;
    fn setup() -> (tempfile::TempDir, Catalog) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join("src/api")).unwrap();
        fs::write(
            root.join("src/api/index.ts"),
            "export const action = () => true\n",
        )
        .unwrap();
        fs::write(
            root.join("src/other.ts"),
            "export const action = () => false\n",
        )
        .unwrap();
        fs::write(
            root.join("src/local.san"),
            "你好🌎\\n\nexport default class Panel {}\n",
        )
        .unwrap();
        fs::write(root.join("src/start.ts"),"import { action as go } from './api';\nimport Local from '@/local.san';\nconst 梦 = () => true;\ngo();\n").unwrap();
        let mut catalog = Catalog {
            workspace: Some(Arc::new(
                Workspace::scan(root, &AtomicBool::new(false)).unwrap(),
            )),
            folder: root.to_owned(),
            ..Default::default()
        };
        fs::create_dir(root.join("blobs")).unwrap();
        for (idx, code) in [
            "function keep() {}\nkeep();",
            "// new\nfunction keep() {}\nkeep();",
        ]
        .iter()
        .enumerate()
        {
            let hash = digest(code.as_bytes());
            fs::write(root.join("blobs").join(&hash), code).unwrap();
            catalog.versions[idx].insert("src/a.ts".into(), hash);
        }
        (dir, catalog)
    }
    fn resolve(c: &Catalog, origin: Origin, path: &str, n: usize, key: &str) -> Vec<Location> {
        let source = c.source(origin, path).unwrap();
        let text = c.read(&source).unwrap();
        let line = text.lines().nth(n - 1).unwrap();
        let token = token_at(line, line.find(key).unwrap()).unwrap();
        c.definitions(
            &Link {
                source,
                line: n,
                token,
            },
            &AtomicBool::new(false),
            None,
        )
    }
    #[test]
    fn hover_preserves_source_window_and_never_truncates_click_resolution() {
        let (dir, mut c) = setup();
        for i in 0..205 {
            fs::write(dir.path().join(format!("src/m{i:03}.ts")), "// noop").unwrap();
        }
        fs::write(dir.path().join("src/zz.ts"), "function late(){}").unwrap();
        fs::write(
            dir.path().join("src/start.ts"),
            "import { action } from './api';\naction();\nlate();",
        )
        .unwrap();
        let stop = AtomicBool::new(false);
        c.workspace = Some(Arc::new(Workspace::scan(dir.path(), &stop).unwrap()));
        let link = |line, s: &str| Link {
            source: c.source(Origin::Workspace, "src/start.ts").unwrap(),
            line,
            token: token_at(s, 0).unwrap(),
        };
        let mut p = DefinitionPreview::default();
        assert_eq!(
            c.definitions(&link(2, "action"), &stop, Some(&mut p)).len(),
            1
        );
        assert_eq!(p.first, 1);
        assert!(p.lines[0].contains("=> true"));
        let mut p = DefinitionPreview::default();
        assert!(
            c.definitions(&link(3, "late"), &stop, Some(&mut p))
                .is_empty()
        );
        assert!(p.limited);
        assert_eq!(
            c.definitions(&link(3, "late"), &stop, None)[0].source.path,
            "src/zz.ts"
        );
    }
    #[test]
    fn resolves_real_files_and_aliases_before_global_names() {
        let (_tmp, c) = setup();
        let find = |i, name| resolve(&c, Origin::Workspace, "src/start.ts", i, name);
        assert_eq!(find(4, "go")[0].source.path, "src/api/index.ts");
        assert_eq!(find(1, "./api")[0].source.path, "src/api/index.ts");
        assert_eq!(find(2, "Local")[0].line, 2);
        assert_eq!(find(2, "@/local")[0].source.path, "src/local.san");
        assert_eq!(find(3, "梦")[0].line, 3);
        assert!(join("src", "../../outside").is_none());
    }
    #[test]
    fn traces_ts_monorepo_barrels_super_methods_instances_sfc_and_params() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let files = [
            (
                "packages/shared-util/package.json",
                r#"{ "name": "@acme/shared-util", "exports": { ".": "./src/index.ts" } }"#,
            ),
            (
                "packages/shared-util/src/index.ts",
                "export * from './sample';\n",
            ),
            (
                "packages/shared-util/src/sample.ts",
                "export const getAllSample = () => [];\n",
            ),
            (
                "packages/app/tsconfig.json",
                r#"{ "compilerOptions": { "paths": { "@/*": ["src/*"] } } }"#,
            ),
            (
                "packages/app/src/service/layout.ts",
                "class ResponsiveLayoutController {\n  setCompactPage(v: boolean) {\n    return v;\n  }\n}\nexport const responsiveLayoutController = new ResponsiveLayoutController();\n",
            ),
            (
                "packages/app/src/component/base-shell.ts",
                "export default class BaseShell {\n  attached() {\n    return true;\n  }\n}\n",
            ),
            (
                "packages/app/src/component/index.module.less",
                ".compactPage { color: red; }\n",
            ),
            (
                "packages/app/src/component/page.ts",
                concat!(
                    "import { /* keep */ getAllSample } from '@acme/shared-util';\n",
                    "import { responsiveLayoutController } from '@/service/layout';\n",
                    "import BaseShell from './base-shell';\n",
                    "import $style from './index.module.less';\n",
                    "export default class SearchPage extends BaseShell {\n",
                    "  attached() {\n",
                    "    super.attached();\n",
                    "    responsiveLayoutController.setCompactPage(true);\n",
                    "    const { alpha: renamed } = getAllSample();\n",
                    "    console.log($style, renamed);\n",
                    "  }\n",
                    "  search(query: string) {\n",
                    "    return query.trim();\n",
                    "  }\n",
                    "}\n",
                ),
            ),
            (
                "packages/app/src/component/view.san",
                "<template><div>hi</div></template>\n<script lang=\"ts\">\nimport { getAllSample } from '@acme/shared-util';\nexport default { run() { return getAllSample(); } };\n</script>\n",
            ),
        ];
        for (rel, body) in files {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let mut catalog = Catalog::default();
        catalog.set_workspace(Some(Arc::new(
            Workspace::scan(root, &AtomicBool::new(false)).unwrap(),
        )));
        let page = "packages/app/src/component/page.ts";
        let find = |path: &str, line: usize, word: &str| {
            resolve(&catalog, Origin::Workspace, path, line, word)
        };
        assert_eq!(
            find(page, 1, "getAllSample")[0].source.path,
            "packages/shared-util/src/sample.ts"
        );
        assert_eq!(
            find(page, 4, "$style")[0].source.path,
            "packages/app/src/component/index.module.less"
        );
        let sup = find(page, 7, "attached");
        assert_eq!(sup[0].source.path, "packages/app/src/component/base-shell.ts");
        assert_eq!(sup[0].line, 2);
        let inst = find(page, 8, "setCompactPage");
        assert_eq!(inst[0].source.path, "packages/app/src/service/layout.ts");
        assert_eq!(inst[0].line, 2);
        let param = find(page, 13, "query");
        assert_eq!(param[0].source.path, page);
        assert_eq!(param[0].line, 12);
        let san = find("packages/app/src/component/view.san", 4, "getAllSample");
        assert_eq!(san[0].source.path, "packages/shared-util/src/sample.ts");
    }

    #[test]
    fn default_import_and_extends_resolve_to_same_class() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("base-shell.ts"),
            "export default class BaseShell {\n  attached() {}\n}\n",
        )
        .unwrap();
        let page = "import BaseShell from './base-shell';\nexport default class SearchPage extends BaseShell {\n}\n";
        fs::write(root.join("index.ts"), page).unwrap();
        let index = Workspace::scan(root, &AtomicBool::new(false)).unwrap();
        let catalog = Catalog {
            workspace: Some(Arc::new(index)),
            ..Default::default()
        };
        let src = Source {
            origin: Origin::Workspace,
            version: Origin::Workspace,
            path: "index.ts".into(),
        };
        for (line_no, text) in [(1, "import BaseShell from './base-shell';"), (2, "export default class SearchPage extends BaseShell {")] {
            let link = Link {
                source: src.clone(),
                line: line_no,
                token: token_at(text, text.find("BaseShell").unwrap()).unwrap(),
            };
            let defs = catalog.definitions(&link, &AtomicBool::new(false), None);
            assert_eq!(defs.len(), 1, "line {line_no}");
            assert_eq!(defs[0].source.path, "base-shell.ts");
            assert_eq!(defs[0].line, 1);
        }
    }

    #[test]
    fn out_of_bounds_fragment_resolves_to_same_final_line_on_click_and_hover() {
        let (dir, c) = setup();
        let text = "const file = './api#L9999';";
        fs::write(dir.path().join("src/start.ts"), text).unwrap();
        let link = Link {
            source: c.source(Origin::Workspace, "src/start.ts").unwrap(),
            line: 1,
            token: token_at(text, text.find("api").unwrap()).unwrap(),
        };
        let mut preview = DefinitionPreview::default();
        let stop = AtomicBool::new(false);
        let direct = c.definitions(&link, &stop, None);
        assert_eq!(direct, c.definitions(&link, &stop, Some(&mut preview)));
        assert_eq!(
            direct[0].line,
            c.read(&direct[0].source).unwrap().lines().count()
        );
        assert!(!preview.lines.is_empty());
    }

    #[test]
    fn named_binding_prefers_the_clicked_clause_including_aliases_and_crlf() {
        let (dir, c) = setup();
        fs::write(
            dir.path().join("src/start.ts"),
            concat!(
                "import { action as go } from './api';\r\n",
                "import { action } from './other';\r\n",
                "export {\n action as run\n} from './api';\n",
                "const { action: exec } = require('./api');\n",
                "action();\ngo();\nexec();\n",
                "const file = './api#L0';\n",
            ),
        )
        .unwrap();
        let f = |row, word| resolve(&c, Origin::Workspace, "src/start.ts", row, word);
        for (row, word) in [
            (1, "action"),
            (4, "action"),
            (4, "run"),
            (6, "action"),
            (6, "exec"),
            (8, "go"),
            (9, "exec"),
        ] {
            assert_eq!(
                f(row, word)[0].source.path,
                "src/api/index.ts",
                "line {row}"
            );
        }
        for row in [2, 7] {
            assert_eq!(f(row, "action")[0].source.path, "src/other.ts");
        }
        assert_eq!(f(10, "./api")[0].line, 1);
    }
    #[test]
    fn named_reexports_resolve_across_multiple_local_modules_and_ignore_cycles() {
        let (dir, mut c) = setup();
        for (path, text) in [
            (
                "src/entry.ts",
                "// import { go } from './other'\nimport { run as go } from './bridge';\ngo();\n",
            ),
            ("src/bridge.ts", "export { action as run } from './api';\n"),
            (
                "src/no.ts",
                "import { action } from './missing';\naction();\n",
            ),
            (
                "src/cycle.ts",
                "import { action } from './loop';\naction();\n",
            ),
            ("src/loop.ts", "export { action } from './loop';\n"),
        ] {
            fs::write(dir.path().join(path), text).unwrap();
        }
        c.workspace = Some(Arc::new(
            Workspace::scan(dir.path(), &AtomicBool::new(false)).unwrap(),
        ));
        let results = resolve(&c, Origin::Workspace, "src/entry.ts", 3, "go");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].source.path, "src/api/index.ts");
        for path in ["src/no.ts", "src/cycle.ts"] {
            assert!(resolve(&c, Origin::Workspace, path, 2, "action").is_empty());
        }
    }
    #[test]
    fn comments_strings_assignments_and_identifiers_are_not_declarations() {
        let source = Source {
            origin: Origin::Workspace,
            version: Origin::Workspace,
            path: "app.ts".into(),
        };
        let code = "// const ping = 0\nif (x) ping(); // const ping = 0\nlet s = 'const ping = 5';\n/*\nconst ping = 1\n*/\nping = true;\nconst pingIt = 3;\n/* 😃 */ const ping = 2;";
        let r = find_definitions(
            code,
            &source,
            "ping",
            &declarations("ping").unwrap(),
            &AtomicBool::new(false),
        );
        assert_eq!(r, vec![source.at(9, "/* 😃 */ const ".len())]);
        let line = r#"'other'; object.ping(); load('./views/a.vue#L22')"#;
        assert!(!token_at(line, line.find("ping").unwrap()).unwrap().path);
        assert!(token_at(line, line.find("views").unwrap()).unwrap().path);
        assert!(token_at("标题", 2).is_none());
    }

    #[test]
    fn an_unchanged_bridge_preserves_the_original_side_in_both_directions() {
        let (tmp, mut c) = setup();
        fs::write(
            tmp.path().join("src/a.ts"),
            "// worktree\nfunction keep() {}",
        )
        .unwrap();
        fs::write(
            tmp.path().join("src/bridge.ts"),
            "import { keep } from './a';\nkeep();",
        )
        .unwrap();
        c.workspace = Some(Arc::new(
            Workspace::scan(tmp.path(), &AtomicBool::new(false)).unwrap(),
        ));
        for (side, n) in [(Origin::Before, 1), (Origin::After, 2)] {
            let bridge = c.source(side, "src/bridge.ts").unwrap();
            assert_eq!((bridge.origin, bridge.version), (Origin::Workspace, side));
            let target = resolve(&c, side, "src/bridge.ts", 2, "keep");
            assert_eq!((target[0].source.origin, target[0].line), (side, n));
        }
    }
    #[test]
    fn commonjs_and_namespace_members_prefer_their_import_even_with_collisions() {
        let (dir, c) = setup();
        for stmt in [
            "const { api: renamed } = require('./api');",
            "import * as renamed from './api';",
        ] {
            fs::write(
                dir.path().join("src/start.ts"),
                format!("{stmt}\nrenamed.action()"),
            )
            .unwrap();
            let result = resolve(&c, Origin::Workspace, "src/start.ts", 2, "action");
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].source.path, "src/api/index.ts");
        }
        assert!(declarations("if").is_none());
        let stop = AtomicBool::new(true);
        assert!(mask_literals("return 1", "a.js", &stop).is_empty());
    }
    #[test]
    fn navigation_has_a_separate_blob_limit_and_precise_match_offsets() {
        let (dir, c) = setup();
        let s = c.source(Origin::Before, "src/a.ts").unwrap();
        let blob = &c.versions[0]["src/a.ts"];
        let file = fs::File::options()
            .write(true)
            .open(dir.path().join("blobs").join(blob))
            .unwrap();
        file.set_len(crate::model::MAX_SOURCE + 1).unwrap();
        assert!(c.read(&s).unwrap_err().to_string().contains("8 MiB"));
        let stop = AtomicBool::new(false);
        let matches = c.search("keep", Origin::Before, true, &stop).unwrap();
        assert_eq!(matches.skipped, 1);
        fs::write(dir.path().join("src/other.ts"), "你好x xx\n\n😄x l\n  x").unwrap();
        let m = c.search("x", Origin::Workspace, true, &stop).unwrap();
        let lines = m
            .hits
            .iter()
            .filter(|r| r.location.source.path == "src/other.ts")
            .map(|r| (r.location.line, r.location.column))
            .collect::<Vec<_>>();
        assert_eq!(lines, vec![(1, 6), (3, 4), (4, 2)]);
    }
    #[test]
    fn snapshots_never_substitute_a_newer_copy() {
        let (_tmp, mut c) = setup();
        for (origin, n) in [(Origin::Before, 1), (Origin::After, 2)] {
            let results = resolve(&c, origin, "src/a.ts", n + 1, "keep");
            assert_eq!(results.len(), 1);
            assert_eq!((results[0].source.origin, results[0].line), (origin, n));
        }
        c.versions[0].insert("src/start.ts".into(), "".into());
        assert!(c.source(Origin::After, "src/start.ts").is_none());
        assert!(c.source(Origin::Workspace, "src/start.ts").is_some());
    }
    #[test]
    fn search_covers_unchanged_sources_and_supports_unicode_and_cancellation() {
        let (_tmp, c) = setup();
        let stop = AtomicBool::new(false);
        let m = c.search("你好🌎", Origin::Workspace, false, &stop).unwrap();
        assert_eq!(m.hits.len(), 1);
        let first = &m.hits[0];
        assert_eq!(&first.snippet[first.matched.clone()], "你好🌎");
        assert_eq!(
            c.search("ACTION", Origin::Workspace, false, &stop)
                .unwrap()
                .hits
                .len(),
            3
        );
        assert!(
            c.search("ACTION", Origin::Workspace, true, &stop)
                .unwrap()
                .hits
                .is_empty()
        );
        stop.store(true, Ordering::Relaxed);
        assert!(
            c.search("action", Origin::Workspace, false, &stop)
                .unwrap()
                .hits
                .is_empty()
        );
    }
}
