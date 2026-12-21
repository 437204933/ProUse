//! Fold implementation detail into a short, read-only list of outcomes.
//! Navigation never rewrites a plan or its file ownership.
use crate::{
    model::{Ids, Module, Plan},
    scope::Scope,
    trf,
};
use std::collections::{HashMap, HashSet};

pub const MAX_FEATURES: usize = 10;

#[derive(Clone, Debug)]
pub struct FeatureView {
    pub title: String,
    pub summary: String,
    pub members: Vec<usize>,
    pub files: Vec<String>,
}

impl FeatureView {
    pub fn contains(&self, plan: &Plan, id: &str) -> bool {
        self.members.iter().any(|&i| plan.modules[i].id == id)
    }

    pub fn groups<'a>(&'a self, plan: &'a Plan) -> impl Iterator<Item = &'a Module> {
        self.members.iter().map(|&i| &plan.modules[i])
    }

    pub fn file_owner<'a>(&'a self, plan: &'a Plan, id: &str) -> Option<&'a Module> {
        self.groups(plan).find(|m| m.contains(id))
    }
}

/// Keep paths out of previews of older plans without modifying stored data.
fn concise(value: &str, limit: usize) -> String {
    static FILE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?ix)
        [\x60（(]?
        (?:[./~@\\]*[a-z0-9@_$.-]+[/\\])*
        [a-z0-9@_$-][a-z0-9@_$.-]*\.
        (?:tsx?|jsx?|vue|san|svelte|mdx?|txt|css|scss|less|html?|json|yaml|yml|xml|svg|rs|py|go|kt|swift|java|cpp|hpp|[ch]|sh|sql|png|jpg|rb|php)
        (?-u:\b)(?::\d+)?[\x60）)]?").unwrap()
    });
    let s = if value.contains('.') {
        FILE.replace_all(value, "")
    } else {
        std::borrow::Cow::Borrowed(value)
    };
    let s = s.trim_matches(|c: char| c.is_whitespace() || "，、·:：-—|/".contains(c));
    let s = s
        .strip_prefix("中的")
        .or_else(|| s.strip_prefix("中，"))
        .unwrap_or(s)
        .trim();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > limit {
        format!("{}…", s.chars().take(limit - 1).collect::<String>())
    } else {
        s
    }
}

fn sentence(value: &str) -> String {
    let line = value
        .trim()
        .split_inclusive(['。', '！', '？', '\n'])
        .next()
        .unwrap_or_default()
        .trim();
    concise(line, 72)
}

fn terms(value: &str) -> HashSet<String> {
    let mut keys = HashSet::new();
    for part in value.split(|c: char| !c.is_alphanumeric()) {
        if part.is_ascii() {
            if part.len() > 2 {
                keys.insert(part.to_lowercase());
            }
        } else {
            for chars in part.chars().collect::<Vec<_>>().windows(2) {
                keys.insert(chars.iter().collect());
            }
        }
    }
    keys
}

// Old plans have no feature labels. Prefer cuts where both shared files and
// common words stop. Constrain group size so a long run of ties stays legible.
fn legacy_sections(items: Vec<FeatureView>, plan: &Plan) -> Vec<FeatureView> {
    let n = items.len();
    if n <= MAX_FEATURES {
        return items;
    }
    let named = |v: &FeatureView| plan.modules[v.members[0]].feature.is_some();
    // Keep deliberate outcomes intact where possible. For an 11-outcome
    // plan only a single adjacent pair should need to share a heading.
    let target = if items.iter().any(named) {
        MAX_FEATURES
    } else {
        n.div_ceil(4).clamp(7, MAX_FEATURES)
    };
    let min_items = if n < 2 * target { 1 } else { 2 };
    let width = n.div_ceil(target);
    let mut batches = vec![];
    let mut start = 0;
    for left in (1..=target).rev() {
        let ideal = (n - start).div_ceil(left);
        let end = if left == 1 {
            n
        } else {
            let earliest = (start + ideal.saturating_sub(1).max(min_items))
                .max(n.saturating_sub((width + 1) * (left - 1)));
            let latest = (start + ideal + 1).min(n - min_items * (left - 1));
            (earliest..=latest)
                .min_by_key(|&cut| {
                    let (a, b) = (&items[cut - 1], &items[cut]);
                    let files: HashSet<_> = a.files.iter().collect();
                    let link = b
                        .files
                        .iter()
                        .filter(|id| files.contains(id))
                        .take(4)
                        .count();
                    let topic = terms(&a.title).intersection(&terms(&b.title)).count();
                    let merges = items[start..cut].iter().filter(|v| named(v)).count();
                    let absorbed = if cut - start == 1 { 0 } else { merges };
                    (absorbed, link + 2 * topic, cut.abs_diff(start + ideal))
                })
                .unwrap_or(start + ideal)
        };
        let chunk = &items[start..end];
        if chunk.len() == 1 {
            batches.push(chunk[0].clone());
            start = end;
            continue;
        }
        let names = chunk.iter().map(|v| v.title.as_str()).collect::<Vec<_>>();
        let prefix = names[0]
            .chars()
            .enumerate()
            .take_while(|(i, c)| names.iter().all(|s| s.chars().nth(*i) == Some(*c)))
            .map(|(_, c)| c)
            .collect::<String>();
        let prefix = prefix.trim_matches(|c: char| !c.is_alphanumeric());
        let title = if prefix.chars().count() >= 2 && prefix.chars().any(|c| !c.is_ascii_digit()) {
            prefix.to_string()
        } else {
            format!("{} · {}", names[0], names[names.len() - 1])
        };
        let mut seen = Ids::new();
        batches.push(FeatureView {
            title,
            summary: {
                let parts = chunk
                    .iter()
                    .map(|v| v.summary.trim_end_matches(['。', '！', '？', '!', '?']))
                    .collect::<Vec<_>>();
                if parts.iter().all(|s| !s.is_empty())
                    && parts.iter().map(|s| s.chars().count()).sum::<usize>() + parts.len() <= 72
                {
                    format!("{}。", parts.join("，"))
                } else {
                    sentence(&format!("涵盖{}。", names.join("、")))
                }
            },
            members: chunk
                .iter()
                .flat_map(|v| v.members.iter().copied())
                .collect(),
            files: chunk
                .iter()
                .flat_map(|v| v.files.iter())
                .filter(|id| seen.insert((*id).clone()))
                .cloned()
                .collect(),
        });
        start = end;
    }
    batches
}

pub fn features(plan: &Plan, scope: &Scope) -> Vec<FeatureView> {
    let mut output: Vec<FeatureView> = vec![];
    let mut by_name = HashMap::<&str, usize>::new();
    let mut owners = HashSet::new();
    for (i, module) in plan.modules.iter().enumerate() {
        if !scope.show_group(module) {
            continue;
        }
        let pos = match &module.feature {
            Some(f) => *by_name.entry(f.title.as_str()).or_insert(output.len()),
            None => output.len(),
        };
        if pos == output.len() {
            let (title, summary) = match &module.feature {
                Some(f) => (&f.title, &f.summary),
                None => (&module.title, &module.purpose),
            };
            let title = concise(title, 36);
            let summary = sentence(summary);
            let title = if title.chars().any(char::is_alphanumeric) {
                title
            } else if summary.chars().any(char::is_alphanumeric) {
                concise(summary.trim_end_matches('。'), 28)
            } else {
                trf!("功能点 {}", "Feature {}", pos + 1)
            };
            output.push(FeatureView {
                title,
                summary,
                members: vec![],
                files: vec![],
            });
        }
        output[pos].members.push(i);
        output[pos].files.extend(
            module
                .file_ids
                .iter()
                .filter(|id| scope.includes(id) && owners.insert((pos, id.as_str())))
                .cloned(),
        );
    }
    let mut list = legacy_sections(output, plan);
    let mut seen = HashSet::new();
    for feature in &mut list {
        let name = concise(&feature.title, 36);
        let mut candidate = name.clone();
        for i in 2.. {
            if seen.insert(candidate.clone()) {
                break;
            }
            candidate = format!("{name} {i}");
        }
        feature.title = candidate;
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Feature, scope::ALL};
    fn plan(n: usize) -> Plan {
        Plan {
            modules: (0..n)
                .map(|i| Module {
                    id: i.to_string(),
                    title: format!("流程{} 验收{}", i / 4, i),
                    file_ids: vec![format!("f{i}"), "shared".into()],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn small_and_large_old_plans_never_lose_a_file_or_reorder_modules() {
        for n in (0..86).chain([100, 501, 1000]) {
            let p = plan(n);
            let view = features(&p, &ALL);
            assert!(view.len() <= MAX_FEATURES);
            if n <= MAX_FEATURES {
                assert_eq!(view.len(), n);
            }
            assert_eq!(
                view.iter()
                    .flat_map(|v| v.members.iter().copied())
                    .collect::<Vec<_>>(),
                (0..n).collect::<Vec<_>>()
            );
            for section in view {
                assert_eq!(section.files.len(), section.members.len() + 1);
                assert!(
                    section
                        .files
                        .iter()
                        .all(|id| section.file_owner(&p, id).is_some())
                );
            }
        }
    }
    #[test]
    fn summaries_of_legacy_modules_hide_filenames_and_preserve_the_plan() {
        let mut p = plan(2);
        p.modules[0].title = "src/search/Panel.tsx".into();
        p.modules[0].purpose = "切换分类后恢复上次搜索。第二句".into();
        p.modules[1].title = "调整结果展示（Card.vue）".into();
        p.modules[1].purpose = "更新明确标识。".into();
        let v = features(&p, &ALL);
        assert_eq!(v[0].title, "切换分类后恢复上次搜索");
        assert_eq!(v[1].title, "调整结果展示");
        assert!(p.modules[0].title.contains("Panel.tsx"));
        let v = features(&plan(30), &ALL);
        assert!(v.len() <= 10);
        assert_eq!(
            v.iter().map(|f| &f.title).collect::<HashSet<_>>().len(),
            v.len()
        );
    }

    #[test]
    fn preserve_dotted_terms_and_explicit_headings_without_duplicate_suffixes() {
        let mut p = plan(11);
        for i in 0..9 {
            p.modules[i].feature = Some(Feature {
                title: format!("auth.handler {i}"),
                summary: format!("打开 shop.com 的选项 {i}。"),
            });
        }
        let v = features(&p, &ALL);
        assert_eq!(v.len(), 10);
        assert_eq!(v[0].title, "auth.handler 0");
        assert_eq!(v[0].summary, "打开 shop.com 的选项 0。");
        assert!(v.iter().take(9).all(|x| x.members.len() == 1));
        let mut p = plan(3);
        for (m, title) in p
            .modules
            .iter_mut()
            .zip(["分类 A.ts", "分类 B.ts", "分类 2"])
        {
            m.title = title.into();
        }
        let v = features(&p, &ALL);
        assert_eq!(v.iter().map(|x| &x.title).collect::<HashSet<_>>().len(), 3);
    }
    #[test]
    fn nonadjacent_behavior_details_share_one_outcome() {
        let mut p = plan(4);
        for i in [0, 2, 3] {
            p.modules[i].feature = Some(Feature {
                title: "结算".into(),
                summary: "重算优惠。无需展示第二句。".into(),
            });
        }
        let v = features(&p, &ALL);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].summary, "重算优惠。");
        assert_eq!(v[0].members, [0, 2, 3]);
        assert_eq!(v[0].files, ["f0", "shared", "f2", "f3"]);
        assert_eq!(v[0].file_owner(&p, "f2").unwrap().id, "2");
    }
}
