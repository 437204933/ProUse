#![deny(unsafe_code)]
use oxc_allocator::Allocator;
use oxc_parser::{Kind, ParseOptions, Parser, config::TokensParserConfig};
use oxc_span::{ContentEq, SourceType};

struct Evidence {
    comments: Vec<(usize, usize)>,
    lines: String,
    continuations: Vec<(usize, usize)>,
}

fn parse(text: &str, ty: SourceType) -> Option<Evidence> {
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, text, ty)
        .with_config(TokensParserConfig)
        .with_options(ParseOptions {
            allow_return_outside_function: true,
            ..ParseOptions::default()
        })
        .parse();
    if parsed.panicked || !parsed.errors.is_empty() || parsed.is_flow_language {
        return None;
    }
    let comments = parsed
        .program
        .comments
        .iter()
        .map(|c| (c.span.start as usize, c.span.end as usize))
        .collect();
    // NUL cannot occur in staged text. Mark every token boundary, including
    // between adjacent operators. Preserve whitespace inside literal tokens.
    // Separate physical line mapping from spelling inside comments.
    let mut lines = String::with_capacity(text.len());
    let mut cursor = 0;
    // Oxc records the interpreter directive separately from the token list.
    if let Some(directive) = &parsed.program.hashbang {
        let (lo, hi) = (directive.span.start as usize, directive.span.end as usize);
        lines.push('\0');
        lines.push_str(text.get(lo..hi)?);
        lines.push('\0');
        cursor = hi;
    }
    // Preserve every physical line occupied by a literal, including empty
    // lines with no delimiters of their own. Record zero-based origin lines.
    let mut line = 0;
    let mut templates = Vec::new();
    let mut continuations = Vec::new();
    let mut previous = None;
    let mut questions = Vec::new();
    for token in &parsed.tokens {
        let (lo, hi) = (token.start() as usize, token.end() as usize);
        if lo == hi || token.kind() == Kind::HashbangComment {
            continue;
        }
        let gap = text.get(cursor..lo)?;
        line += push_breaks(&mut lines, gap);
        if !matches!(gap, "" | " " | "\n" | "\r\n" | "\t")
            && previous.is_some()
            && !matches!(previous, Some(Kind::Semicolon | Kind::LCurly))
            && !matches!(token.kind(), Kind::Semicolon | Kind::RCurly)
            && !gap.contains('\n')
            && gap.contains(['\r', '\u{2028}', '\u{2029}'])
        {
            questions.push((cursor, lo, lines.len()));
        }
        previous = Some(token.kind());
        let origin = match token.kind() {
            Kind::TemplateHead => {
                templates.push(line);
                line
            }
            Kind::TemplateMiddle => templates.last().copied().unwrap_or(line),
            Kind::TemplateTail => templates.pop().unwrap_or(line),
            _ => line,
        };
        let source = text.get(lo..hi)?;
        lines.push('\0');
        lines.push_str(source);
        lines.push('\0');
        if matches!(
            token.kind(),
            Kind::Str
                | Kind::NoSubstitutionTemplate
                | Kind::TemplateHead
                | Kind::TemplateMiddle
                | Kind::TemplateTail
        ) {
            for _ in source.match_indices('\n') {
                line += 1;
                continuations.push((line, origin));
            }
        }
        cursor = hi;
    }
    push_breaks(&mut lines, text.get(cursor..)?);
    // A CR, LS or PS in a gap can affect automatic semicolon insertion
    // without advancing the reader's LF-based line number. Do not infer
    // that from a keyword alone: e.g. obj.return is a member access.
    if !questions.is_empty() {
        let changes_tree = |spans: &[(usize, usize, usize)]| {
            let mut clean = String::with_capacity(text.len());
            let mut copied = 0;
            for &(start, end, _) in spans {
                clean.push_str(&text[copied..start]);
                clean.push(' ');
                copied = end;
            }
            clean.push_str(&text[copied..]);
            let scratch = Allocator::default();
            let alternative = Parser::new(&scratch, &clean, ty)
                .with_options(ParseOptions {
                    allow_return_outside_function: true,
                    ..ParseOptions::default()
                })
                .parse();
            alternative.panicked
                || !alternative.errors.is_empty()
                || alternative.is_flow_language
                || !parsed.program.content_eq(&alternative.program)
        };
        // Bound the number of additional parses on CR-only files. If a
        // large batch changes the tree, retain ambiguous breaks together.
        let individual = questions.len() <= 8;
        let keep_all = !individual && changes_tree(&questions);
        if individual || keep_all {
            let mut corrected = String::with_capacity(lines.len());
            let mut previous_end = 0;
            for entry in &questions {
                if keep_all || changes_tree(std::slice::from_ref(entry)) {
                    let at = entry.2;
                    corrected.push_str(&lines[previous_end..at]);
                    corrected.push('\u{2028}');
                    previous_end = at;
                }
            }
            corrected.push_str(&lines[previous_end..]);
            lines = corrected;
        }
    }

    Some(Evidence {
        comments,
        lines,
        continuations,
    })
}

fn push_breaks(out: &mut String, gap: &str) -> usize {
    match gap {
        "" | " " | "\t" => 0,
        "\n" | "\r\n" => {
            out.push('\n');
            1
        }
        _ => {
            let count = gap.bytes().filter(|&b| b == b'\n').count();
            out.extend(std::iter::repeat_n('\n', count));
            count
        }
    }
}

fn analyze(text: &str, language: &str) -> Option<Evidence> {
    match language {
        "mjs" => parse(text, SourceType::mjs()),
        "cjs" => parse(text, SourceType::cjs()),
        "js" => parse(text, SourceType::unambiguous()).or_else(|| parse(text, SourceType::mjs())),
        "mts" => parse(text, SourceType::ts().with_module(true)),
        "ts" => parse(text, SourceType::ts().with_module(true))
            .or_else(|| parse(text, SourceType::ts())),
        "cts" => parse(text, SourceType::ts())
            .or_else(|| parse(text, SourceType::ts().with_module(true))),
        _ => None,
    }
}

// Only for vocabulary and call evidence. Equality never depends on spaces
// chosen here. The original bytes, including every comment, stay in the pack.
fn render(text: &str, ranges: &[(usize, usize)]) -> String {
    fn is_word(c: char) -> bool {
        c.is_alphanumeric() || c == '_' || c == '$'
    }
    const EOL: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut it = ranges.iter().copied().peekable();
    while let Some((lo, mut hi)) = it.next() {
        // Treat consecutive comments as one gap. Only horizontal whitespace
        // *between* comments joins the two. Never join separate code lines.
        while let Some(&(next, end)) = it.peek() {
            if !text[hi..next].bytes().all(|b| matches!(b, b' ' | b'\t')) {
                break;
            }
            hi = end;
            it.next();
        }
        let prefix = &text[copied..lo];
        let left = prefix.trim_end_matches([' ', '\t']);
        let tail = text[hi..].trim_start_matches([' ', '\t']);
        let start = left.is_empty() || left.ends_with(EOL);
        let end = tail.is_empty() || tail.starts_with(EOL);
        let tight = left.ends_with(['(', '[', '{', '.'])
            || tail.starts_with([')', ']', '}', ',', ';', '.']);
        let span = &text[lo..hi];
        let multiline = span.contains(EOL);
        if end || multiline || (tight && !start) {
            out.push_str(left);
        } else {
            out.push_str(prefix);
        }
        if multiline {
            out.extend(span.chars().filter(|c| EOL.contains(c)));
        }
        let next = text.len() - tail.len();
        if start || end || tight || multiline || left.len() != prefix.len() {
            copied = next;
        } else {
            if hi == next
                && ((left.ends_with(is_word) && tail.starts_with(is_word))
                    || (left.ends_with(['+', '-', '/', '*', '&', '|', '<', '>', '='])
                        && tail.starts_with(['+', '-', '/', '*', '&', '|', '<', '>', '='])))
            {
                out.push(' ');
            }
            copied = hi;
        }
    }
    out.push_str(&text[copied..]);
    out
}

#[pyo3::pymodule]
mod _reader_syntax {
    use pyo3::prelude::*;
    #[pyfunction]
    fn sources() -> (&'static str, &'static str, &'static str, &'static str) {
        (
            include_str!("../Cargo.toml"),
            include_str!("../Cargo.lock"),
            include_str!("../build.rs"),
            include_str!("lib.rs"),
        )
    }
    #[pyfunction]
    fn analyze(text: &str, language: &str) -> Option<(String, String, Vec<(usize, usize)>)> {
        let info = super::analyze(text, language)?;
        Some((
            super::render(text, &info.comments),
            info.lines,
            info.continuations,
        ))
    }

    #[pyfunction]
    fn comment_ranges(text: &str, language: &str) -> Option<Vec<(usize, usize)>> {
        let mut offsets = super::analyze(text, language)?.comments;
        // Convert UTF-8 byte offsets to Python code point indices in one pass.
        if !text.is_ascii() {
            let (mut last, mut length) = (0, 0);
            for (lo, hi) in &mut offsets {
                for pos in [lo, hi] {
                    length += text[last..*pos].chars().count();
                    last = *pos;
                    *pos = length;
                }
            }
        }
        Some(offsets)
    }
}
