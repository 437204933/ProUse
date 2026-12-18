//! A pair of immutable files produces one row stream. There is no "next file"
//! reference here. Both sides use the same vertical scroll handle.
use std::{collections::HashMap, ops::Range};

#[derive(Debug, Default, Clone, Eq, PartialEq)]
pub struct Row {
    /// One-based line number on each side. None is an alignment spacer.
    pub lines: [Option<usize>; 2],
    pub changed: bool,
    /// Byte ranges in the original UTF-8 line, excluding line endings.
    pub spans: [Vec<Range<usize>>; 2],
}

#[derive(Debug, Default)]
pub struct Comparison {
    pub text: [Vec<String>; 2],
    pub rows: Vec<Row>,
    pub changes: Vec<usize>,
    pub positions: [Vec<usize>; 2],
    pub final_lf: [bool; 2],
    pub simplified: bool,
}

pub fn decode(bytes: &[u8]) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

fn lines(s: &str) -> Vec<String> {
    s.split_terminator('\n').map(str::to_owned).collect()
}

fn offset(line: &str, col: usize) -> usize {
    if line.is_ascii() {
        return col.saturating_sub(1).min(line.len());
    }
    line.char_indices()
        .nth(col.saturating_sub(1))
        .map_or(line.len(), |(i, _)| i)
}

fn inner(line: &str, number: usize, range: diff::Range) -> Option<Range<usize>> {
    if number < range.start.line || number > range.end.line {
        return None;
    }
    let start = if number == range.start.line {
        offset(line, range.start.column)
    } else {
        0
    };
    let end = if number == range.end.line {
        offset(line, range.end.column)
    } else {
        line.len()
    };
    (start < end).then_some(start..end)
}

// Only the *comparison key* of pathological long lines is interned. The original
// contents remain available. Equality is exact and does not rely on a hash.
fn keys<'a>(text: &'a [Vec<String>; 2]) -> Option<[Vec<String>; 2]> {
    if !text.iter().flatten().any(|line| line.len() > 4096) {
        return None;
    }
    let mut map: HashMap<&'a str, usize> = HashMap::new();
    Some(std::array::from_fn(|side| {
        text[side]
            .iter()
            .map(|line| {
                if line.len() <= 4096 {
                    return line.clone();
                }
                let index = map.len();
                format!("\0{}", map.entry(line).or_insert(index))
            })
            .collect()
    }))
}

fn different_middle(a: &str, b: &str) -> [Vec<Range<usize>>; 2] {
    let start: usize = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let end: usize = a[start..]
        .chars()
        .rev()
        .zip(b[start..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    [a, b].map(|line| {
        (start < line.len() - end)
            .then_some(start..line.len() - end)
            .into_iter()
            .collect()
    })
}

impl Comparison {
    pub fn build(before: &str, after: &str) -> Self {
        let text = [lines(before), lines(after)];
        let len = text.each_ref().map(Vec::len);
        let mut out = Self {
            positions: len.map(Vec::with_capacity),
            final_lf: [before.ends_with('\n'), after.ends_with('\n')],
            text,
            ..Self::default()
        };
        // RSCode represents an empty document by one blank editor line. Here
        // absent and zero-byte sides instead have zero numbered source lines.
        if len.contains(&0) {
            if len != [0, 0] {
                out.append([0, 0], len, true, &[]);
            }
            return out;
        }
        let compact = keys(&out.text);
        let input = compact.as_ref().unwrap_or(&out.text);
        let result = std::panic::catch_unwind(|| {
            diff::compute_diff(
                &input[0],
                &input[1],
                diff::DiffOptions {
                    max_computation_time_ms: 1800,
                    ..Default::default()
                },
            )
        });
        let mut cursor = [0, 0];
        if let Ok(result) = result {
            out.simplified = result.hit_timeout;
            for change in result.changes {
                let start = [change.original.start - 1, change.modified.start - 1];
                let end = [change.original.end - 1, change.modified.end - 1];
                if (0..2).any(|s| start[s] < cursor[s] || end[s] < start[s] || end[s] > len[s])
                    || start[0] - cursor[0] != start[1] - cursor[1]
                {
                    out.simplified = true;
                    break;
                }
                out.append(cursor, start, false, &[]);
                out.append(
                    start,
                    end,
                    true,
                    change.inner_changes.as_deref().unwrap_or_default(),
                );
                cursor = end;
            }
        } else {
            out.simplified = true;
        }
        // Even a timed-out algorithm never hides the remaining source.
        out.append(cursor, len, false, &[]);
        if out.final_lf[0] != out.final_lf[1] && !out.rows.is_empty() {
            let last = out.rows.len() - 1;
            if !out.rows[last].changed {
                out.rows[last].changed = true;
                out.changes.push(last);
            }
        }
        out
    }

    fn append(
        &mut self,
        start: [usize; 2],
        end: [usize; 2],
        changed: bool,
        inner_changes: &[diff::RangeMapping],
    ) {
        let mut group = false;
        let mut first = 0;
        for i in 0..(end[0] - start[0]).max(end[1] - start[1]) {
            let lines =
                std::array::from_fn(|s| (i + start[s] < end[s]).then_some(start[s] + i + 1));
            let mut row = Row {
                lines,
                changed,
                ..Default::default()
            };
            let pair: [Option<&str>; 2] =
                std::array::from_fn(|s| lines[s].map(|n| self.text[s][n - 1].as_str()));
            row.changed |= pair[0] != pair[1];
            if row.changed && !group {
                self.changes.push(self.rows.len());
            }
            group = row.changed;
            for (s, line) in lines.iter().enumerate() {
                if line.is_some() {
                    self.positions[s].push(self.rows.len());
                }
            }
            if let (true, [Some(a), Some(b)]) = (row.changed, pair) {
                if a.len() > 4096 || b.len() > 4096 || inner_changes.is_empty() {
                    row.spans = different_middle(a, b);
                } else {
                    while first < inner_changes.len()
                        && inner_changes[first].original.end.line < lines[0].unwrap()
                        && inner_changes[first].modified.end.line < lines[1].unwrap()
                    {
                        first += 1;
                    }
                    for mark in &inner_changes[first..] {
                        if mark.original.start.line > lines[0].unwrap()
                            && mark.modified.start.line > lines[1].unwrap()
                        {
                            break;
                        }
                        for (s, r) in [mark.original, mark.modified].into_iter().enumerate() {
                            if let Some(range) = inner([a, b][s], lines[s].unwrap(), r) {
                                row.spans[s].push(range);
                            }
                        }
                    }
                    if row.spans.iter().all(Vec::is_empty) && a != b {
                        row.spans = different_middle(a, b);
                    }
                }
            }
            self.rows.push(row);
        }
    }

    pub fn locate(&self, side: usize, line: usize) -> Option<usize> {
        self.positions.get(side)?.get(line.checked_sub(1)?).copied()
    }

    pub fn adjacent(&self, current: usize, next: bool) -> Option<usize> {
        if next {
            self.changes.iter().copied().find(|&v| v > current)
        } else {
            self.changes.iter().copied().rev().find(|&v| v < current)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(a: &str, b: &str) -> Comparison {
        let result = Comparison::build(a, b);
        for (s, data) in [a, b].into_iter().enumerate() {
            let actual: Vec<_> = result
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| {
                    let n = r.lines[s]?;
                    assert_eq!(result.locate(s, n), Some(i));
                    let text = &result.text[s][n - 1];
                    for span in &r.spans[s] {
                        assert!(text.get(span.clone()).is_some());
                    }
                    Some(text.as_str())
                })
                .collect();
            assert_eq!(actual, data.split_terminator('\n').collect::<Vec<_>>());
        }
        assert_eq!(result.changes.is_empty(), a == b);
        assert_eq!(result.adjacent(0, false), None);
        assert_eq!(
            result.adjacent(result.rows.len().saturating_sub(1), true),
            None
        );
        result
    }
    #[test]
    fn both_sides_are_complete() {
        for a in [
            "",
            "\n",
            "a",
            "a\n",
            "a\nb\nc\nd\n",
            "中文📂x\nfoo",
            "\r\n",
            "\n\n",
        ] {
            for b in [
                "",
                "\n",
                "a\n",
                "a\nb\nc\nd\n",
                "x\nb\nc\ny\n",
                "中文🌿x\nfoo",
                "\n\n",
            ] {
                check(a, b);
            }
        }
        let c = check("const title = '甲猫';\n", "const title = '乙猫';\n");
        assert!(!c.rows[0].spans[0].is_empty());
        assert_eq!(decode(&[0, 1, 2]), None);
        assert_eq!(decode(&[0xff]), None);
    }
    #[test]
    fn last_change_is_reachable() {
        let mut base = (0..10_000)
            .map(|n| format!("let x{n} = {n};"))
            .collect::<Vec<_>>();
        let a = base.join("\n");
        base[3] = "let x3 = 0;".into();
        base[9999] = format!("{}末尾", "字".repeat(80_000));
        let c = check(&a, &base.join("\n"));
        assert_eq!(c.changes, vec![3, 9999]);
        assert_eq!(c.locate(1, 10_000), Some(9999));
        assert!(c.text[1].last().unwrap().ends_with("末尾"));
    }
}
