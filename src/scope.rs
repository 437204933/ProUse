//! View-only exclusions. Never alter the manifest, plan, blob references or file IDs.
use crate::model::{FileEntry, Ids, Module};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    Feature,
    Test,
    Document,
}

fn test_dir(part: &str) -> bool {
    if matches!(
        part,
        "__tests__"
            | "__test__"
            | "test"
            | "tests"
            | "e2e"
            | "__snapshots__"
            | "__mocks__"
            | "androidtest"
            | "uitests"
            | "cypress"
    ) || part.ends_with("-e2e")
        || part.ends_with("_e2e")
    {
        return true;
    }
    // Compound *test(s) names only apply to standard suites, not e.g. an ab-test package.
    part.rsplit_once(['-', '_'])
        .is_some_and(|(prefix, suffix)| {
            matches!(suffix, "test" | "tests")
                && matches!(
                    prefix,
                    "unit"
                        | "integration"
                        | "e2e"
                        | "component"
                        | "acceptance"
                        | "functional"
                        | "regression"
                        | "ui"
                        | "smoke"
                        | "end-to-end"
                )
        })
}

fn classify_path(path: &str) -> Category {
    let lower = path.to_ascii_lowercase();
    let (parent, name) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let directory = |names: &[&str]| parent.split('/').any(|part| names.contains(&part));

    // A guide is still a document inside a test suite. Scripts in docs/ may ship.
    let document = matches!(
        ext,
        "md" | "markdown" | "mdown" | "mkd" | "rst" | "adoc" | "asciidoc"
    ) || (matches!(ext, "" | "txt")
        && matches!(
            stem,
            "readme"
                | "changelog"
                | "changes"
                | "license"
                | "licence"
                | "notice"
                | "contributing"
                | "authors"
                | "history"
                | "maintainers"
                | "code_of_conduct"
                | "copying"
                | "news"
        ))
        || (matches!(ext, "txt" | "pdf" | "doc" | "docx" | "odt")
            && directory(&["doc", "docs", "documentation"]));
    if document {
        return Category::Document;
    }
    if parent.split('/').any(test_dir) {
        return Category::Test;
    }

    // spec/ can hold schemas. Require a code extension and a test naming convention
    // outside test directories, so that api.spec.json and an RPM .spec remain visible.
    const CODE: &[&str] = &[
        "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "vue", "svelte", "san", "coffee",
        "py", "rb", "go", "rs", "php", "java", "kt", "kts", "scala", "swift", "m", "mm", "cs",
        "dart", "c", "cc", "cpp", "cxx", "ex", "exs", "clj", "lua", "sh", "bash", "groovy",
    ];
    // A bare spec.ts may define a schema. AB tests are also a production feature.
    if matches!(
        stem,
        "ab-test"
            | "ab_test"
            | "a-b-test"
            | "a_b_test"
            | "abtest"
            | "ab-tests"
            | "ab_tests"
            | "a-b-tests"
            | "a_b_tests"
            | "abtests"
    ) {
        return Category::Feature;
    }
    let dot_test = stem
        .split('.')
        .enumerate()
        .any(|(i, part)| matches!(part, "test" | "e2e") || (i > 0 && part == "spec"));
    let suffix = ["_spec", "_test", "_tests", "-spec", "-test", "-tests"]
        .iter()
        .any(|suffix| stem.ends_with(suffix));
    // JobSpec.java and ABTest.swift are plausible production models.
    let class_test = matches!(
        ext,
        "java" | "kt" | "scala" | "cs" | "php" | "swift" | "groovy"
    ) && !directory(&["main", "sources", "lib", "production"])
        && path
            .rsplit('/')
            .next()
            .and_then(|f| f.rsplit_once('.'))
            .is_some_and(|(class, _)| {
                ["Test", "Tests", "Spec"]
                    .iter()
                    .any(|suffix| class.ends_with(suffix))
            });
    let convention = (ext == "py" && stem.starts_with("test_"))
        || (ext == "rb" && directory(&["spec"]) && matches!(stem, "spec_helper" | "rails_helper"));
    if (CODE.contains(&ext) && (dot_test || suffix || class_test || convention))
        || (ext == "snap" && dot_test)
        || ext == "feature"
    {
        return Category::Test;
    }
    Category::Feature
}

fn classify(file: &FileEntry) -> Category {
    // Losing or gaining a production path is itself a functional change.
    match (file.old_path.as_deref(), file.new_path.as_deref()) {
        (Some(old), Some(new)) if old != new => match (classify_path(old), classify_path(new)) {
            (Category::Feature, _) | (_, Category::Feature) => Category::Feature,
            (_, new) => new,
        },
        _ => classify_path(file.path()),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scope {
    excluded: Ids,
    pub tests: usize,
    pub documents: usize,
}

pub static ALL: Scope = Scope {
    excluded: Ids::new(),
    tests: 0,
    documents: 0,
};

impl Scope {
    pub(crate) fn features(files: &[FileEntry]) -> Self {
        let mut scope = Self::default();
        for file in files {
            match classify(file) {
                Category::Feature => continue,
                Category::Test => scope.tests += 1,
                Category::Document => scope.documents += 1,
            }
            scope.excluded.insert(file.id.clone());
        }
        scope
    }

    pub fn active(&self) -> bool {
        !self.excluded.is_empty()
    }

    pub fn count(&self) -> usize {
        self.excluded.len()
    }

    pub fn includes(&self, id: &str) -> bool {
        !self.excluded.contains(id)
    }

    pub fn show_group(&self, group: &Module) -> bool {
        // A genuinely empty group is a draft error, not a group hidden by the filter.
        group.file_ids.is_empty() || group.file_ids.iter().any(|id| self.includes(id))
    }

    pub fn files<'a>(&self, ids: &'a [String]) -> Cow<'a, [String]> {
        if !self.active() || ids.iter().all(|id| self.includes(id)) {
            Cow::Borrowed(ids)
        } else {
            Cow::Owned(ids.iter().filter(|id| self.includes(id)).cloned().collect())
        }
    }

    pub fn progress(&self, ids: &[String], read: &Ids) -> (usize, usize) {
        ids.iter()
            .filter(|id| self.includes(id))
            .fold((0, 0), |(n, total), id| {
                (n + usize::from(read.contains(id)), total + 1)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_naming_conventions_and_helpers() {
        for path in [
            "widget.spec.ts",
            "form.SPEC.TSX",
            "experiments/ab-test.spec.ts",
            "tests/spec.ts",
            "a.test.mjs",
            "pkg/router.spec.cjs",
            "screen.spec.native.jsx",
            "widget.e2e.ts",
            "x.spec.vue",
            "a.spec.san",
            "test/fixture.json",
            "nested/Tests/a.png",
            "pkg/__tests__/setup.js",
            "__snapshots__/unit.js.snap",
            "ui-e2e/helpers.ts",
            "e2e/support.ts",
            "api_test.go",
            "test_api.py",
            "unit_spec.rb",
            "router.test.ts.snap",
            "InputTests.swift",
            "RunnerTest.java",
            "FormSpec.kt",
            "unit_tests/cases.json",
            "pkg/integration-tests/setup.ts",
            "e2e_tests/bootstrap.py",
            "spec/spec_helper.rb",
        ] {
            assert_eq!(classify_path(path), Category::Test, "{path}");
        }
    }

    #[test]
    fn only_unambiguous_documents() {
        for path in [
            "notes.MD",
            "docs/spec/api.md",
            "tests/README.md",
            "readme",
            "README.TXT",
            "CHANGELOG",
            "LICENSE",
            "docs/quickstart.txt",
            "doc/spec.pdf",
            "api.rst",
            "guide.asciidoc",
            "path/x.markdown",
        ] {
            assert_eq!(classify_path(path), Category::Document, "{path}");
        }
        for path in [
            "src/contest.ts",
            "app/src/main/java/jobs/JobSpec.java",
            "Sources/Live/ABTest.swift",
            "experiments/ab-test/flags.ts",
            "api/spec/openapi.yaml",
            "api/specs/service.proto",
            "domain/spec/JobSpec.ts",
            "interfaces/spec.ts",
            "src/ab-test.ts",
            "src/ab-tests.ts",
            "src/ab_tests.ts",
            "lib/ab_test.swift",
            "experiment/ABTest.java",
            "specification.tsx",
            "src/testimonials.ts",
            "latest/index.js",
            "docs/site.ts",
            "docs/styles.css",
            "docsify/entry.js",
            "public/terms.pdf",
            "fixtures/badge.json",
            "test-utils.ts",
            "mocks/server.ts",
            "readme.js",
            "config/openapi.spec.json",
            "packaging/build.spec",
            "src/logging.spec.yaml",
            "templates/greeting.txt",
            "docs/interactive.mdx",
            "assets/spec.svg",
            "config.yml",
        ] {
            assert_eq!(classify_path(path), Category::Feature, "{path}");
        }
    }

    #[test]
    fn deletions_additions_and_cross_scope_renames() {
        let classify_change = |old: Option<&str>, new: Option<&str>| {
            classify(&FileEntry {
                old_path: old.map(str::to_owned),
                new_path: new.map(str::to_owned),
                ..Default::default()
            })
        };
        let feature = Some("src/prod.ts");
        let test = Some("src/prod.spec.ts");
        let doc = Some("guide.md");
        assert_eq!(classify_change(test, None), Category::Test);
        assert_eq!(classify_change(None, doc), Category::Document);
        assert_eq!(classify_change(test, doc), Category::Document);
        assert_eq!(classify_change(doc, test), Category::Test);
        for (a, b) in [
            (feature, doc),
            (feature, test),
            (test, feature),
            (doc, feature),
        ] {
            assert_eq!(classify_change(a, b), Category::Feature);
        }
    }
}
