//! TypeScript / JavaScript module resolution inspired by `tsc` bundler/node
//! resolution. Strictly read-only and confined to the indexed snapshot and/or
//! the user-bound workspace root.
use crate::{model::relative, workspace::Workspace};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const EXTENSIONS: &[&str] = &[
    "ts", "tsx", "mts", "cts", "d.ts", "d.mts", "d.cts", "js", "jsx", "mjs", "cjs", "vue", "san",
    "svelte", "json", "less", "scss", "css", "rs", "py", "go", "java", "kt", "swift", "md", "html",
];
const EXPORT_CONDITIONS: &[&str] = &[
    "types",
    "import",
    "source",
    "development",
    "default",
    "require",
    "module",
];

#[derive(Clone, Debug, Default)]
struct PathRule {
    pattern: String,
    targets: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct TsConfig {
    base_url: Option<String>,
    paths: Vec<PathRule>,
    references: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct PackageInfo {
    dir: String,
    exports: Option<Value>,
    entry_fields: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TsIndex {
    configs: BTreeMap<String, TsConfig>,
    packages: BTreeMap<String, PackageInfo>,
    package_dirs: BTreeSet<String>,
}

impl TsIndex {
    pub fn build<'a>(
        all_paths: impl IntoIterator<Item = &'a str>,
        read: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let mut index = Self::default();
        let mut raw_configs: BTreeMap<String, (String, Value)> = BTreeMap::new();
        let mut path_set: BTreeSet<String> = BTreeSet::new();

        for path in all_paths {
            let name = path.rsplit('/').next().unwrap_or(path);
            let dir = parent_dir(path).to_owned();
            if name == "package.json" {
                path_set.insert(path.to_owned());
                index.package_dirs.insert(dir.clone());
                if let Some(text) = read(path)
                    && let Ok(val) = serde_json::from_str::<Value>(&text)
                    && let Some(info) = parse_package(&dir, &val)
                    && let Some(pkg_name) = val.get("name").and_then(Value::as_str)
                    && !pkg_name.trim().is_empty()
                {
                    index.packages.entry(pkg_name.to_owned()).or_insert(info);
                }
            } else if is_ts_config_name(name) {
                path_set.insert(path.to_owned());
                if let Some(text) = read(path)
                    && let Ok(val) = serde_json::from_str::<Value>(&strip_jsonc(&text))
                {
                    raw_configs.insert(path.to_owned(), (dir, val));
                }
            }
        }

        for path in raw_configs.keys() {
            let name = path.rsplit('/').next().unwrap_or(path);
            if !matches!(name, "tsconfig.json" | "jsconfig.json") {
                continue;
            }
            let dir = parent_dir(path).to_owned();
            // Prefer tsconfig.json over jsconfig.json in the same directory.
            if name == "jsconfig.json" && index.configs.contains_key(&dir) {
                continue;
            }
            let mut merged = TsConfig::default();
            let mut visited = BTreeSet::new();
            merge_tsconfig(
                path,
                &raw_configs,
                &index.packages,
                &mut merged,
                &mut visited,
                0,
            );
            index.configs.insert(dir, merged);
        }

        // Also index referenced tsconfigs even if not literally named tsconfig.json
        // (e.g. tsconfig.app.json) so solution-style repos work seamlessly.
        let ref_paths: Vec<String> = index
            .configs
            .values()
            .flat_map(|c| c.references.iter().cloned())
            .collect();
        for ref_path in ref_paths {
            let actual = if raw_configs.contains_key(&ref_path) {
                Some(ref_path)
            } else {
                let nested = join_rel(&ref_path, "tsconfig.json");
                nested.filter(|p| raw_configs.contains_key(p))
            };
            if let Some(actual) = actual {
                let dir = parent_dir(&actual).to_owned();
                if !index.configs.contains_key(&dir) {
                    let mut merged = TsConfig::default();
                    let mut visited = BTreeSet::new();
                    merge_tsconfig(
                        &actual,
                        &raw_configs,
                        &index.packages,
                        &mut merged,
                        &mut visited,
                        0,
                    );
                    index.configs.insert(dir, merged);
                }
            }
        }
        let _ = path_set;
        index
    }

    /// Resolve a module specifier from `from_path` against project files first,
    /// then fall back to workspace-confined `node_modules` lookups if provided.
    pub fn resolve(
        &self,
        from_path: &str,
        raw: &str,
        exists: &dyn Fn(&str) -> bool,
        workspace: Option<&Workspace>,
    ) -> Option<String> {
        let spec = raw.split(['?', '#']).next().unwrap_or_default().trim();
        if spec.is_empty() || spec.contains([':', '\\']) || spec.starts_with("//") {
            return None;
        }
        let from_dir = parent_dir(from_path);

        // 1. Relative specifier (`./`, `../`).
        if spec.starts_with('.') {
            let joined = join_rel(from_dir, spec)?;
            return resolve_file_candidates(&joined, exists);
        }

        // 2. Root-relative specifier (`/...`).
        if let Some(stripped) = spec.strip_prefix('/') {
            if let Some(pkg_root) = self.nearest_package_dir(from_dir)
                && !pkg_root.is_empty()
                && let Some(joined) = join_rel(pkg_root, stripped)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
            if let Some(joined) = join_rel("", stripped)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
            return None;
        }

        // 3. Nearest tsconfig.json / jsconfig.json `paths` and `baseUrl`.
        for cfg in self.applicable_configs(from_dir) {
            if let Some(hit) = resolve_tsconfig_paths(cfg, spec, exists) {
                return Some(hit);
            }
            if let Some(base) = &cfg.base_url
                && let Some(joined) = join_rel(base, spec)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
        }

        // 4. Monorepo workspace packages by `package.json` name.
        if let Some((pkg_name, subpath)) = split_package_spec(spec)
            && let Some(pkg) = self.packages.get(pkg_name)
            && let Some(hit) = resolve_in_package(pkg, subpath, exists)
        {
            return Some(hit);
        }

        // 5. Common `@/` / `~/` aliases relative to nearest package root, then repo root.
        if let Some(tail) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
            let mut bases = Vec::new();
            if let Some(pkg_root) = self.nearest_package_dir(from_dir)
                && !pkg_root.is_empty()
            {
                if let Some(src) = join_rel(pkg_root, "src") {
                    bases.push(src);
                }
                bases.push(pkg_root.to_owned());
            }
            bases.push("src".to_owned());
            bases.push(String::new());
            for base in bases {
                if let Some(joined) = join_rel(&base, tail)
                    && let Some(hit) = resolve_file_candidates(&joined, exists)
                {
                    return Some(hit);
                }
            }
        }

        // 6. Direct path fallback (repo root / sibling / src/).
        for base in ["", from_dir, "src"] {
            if let Some(joined) = join_rel(base, spec)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
        }

        // 7. On-demand, boundary-safe `node_modules` (and `@types`) lookup.
        if let Some(ws) = workspace
            && let Some((pkg_name, subpath)) = split_package_spec(spec)
            && let Some(hit) = resolve_node_modules(ws, from_dir, pkg_name, subpath)
        {
            return Some(hit);
        }

        None
    }

    fn nearest_package_dir<'a>(&self, from_dir: &'a str) -> Option<&'a str> {
        let mut dir = from_dir;
        loop {
            if self.package_dirs.contains(dir) {
                return Some(dir);
            }
            if dir.is_empty() {
                return None;
            }
            dir = parent_dir(dir);
        }
    }

    fn applicable_configs(&self, from_dir: &str) -> Vec<&TsConfig> {
        let mut out = Vec::new();
        let mut dir = from_dir;
        loop {
            if let Some(cfg) = self.configs.get(dir) {
                out.push(cfg);
            }
            if dir.is_empty() {
                break;
            }
            dir = parent_dir(dir);
        }
        out
    }
}

fn is_ts_config_name(name: &str) -> bool {
    matches!(name, "tsconfig.json" | "jsconfig.json")
        || (name.starts_with("tsconfig.") && name.ends_with(".json"))
}

pub(crate) fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub(crate) fn join_rel(parent: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = parent.split('/').filter(|p| !p.is_empty()).collect();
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
    if full.is_empty() {
        Some(String::new())
    } else {
        relative(&full).then_some(full)
    }
}

fn split_package_spec(spec: &str) -> Option<(&str, &str)> {
    if spec.starts_with('@') {
        let mut slashes = spec.match_indices('/');
        let _first = slashes.next()?.0;
        if let Some((second, _)) = slashes.next() {
            Some((&spec[..second], &spec[second + 1..]))
        } else {
            Some((spec, ""))
        }
    } else if let Some((pkg, sub)) = spec.split_once('/') {
        Some((pkg, sub))
    } else {
        Some((spec, ""))
    }
}

fn parse_package(dir: &str, val: &Value) -> Option<PackageInfo> {
    let mut entry_fields = Vec::new();
    for key in ["source", "types", "typings", "module", "main"] {
        if let Some(s) = val.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() && !entry_fields.iter().any(|old| old == trimmed) {
                entry_fields.push(trimmed.to_owned());
            }
        }
    }
    Some(PackageInfo {
        dir: dir.to_owned(),
        exports: val.get("exports").cloned(),
        entry_fields,
    })
}

fn merge_tsconfig(
    path: &str,
    all: &BTreeMap<String, (String, Value)>,
    packages: &BTreeMap<String, PackageInfo>,
    out: &mut TsConfig,
    visited: &mut BTreeSet<String>,
    depth: usize,
) {
    if depth >= 8 || !visited.insert(path.to_owned()) {
        return;
    }
    let Some((dir, val)) = all.get(path) else {
        return;
    };
    if let Some(extends) = val.get("extends") {
        let list: Vec<&str> = match extends {
            Value::String(s) => vec![s.as_str()],
            Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        for ext in list {
            if let Some(parent_path) = resolve_tsconfig_extend(dir, ext, all, packages) {
                merge_tsconfig(&parent_path, all, packages, out, visited, depth + 1);
            }
        }
    }
    if let Some(opts) = val.get("compilerOptions").and_then(Value::as_object) {
        if let Some(base) = opts.get("baseUrl").and_then(Value::as_str)
            && let Some(resolved_base) = join_rel(dir, base)
        {
            out.base_url = Some(resolved_base);
        }
        let anchor = opts
            .get("baseUrl")
            .and_then(Value::as_str)
            .and_then(|b| join_rel(dir, b))
            .unwrap_or_else(|| dir.clone());
        if let Some(paths) = opts.get("paths").and_then(Value::as_object) {
            for (pattern, value) in paths {
                let Some(arr) = value.as_array() else {
                    continue;
                };
                let targets: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(|t| join_rel(&anchor, t))
                    .collect();
                if targets.is_empty() {
                    continue;
                }
                if let Some(existing) = out.paths.iter_mut().find(|r| r.pattern == *pattern) {
                    existing.targets = targets;
                } else {
                    out.paths.push(PathRule {
                        pattern: pattern.clone(),
                        targets,
                    });
                }
            }
        }
    }
    if let Some(refs) = val.get("references").and_then(Value::as_array) {
        for r in refs {
            if let Some(p) = r.get("path").and_then(Value::as_str)
                && let Some(joined) = join_rel(dir, p)
            {
                out.references.push(joined);
            }
        }
    }
}

fn resolve_tsconfig_extend(
    dir: &str,
    ext: &str,
    all: &BTreeMap<String, (String, Value)>,
    packages: &BTreeMap<String, PackageInfo>,
) -> Option<String> {
    if ext.starts_with('.') {
        let base = join_rel(dir, ext)?;
        for cand in [base.clone(), format!("{base}.json"), format!("{base}/tsconfig.json")] {
            if all.contains_key(&cand) {
                return Some(cand);
            }
        }
        return None;
    }
    let (pkg_name, subpath) = split_package_spec(ext)?;
    let pkg = packages.get(pkg_name)?;
    let target = if subpath.is_empty() {
        "tsconfig.json".to_owned()
    } else {
        subpath.to_owned()
    };
    let base = join_rel(&pkg.dir, &target)?;
    for cand in [base.clone(), format!("{base}.json"), format!("{base}/tsconfig.json")] {
        if all.contains_key(&cand) {
            return Some(cand);
        }
    }
    None
}

fn resolve_tsconfig_paths(
    cfg: &TsConfig,
    spec: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    // Exact matches take precedence over wildcard rules.
    for rule in &cfg.paths {
        if rule.pattern == spec {
            for target in &rule.targets {
                if let Some(hit) = resolve_file_candidates(target, exists) {
                    return Some(hit);
                }
            }
        }
    }
    // Wildcard rules ordered by longest prefix before `*`.
    let mut wild: Vec<(&str, &str, &PathRule)> = cfg
        .paths
        .iter()
        .filter_map(|rule| {
            let (prefix, suffix) = rule.pattern.split_once('*')?;
            if suffix.contains('*') {
                return None;
            }
            Some((prefix, suffix, rule))
        })
        .collect();
    wild.sort_by_key(|(prefix, _, _)| std::cmp::Reverse(prefix.len()));
    for (prefix, suffix, rule) in wild {
        if spec.len() >= prefix.len() + suffix.len()
            && let Some(rest) = spec.strip_prefix(prefix).and_then(|s| s.strip_suffix(suffix))
        {
            for target in &rule.targets {
                let candidate = if let Some((t_pre, t_suf)) = target.split_once('*') {
                    format!("{t_pre}{rest}{t_suf}")
                } else {
                    target.clone()
                };
                let normalized = join_rel("", &candidate)?;
                if let Some(hit) = resolve_file_candidates(&normalized, exists) {
                    return Some(hit);
                }
            }
        }
    }
    None
}

fn resolve_in_package(
    pkg: &PackageInfo,
    subpath: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let key = if subpath.is_empty() {
        ".".to_owned()
    } else {
        format!("./{subpath}")
    };
    if let Some(exports) = &pkg.exports {
        for target in match_exports(exports, &key) {
            if let Some(joined) = join_rel(&pkg.dir, &target)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
        }
    }
    if subpath.is_empty() {
        for field in &pkg.entry_fields {
            if let Some(joined) = join_rel(&pkg.dir, field)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
        }
        for fallback in ["src/index", "index"] {
            if let Some(joined) = join_rel(&pkg.dir, fallback)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
        }
    } else {
        for prefix in ["", "src"] {
            let base = if prefix.is_empty() {
                pkg.dir.clone()
            } else {
                join_rel(&pkg.dir, prefix)?
            };
            if let Some(joined) = join_rel(&base, subpath)
                && let Some(hit) = resolve_file_candidates(&joined, exists)
            {
                return Some(hit);
            }
        }
    }
    None
}

fn match_exports(exports: &Value, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    match exports {
        Value::String(s) if key == "." => out.push(s.clone()),
        Value::Array(arr) if key == "." => {
            for item in arr {
                out.extend(match_exports(item, key));
            }
        }
        Value::Object(map) => {
            let is_subpath_map = map.keys().any(|k| k.starts_with('.'));
            if is_subpath_map {
                if let Some(val) = map.get(key) {
                    collect_export_targets(val, &mut out);
                }
                let mut wild: Vec<(&str, &str, &Value)> = map
                    .iter()
                    .filter_map(|(k, v)| {
                        let (pre, suf) = k.split_once('*')?;
                        if suf.contains('*') {
                            return None;
                        }
                        Some((pre, suf, v))
                    })
                    .collect();
                wild.sort_by_key(|(pre, _, _)| std::cmp::Reverse(pre.len()));
                for (pre, suf, val) in wild {
                    if key.len() >= pre.len() + suf.len()
                        && let Some(matched) =
                            key.strip_prefix(pre).and_then(|s| s.strip_suffix(suf))
                    {
                        let mut targets = Vec::new();
                        collect_export_targets(val, &mut targets);
                        for t in targets {
                            out.push(t.replace('*', matched));
                        }
                    }
                }
            } else if key == "." {
                collect_export_targets(exports, &mut out);
            }
        }
        _ => {}
    }
    out
}

fn collect_export_targets(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => out.push(s.clone()),
        Value::Array(items) => {
            for item in items {
                collect_export_targets(item, out);
            }
        }
        Value::Object(map) => {
            for cond in EXPORT_CONDITIONS {
                if let Some(next) = map.get(*cond) {
                    collect_export_targets(next, out);
                }
            }
            for (k, next) in map {
                if !EXPORT_CONDITIONS.contains(&k.as_str()) {
                    collect_export_targets(next, out);
                }
            }
        }
        _ => {}
    }
}

fn resolve_node_modules(
    ws: &Workspace,
    from_dir: &str,
    pkg_name: &str,
    subpath: &str,
) -> Option<String> {
    let exists = |p: &str| ws.package_file_exists(p);
    let types_name = pkg_name
        .strip_prefix('@')
        .map_or_else(|| pkg_name.to_owned(), |rest| rest.replace('/', "__"));
    let mut dir = from_dir;
    loop {
        for cand_name in [pkg_name.to_owned(), format!("@types/{types_name}")] {
            let pkg_dir = if dir.is_empty() {
                format!("node_modules/{cand_name}")
            } else {
                format!("{dir}/node_modules/{cand_name}")
            };
            let pkg_json = format!("{pkg_dir}/package.json");
            if let Ok(bytes) = ws.read_package_file(&pkg_json)
                && let Ok(text) = std::str::from_utf8(&bytes)
                && let Ok(val) = serde_json::from_str::<Value>(text)
                && let Some(info) = parse_package(&pkg_dir, &val)
                && let Some(hit) = resolve_in_package(&info, subpath, &exists)
            {
                return Some(hit);
            }
            let direct = if subpath.is_empty() {
                format!("{pkg_dir}/index")
            } else {
                format!("{pkg_dir}/{subpath}")
            };
            if let Some(hit) = resolve_file_candidates(&direct, &exists) {
                return Some(hit);
            }
        }
        if dir.is_empty() {
            break;
        }
        dir = parent_dir(dir);
    }
    None
}

pub(crate) fn resolve_file_candidates(root: &str, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    if root.is_empty() {
        return None;
    }
    if exists(root) {
        return Some(root.to_owned());
    }
    // TypeScript ESM/NodeNext: `.js` / `.jsx` / `.mjs` / `.cjs` map to TS sources and `.d.ts`.
    for (from_ext, targets) in [
        (".js", &["ts", "tsx", "d.ts"][..]),
        (".jsx", &["tsx", "ts", "d.ts"][..]),
        (".mjs", &["mts", "d.mts"][..]),
        (".cjs", &["cts", "d.cts"][..]),
    ] {
        if let Some(stem) = root.strip_suffix(from_ext) {
            for ext in targets {
                let cand = format!("{stem}.{ext}");
                if exists(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    for ext in EXTENSIONS {
        let cand = format!("{root}.{ext}");
        if exists(&cand) {
            return Some(cand);
        }
    }
    for ext in EXTENSIONS {
        let cand = format!("{root}/index.{ext}");
        if exists(&cand) {
            return Some(cand);
        }
    }
    for special in ["mod.rs", "__init__.py"] {
        let cand = format!("{root}/{special}");
        if exists(&cand) {
            return Some(cand);
        }
    }
    None
}

/// Strip `//` line comments, `/* */` block comments, and trailing commas from
/// JSONC files (`tsconfig.json` / `jsconfig.json`), preserving string literals.
pub(crate) fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escape = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            no_comments.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            no_comments.push(b);
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                if bytes[i] == b'\n' {
                    no_comments.push(b'\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            no_comments.push(b);
            i += 1;
        }
    }
    // Remove trailing commas before `}` or `]` outside strings.
    let mut out = Vec::with_capacity(no_comments.len());
    in_string = false;
    escape = false;
    let mut j = 0;
    while j < no_comments.len() {
        let b = no_comments[j];
        if in_string {
            out.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push(b);
            j += 1;
        } else if b == b',' {
            let mut k = j + 1;
            while k < no_comments.len() && no_comments[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < no_comments.len() && matches!(no_comments[k], b'}' | b']') {
                j += 1;
                continue;
            }
            out.push(b);
            j += 1;
        } else {
            out.push(b);
            j += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn strip_jsonc_handles_comments_trailing_commas_and_strings() {
        let raw = r#"{
            // comment with "quotes"
            "url": "https://example.com/a/*b*/",
            "paths": {
                "@/*": ["src/*",], /* block */
            },
        }"#;
        let parsed: Value = serde_json::from_str(&strip_jsonc(raw)).unwrap();
        assert_eq!(parsed["url"], "https://example.com/a/*b*/");
        assert_eq!(parsed["paths"]["@/*"][0], "src/*");
    }

    #[test]
    fn resolves_tsconfig_extends_paths_baseurl_and_monorepo_packages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let files = [
            (
                "tsconfig.base.json",
                r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@shared/*": ["packages/shared/src/*",], }, }, }"#,
            ),
            (
                "packages/app/tsconfig.json",
                r#"{ "extends": "../../tsconfig.base.json", "compilerOptions": { "paths": { "@/*": ["src/*"], }, }, }"#,
            ),
            ("packages/app/package.json", r#"{ "name": "@demo/app" }"#),
            (
                "packages/app/src/page/index.ts",
                "import { util } from '@/util';\n",
            ),
            ("packages/app/src/util.ts", "export const util = 1;\n"),
            (
                "packages/shared/package.json",
                r#"{
                    "name": "@acme/shared-util",
                    "exports": {
                        ".": { "types": "./src/index.ts", "default": "./dist/index.js" },
                        "./helpers/*": "./src/helpers/*.ts"
                    }
                }"#,
            ),
            (
                "packages/shared/src/index.ts",
                "export const hitSample = () => true;\n",
            ),
            (
                "packages/shared/src/helpers/time.ts",
                "export const now = () => 0;\n",
            ),
            (
                "packages/shared/src/types.d.ts",
                "export interface Sample { id: string; }\n",
            ),
        ];
        for (rel, body) in files {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let ws = Workspace::scan(root, &AtomicBool::new(false)).unwrap();
        let index = TsIndex::build(ws.paths.iter().map(String::as_str), |p| {
            ws.read(p).ok().and_then(|b| String::from_utf8(b).ok())
        });
        let exists = |p: &str| ws.paths.contains(p);
        let from = "packages/app/src/page/index.ts";
        assert_eq!(
            index.resolve(from, "@/util", &exists, Some(&ws)).as_deref(),
            Some("packages/app/src/util.ts")
        );
        assert_eq!(
            index
                .resolve(from, "@/util.js", &exists, Some(&ws))
                .as_deref(),
            Some("packages/app/src/util.ts")
        );
        assert_eq!(
            index
                .resolve(from, "@acme/shared-util", &exists, Some(&ws))
                .as_deref(),
            Some("packages/shared/src/index.ts")
        );
        assert_eq!(
            index
                .resolve(from, "@acme/shared-util/helpers/time", &exists, Some(&ws))
                .as_deref(),
            Some("packages/shared/src/helpers/time.ts")
        );
        assert_eq!(
            index
                .resolve(from, "@shared/types", &exists, Some(&ws))
                .as_deref(),
            Some("packages/shared/src/types.d.ts")
        );
    }

    #[test]
    fn resolves_node_modules_within_workspace_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/index.ts"), "import san from 'san';\n").unwrap();
        fs::create_dir_all(root.join("node_modules/san/types")).unwrap();
        fs::write(
            root.join("node_modules/san/package.json"),
            r#"{ "name": "san", "types": "./types/index.d.ts" }"#,
        )
        .unwrap();
        fs::write(
            root.join("node_modules/san/types/index.d.ts"),
            "export class Component {}\n",
        )
        .unwrap();
        // Also verify symlink escaping outside workspace is rejected.
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("index.d.ts"), "export const bad = 1;").unwrap();
        fs::create_dir_all(root.join("node_modules/evil")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("index.d.ts"),
            root.join("node_modules/evil/index.d.ts"),
        )
        .unwrap();

        let ws = Workspace::scan(root, &AtomicBool::new(false)).unwrap();
        let index = TsIndex::build(ws.paths.iter().map(String::as_str), |p| {
            ws.read(p).ok().and_then(|b| String::from_utf8(b).ok())
        });
        let exists = |p: &str| ws.paths.contains(p);
        assert_eq!(
            index
                .resolve("src/index.ts", "san", &exists, Some(&ws))
                .as_deref(),
            Some("node_modules/san/types/index.d.ts")
        );
        assert!(
            index
                .resolve("src/index.ts", "evil", &exists, Some(&ws))
                .is_none()
        );
    }
}
