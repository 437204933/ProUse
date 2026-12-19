//! Read-only source lookup. The version of a changed file always comes from the
//! selected snapshot side. Unchanged workspace matches are labelled separately.
use crate::{
    model::{Snapshot, blob, relative},
    workspace::Workspace,
};
use anyhow::{Context, Result, ensure};
use regex::{Regex, RegexBuilder};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc, LazyLock,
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
            Self::Before => "旧版",
            Self::After => "新版",
            Self::Workspace => "工作区",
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
            self.workspace
                .as_ref()
                .context("尚未关联工作区")?
                .read(&s.path)?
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
        let path = raw.split(['?', '#']).next().unwrap_or_default();
        if path.is_empty() || path.contains([':', '\\']) || path.starts_with("//") {
            return None;
        }
        let mut roots: Vec<String> = vec![];
        let parent = from.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        if path.starts_with('.') {
            roots.push(join(parent, path)?);
        } else if let Some(tail) = path.strip_prefix("@/").or_else(|| path.strip_prefix("~/")) {
            roots.push(join("src", tail)?);
            if let Some(near) = join("", tail) {
                roots.push(near);
            }
        } else {
            let p = path.trim_start_matches('/');
            roots.push(join("", p)?);
            if let Some(near) = join(parent, p) {
                roots.push(near);
            }
            roots.push(join("src", p)?);
        }
        for root in roots {
            let mut candidates = vec![root.clone()];
            for suffix in [
                "ts", "tsx", "js", "jsx", "mjs", "mts", "cjs", "vue", "san", "svelte", "json",
                "css", "scss", "less", "rs", "py", "go", "java", "kt", "swift", "md", "html",
            ] {
                candidates.push(format!("{root}.{suffix}"));
                candidates.push(format!("{root}/index.{suffix}"));
            }
            if let Some(stem) = root.strip_suffix(".js") {
                candidates.extend([format!("{stem}.ts"), format!("{stem}.tsx")]);
            }
            candidates.extend([format!("{root}/mod.rs"), format!("{root}/__init__.py")]);
            for path in candidates {
                if let Some(dest) = self.source(from.version, &path) {
                    return Some(dest);
                }
            }
        }
        None
    }

    /// Follow named barrel exports, including aliases. The depth limit also
    /// bounds cyclic or hostile imports and keeps a hover inexpensive.
    fn follow_export(
        &self,
        source: &Source,
        text: &str,
        name: &str,
        stop: &AtomicBool,
        preview: &mut Option<&mut DefinitionPreview>,
    ) -> Option<Vec<Location>> {
        static EXPORT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r#"(?m)\bexport\s+(?:type\s+)?\{(?P<names>[\w$\s,]+)\}\s*from\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
        });
        let mut path = source.clone();
        let mut file = std::borrow::Cow::Borrowed(text);
        let mut symbol = name.to_owned();
        let mut seen = BTreeSet::new();
        for depth in 0..8 {
            if stop.load(Ordering::Relaxed) || !seen.insert((path.clone(), symbol.clone())) {
                return Some(vec![]);
            }
            let mut mask = None;
            let next = EXPORT.captures_iter(&file).find_map(|caps| {
                let clean = mask.get_or_insert_with(|| mask_literals(&file, &path.path, stop));
                if *clean.as_bytes().get(caps.get(0)?.start())? == b' ' {
                    return None;
                }
                caps["names"].split(',').find_map(|part| {
                    let part = part.trim();
                    let part = part.strip_prefix("type ").unwrap_or(part);
                    let (from, to) = part.split_once(" as ").unwrap_or((part, part));
                    (to.trim() == symbol)
                        .then(|| (caps["path"].to_string(), from.trim().to_string()))
                })
            });
            let Some((raw, remote)) = next else {
                if depth == 0 {
                    return None;
                }
                let hits = find_definitions(&file, &path, &symbol, &declarations(&symbol)?, stop);
                if let Some(hit) = hits.first() {
                    DefinitionPreview::capture(preview, &file, hit.line);
                }
                return Some(hits);
            };
            let Some(dest) = self.resolve_path(&path, &raw) else {
                return Some(vec![]);
            };
            let Ok(data) = self.read(&dest) else {
                return Some(vec![]);
            };
            path = dest;
            file = std::borrow::Cow::Owned(data);
            symbol = remote;
        }
        Some(vec![])
    }
    /// Resolution is intentionally local. Prefer an explicit import, then a local
    /// declaration. Never claim a same-name reference is a definition.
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
        let Some(re) = declarations(name) else {
            return vec![];
        };
        if let Some(binding) = binding_for(&current, name, link, stop) {
            if stop.load(Ordering::Relaxed) {
                return vec![];
            }
            let Some(target) = self.resolve_path(&link.source, &binding.path) else {
                return vec![];
            };
            let Ok(text) = self.read(&target) else {
                return vec![];
            };
            if binding.name == "*" {
                DefinitionPreview::capture(&mut preview, &text, 1);
                return vec![target.at(1, 0)];
            }
            if let Some(loc) = self.follow_export(&target, &text, &binding.name, stop, &mut preview)
            {
                return loc;
            }
            if let Some(actual) = declarations(&binding.name) {
                let matches = find_definitions(&text, &target, &binding.name, &actual, stop);
                if let Some(hit) = matches.first() {
                    DefinitionPreview::capture(&mut preview, &text, hit.line);
                    return matches;
                }
            }
            if binding.default {
                let line = text
                    .lines()
                    .position(|l| l.trim_start().starts_with("export default"))
                    .unwrap_or_default()
                    + 1;
                DefinitionPreview::capture(&mut preview, &text, line);
                return vec![target.at(line, 0)];
            }
            // An explicit binding must never land on a global namesake.
            return vec![];
        }
        let mut local = find_definitions(&current, &link.source, name, &re, stop);
        local.sort_by_key(|loc| loc.line.abs_diff(link.line));
        if let Some(hit) = local.first() {
            DefinitionPreview::capture(&mut preview, &current, hit.line);
            return local;
        }
        // Imports and local symbols are always resolved first. Background
        // speculation has a small budget. A deliberate click still searches
        // the entire source index, up to the normal choice limit.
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
                for def in find_definitions(&text, &s, name, &re, stop) {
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

fn is_code(path: &str) -> bool {
    path.rsplit('.').next().is_some_and(|ext| {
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

fn join(parent: &str, path: &str) -> Option<String> {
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
        \b(?:function\s*\*?|class|interface|type|enum|trait|struct|union|namespace|const|let|var|fn|def|func|mod|static|val|record|protocol|actor|object)\s+(?:mut\s+)?(?P<n>{name})(?:[^\w$]|$)
        | ^\s*(?:(?:pub|protected|public|private|static|async|override|final|get|set)\s+)*(?P<m>{name})\s*(?:<[^;{{}}]+>)?\s*\([^;{{}}]*\)\s*(?::[^;{{}}]+)?\s*\{{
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
        if let Some(m) = re
            .captures(line)
            .and_then(|c| c.name("n").or_else(|| c.name("m")).or_else(|| c.name("p")))
        {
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
fn binding_for(text: &str, name: &str, link: &Link, stop: &AtomicBool) -> Option<Binding> {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?m)\b(?:import|export)\s+(?:type\s+)?(?P<names>[\w$\s{},*]+?)\s+from\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
    });
    static REQUIRE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?m)\b(?:const|let|var)\s+(?P<names>[\w$\s{},:]+)=\s*require\s*\(\s*["'](?P<path>[^'"\r\n]+)["']"#).unwrap()
    });
    // The spelling before "as" is local to its import clause, even when
    // another clause introduces a local with that spelling.
    let start = match link.line {
        0 => return None,
        1 => 0,
        n => text.match_indices('\n').nth(n - 2)?.0 + 1,
    };
    let at = start + link.token.range.start;
    let prefix = text.get(start..at)?;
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
        let clean = mask.get_or_insert_with(|| mask_literals(text, &link.source.path, stop));
        if *clean.as_bytes().get(pos)? == b' ' {
            continue;
        }
        let path = &found["path"];
        let capture = found.name("names")?;
        let names = capture.as_str();
        let mut base = capture.start();
        let exporting = found[0].starts_with("export");
        for part in names.split(',') {
            let inside = (base..base + part.len()).contains(&at);
            base += part.len() + 1;
            let clean = part.trim().trim_matches(['{', '}']).trim();
            let clean = clean.strip_prefix("type ").unwrap_or(clean);
            let (remote, local) = clean
                .split_once(" as ")
                .or_else(|| clean.split_once(':'))
                .unwrap_or((clean, clean));
            let local = local.trim();
            if local == name || (inside && remote.trim() == name) {
                let binding = Binding {
                    path: path.into(),
                    name: remote.trim().into(),
                    default: !part.contains('{')
                        && !names.trim_start().starts_with('{')
                        && names.split(',').next() == Some(part),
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
                && prefix
                    .trim_end()
                    .strip_suffix(&format!("{local}."))
                    .is_some_and(|prefix| !prefix.chars().next_back().is_some_and(word_char))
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
