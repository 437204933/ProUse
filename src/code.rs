//! One immutable document pair. The code cells are styled labels, never editors.
use crate::{
    compare::{Comparison, Row},
    i18n::tr,
    navigation::{Link, Location, Origin, Source, token_at},
    trf,
    ui::*,
};
use gpui::{prelude::*, *};
use std::{cell::Cell, ops::Range, rc::Rc, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

pub struct Scrolled;
pub struct SplitMoved(pub u16);
pub struct ReviewComplete;
#[derive(Clone, Debug)]
pub enum Inspect {
    Hover(Link, Point<Pixels>),
    Follow(Link),
    Open(Location),
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub row: usize,
    pub side: usize,
    pub line: usize,
    pub range: Range<usize>,
}

const MARK_DEL: u8 = 1;
const MARK_ADD: u8 = 2;
const MINIMAP_WIDTH: f32 = 16.;
const MAX_FIND_MATCHES: usize = 2000;

fn token_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn word_ranges(text: &str, range: Range<usize>, word: &str, whole_word: bool) -> Vec<Range<usize>> {
    if word.is_empty() || range.is_empty() {
        return vec![];
    }
    let slice = &text[range.clone()];
    let mut out = Vec::new();
    let mut offset = 0;
    while let Some(pos) = slice[offset..].find(word) {
        let abs_start = range.start + offset + pos;
        let abs_end = abs_start + word.len();
        let left_ok = !whole_word
            || !text[..abs_start]
                .chars()
                .next_back()
                .is_some_and(token_char);
        let right_ok = !whole_word || !text[abs_end..].chars().next().is_some_and(token_char);
        if left_ok && right_ok {
            out.push(abs_start..abs_end);
        }
        offset += pos + word.len().max(1);
    }
    out
}

fn find_literal_ranges(text: &str, range: Range<usize>, re: &regex::Regex) -> Vec<Range<usize>> {
    let slice = &text[range.clone()];
    re.find_iter(slice)
        .map(|m| (range.start + m.start())..(range.start + m.end()))
        .collect()
}

fn build_minimap_marks(diff: &Comparison) -> Vec<(usize, usize, u8)> {
    let mut marks: Vec<(usize, usize, u8)> = Vec::new();
    for (i, r) in diff.rows.iter().enumerate() {
        if !r.changed {
            continue;
        }
        let mask = (u8::from(r.lines[0].is_some()) * MARK_DEL)
            | (u8::from(r.lines[1].is_some()) * MARK_ADD);
        if mask == 0 {
            continue;
        }
        if let Some(last) = marks.last_mut()
            && last.1 == i
            && last.2 == mask
        {
            last.1 = i + 1;
        } else {
            marks.push((i, i + 1, mask));
        }
    }
    marks
}

fn merge_interval(out: &mut Vec<(f32, f32)>, y0: f32, y1: f32) {
    if let Some(last) = out.last_mut()
        && y0 <= last.1 + 0.5
    {
        last.1 = last.1.max(y1);
    } else {
        out.push((y0, y1));
    }
}

fn minimap_thumb(total: usize, visible: f32, top: f32, track_h: f32) -> (f32, f32) {
    if total == 0 || track_h <= 1. {
        return (0., 0.);
    }
    let total_f = total as f32;
    if total_f <= visible {
        return (0., track_h);
    }
    let thumb_h = ((visible / total_f) * track_h).max(18.).min(track_h);
    let max_top = (total_f - visible).max(1.);
    let frac = (top / max_top).clamp(0., 1.);
    (frac * (track_h - thumb_h), thumb_h)
}

/// A single-source preview never needs a pair of alignment cells per line.
/// Store only offsets plus the original UTF-8 data. Preparation is off-thread.
pub struct SourceText {
    content: String,
    starts: Vec<u32>,
    width: usize,
}
impl SourceText {
    pub fn prepare(content: String) -> Self {
        let mut offset = 0;
        let mut width = 0;
        let mut starts = Vec::new();
        for s in content.split_terminator('\n') {
            // Source previews are capped at 8 MiB. An all-newline document
            // needs at most 32 MiB of offsets, below the history budget.
            starts.push(offset as u32);
            offset += s.len() + 1;
            width = width.max(columns(s));
        }
        Self {
            content,
            starts,
            width,
        }
    }
    fn line(&self, n: usize) -> &str {
        let start = self.starts[n - 1] as usize;
        let end = self
            .starts
            .get(n)
            .map_or(self.content.len(), |end| *end as usize - 1);
        self.content[start..end]
            .strip_suffix('\n')
            .unwrap_or(&self.content[start..end])
    }
    fn len(&self) -> usize {
        self.starts.len()
    }
    fn size(&self) -> usize {
        self.content.len() + self.starts.capacity() * std::mem::size_of::<u32>()
    }
}
// Each view owns immutable source rows. Cache a bounded window of byte
// ranges for long, non-ASCII lines across paints, hovers and mouse motion.
#[derive(Default)]
struct ViewportSlices(
    std::cell::RefCell<std::collections::HashMap<(usize, usize, usize), Range<usize>>>,
);
impl ViewportSlices {
    fn get(&self, text: &str, side: usize, line: usize, start: usize) -> Range<usize> {
        if start == 0 || text.len() < 4096 {
            return column_slice(text, start);
        }
        let mut cache = self.0.borrow_mut();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache
            .entry((side, line, start))
            .or_insert_with(|| column_slice(text, start))
            .clone()
    }
}

pub struct CodeView {
    pub diff: Rc<Comparison>,
    pub paths: [Option<String>; 2],
    pub scroll: UniformListScrollHandle,
    font: f32,
    column: usize,
    max: usize,
    anchor: usize,
    pulse: Option<(usize, f32)>,
    dark: Option<bool>,
    motion: u64,
    pub split: u16,
    resizing: bool,
    scrubbing: bool,
    minimap_bounds: Rc<Cell<Bounds<Pixels>>>,
    minimap_marks: Rc<Vec<(usize, usize, u8)>>,
    single: Option<Source>,
    document: Option<Rc<SourceText>>,
    slices: Rc<ViewportSlices>,
    pointer: Option<(Link, Point<Pixels>)>,
    link: Option<Link>,
    selected_word: Option<String>,
    selected_whole: bool,
    selected_rows: Rc<Vec<usize>>,
    find_query: String,
    find_case: bool,
    find_regex: Option<Rc<regex::Regex>>,
    find_matches: Vec<FindMatch>,
    find_rows: Rc<Vec<usize>>,
    find_index: usize,
    highlight: Option<(usize, Range<usize>)>,
    pub review_state: Option<bool>,
}
impl EventEmitter<Scrolled> for CodeView {}
impl EventEmitter<SplitMoved> for CodeView {}
impl EventEmitter<Inspect> for CodeView {}
impl EventEmitter<ReviewComplete> for CodeView {}

impl CodeView {
    pub fn new(
        diff: Comparison,
        paths: [Option<String>; 2],
        saved: Option<usize>,
        target: Option<(usize, usize)>,
        font: f32,
        dark: Option<bool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let anchor = target
            .and_then(|(s, n)| diff.locate(s, n))
            .or(saved)
            .or_else(|| diff.changes.first().copied())
            .unwrap_or_default();
        let max = diff
            .text
            .iter()
            .flatten()
            .map(|line| columns(line))
            .max()
            .unwrap_or_default();
        let minimap_marks = Rc::new(build_minimap_marks(&diff));
        let mut view = Self {
            diff: Rc::new(diff),
            paths,
            scroll: UniformListScrollHandle::new(),
            font,
            column: 0,
            max,
            anchor,
            pulse: None,
            dark,
            motion: 0,
            split: 500,
            resizing: false,
            scrubbing: false,
            minimap_bounds: Rc::new(Cell::new(Bounds::default())),
            minimap_marks,
            single: None,
            document: None,
            slices: Rc::default(),
            pointer: None,
            link: None,
            selected_word: None,
            selected_whole: true,
            selected_rows: Rc::default(),
            find_query: String::new(),
            find_case: false,
            find_regex: None,
            find_matches: vec![],
            find_rows: Rc::default(),
            find_index: 0,
            highlight: None,
            review_state: None,
        };
        view.jump(anchor, target.is_some() || saved.is_none(), cx);
        view
    }
    pub fn source(
        data: SourceText,
        location: &Location,
        highlight: usize,
        font: f32,
        dark: Option<bool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let line = location.line.clamp(1, data.len().max(1));
        let mut view = Self::new(
            Comparison::default(),
            [None, Some(location.source.path.clone())],
            None,
            None,
            font,
            dark,
            cx,
        );
        view.single = Some(location.source.clone());
        view.max = data.width;
        if data.len() != 0 {
            let text = data.line(line);
            let start = location.column;
            let range =
                if highlight > 0 && text.get(start..start.saturating_add(highlight)).is_some() {
                    Some(start..start + highlight)
                } else {
                    token_at(text, start).map(|t| t.range)
                };
            if let Some(range) = range {
                let offset = columns(&text[..range.start]);
                if offset > 32 {
                    view.column = offset.saturating_sub(12);
                }
                view.highlight = Some((line, range));
            }
        }
        view.document = Some(Rc::new(data));
        view.jump(line - 1, true, cx);
        view
    }
    pub fn document_size(&self) -> usize {
        self.document.as_ref().map_or(0, |file| file.size())
    }
    fn row_count(&self) -> usize {
        self.document
            .as_ref()
            .map_or(self.diff.rows.len(), |doc| doc.len())
    }
    fn line(&self, side: usize, n: usize) -> &str {
        self.document
            .as_ref()
            .map_or_else(|| self.diff.text[side][n - 1].as_str(), |f| f.line(n))
    }
    fn source_for(&self, side: usize) -> Option<Source> {
        self.single.clone().or_else(|| {
            Some(Source {
                origin: Origin::at(side),
                version: Origin::at(side),
                path: self.paths[side].clone()?,
            })
        })
    }
    pub fn selected_word(&self) -> Option<&str> {
        self.selected_word.as_deref()
    }
    pub fn find_status(&self) -> (usize, usize) {
        if self.find_matches.is_empty() {
            (0, 0)
        } else {
            (self.find_index + 1, self.find_matches.len())
        }
    }
    pub fn find_query(&self) -> &str {
        &self.find_query
    }
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selected_word.take().is_some() {
            self.selected_rows = Rc::default();
            cx.notify();
        }
    }
    fn set_selected_word(&mut self, word: Option<String>, whole: bool) {
        self.selected_word = word;
        self.selected_whole = whole;
        let Some(target) = self.selected_word.clone() else {
            self.selected_rows = Rc::default();
            return;
        };
        let mut rows = Vec::new();
        let count = self.row_count();
        let single = self.single.is_some();
        for i in 0..count {
            let mut matched = false;
            for side in usize::from(single)..2 {
                let n = if single {
                    Some(i + 1)
                } else {
                    self.diff.rows[i].lines[side]
                };
                if let Some(n) = n {
                    let line = self.line(side, n);
                    if !word_ranges(line, 0..line.len(), &target, whole).is_empty() {
                        matched = true;
                        break;
                    }
                }
            }
            if matched {
                rows.push(i);
            }
        }
        self.selected_rows = Rc::new(rows);
    }
    pub fn set_find(&mut self, query: &str, sensitive: bool, cx: &mut Context<Self>) {
        self.find_query = query.to_owned();
        self.find_case = sensitive;
        self.find_matches.clear();
        self.find_rows = Rc::default();
        self.find_index = 0;
        if query.is_empty() {
            self.find_regex = None;
            cx.notify();
            return;
        }
        let Ok(re) = regex::RegexBuilder::new(&regex::escape(query))
            .case_insensitive(!sensitive)
            .build()
        else {
            self.find_regex = None;
            cx.notify();
            return;
        };
        let single = self.single.is_some();
        let count = self.row_count();
        let mut rows = Vec::new();
        let mut matches = Vec::new();
        'outer: for i in 0..count {
            let mut row_hit = false;
            for side in usize::from(single)..2 {
                let n = if single {
                    Some(i + 1)
                } else {
                    self.diff.rows[i].lines[side]
                };
                let Some(n) = n else { continue };
                let line = self.line(side, n);
                for m in re.find_iter(line) {
                    matches.push(FindMatch {
                        row: i,
                        side,
                        line: n,
                        range: m.start()..m.end(),
                    });
                    row_hit = true;
                    if matches.len() >= MAX_FIND_MATCHES {
                        if row_hit {
                            rows.push(i);
                        }
                        break 'outer;
                    }
                }
            }
            if row_hit {
                rows.push(i);
            }
        }
        self.find_matches = matches;
        self.find_regex = Some(Rc::new(re));
        self.find_rows = Rc::new(rows);
        if !self.find_matches.is_empty() {
            let top = self.top();
            self.find_index = self
                .find_matches
                .iter()
                .position(|m| m.row >= top)
                .unwrap_or(0);
            self.focus_find_match(cx);
        } else {
            cx.notify();
        }
    }
    pub fn step_find(&mut self, next: bool, cx: &mut Context<Self>) {
        let len = self.find_matches.len();
        if len == 0 {
            return;
        }
        self.find_index = if next {
            (self.find_index + 1) % len
        } else {
            (self.find_index + len - 1) % len
        };
        self.focus_find_match(cx);
    }
    pub fn clear_find(&mut self, cx: &mut Context<Self>) {
        if !self.find_query.is_empty() || !self.find_matches.is_empty() {
            self.find_query.clear();
            self.find_regex = None;
            self.find_matches.clear();
            self.find_rows = Rc::default();
            self.find_index = 0;
            cx.notify();
        }
    }
    fn focus_find_match(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.find_matches.get(self.find_index).cloned() else {
            return;
        };
        let line = self.line(m.side, m.line);
        let col = columns(&line[..m.range.start.min(line.len())]);
        if col < self.column || col > self.column + 48 {
            self.column = col.saturating_sub(12);
        }
        self.jump(m.row, true, cx);
    }
    pub fn modifiers(&mut self, down: bool, cx: &mut Context<Self>) {
        let next = if down { self.pointer.clone() } else { None };
        if next.as_ref().map(|(link, _)| link) == self.link.as_ref() {
            return;
        }
        self.link = next.as_ref().map(|(l, _)| l.clone());
        match next {
            Some((link, pos)) => cx.emit(Inspect::Hover(link, pos)),
            None => cx.emit(Inspect::Leave),
        }
        cx.notify();
    }
    pub fn clear_peek(&mut self, cx: &mut Context<Self>) {
        if self.link.take().is_some() {
            cx.notify();
        }
    }
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.pointer = None;
        let had = self.link.take().is_some();
        cx.emit(Inspect::Leave);
        if had {
            cx.notify();
        }
    }
    pub fn dragging_split(&self) -> bool {
        self.resizing
    }
    pub fn dragging_minimap(&self) -> bool {
        self.scrubbing
    }
    pub fn drag_split(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button == Some(MouseButton::Left) {
            self.resize(e.position.x, cx)
        } else {
            self.finish_resize(cx)
        }
    }
    pub fn drag_minimap(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button == Some(MouseButton::Left) {
            self.scrub_to(e.position.y, cx)
        } else {
            self.finish_scrub(cx)
        }
    }
    fn scrub_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let total = self.row_count();
        if total == 0 {
            return;
        }
        let bounds = self.minimap_bounds.get();
        let track_h = f32::from(bounds.size.height);
        if track_h <= 1. {
            return;
        }
        let frac = (f32::from(y - bounds.origin.y) / track_h).clamp(0., 1.);
        let row = ((frac * total as f32).floor() as usize).min(total - 1);
        self.leave(cx);
        self.anchor = row;
        self.pulse = None;
        self.motion += 1;
        self.scroll
            .scroll_to_item_strict(row, ScrollStrategy::Center);
        cx.emit(Scrolled);
        cx.notify();
    }
    fn finish_scrub(&mut self, cx: &mut Context<Self>) {
        if self.scrubbing {
            self.scrubbing = false;
            cx.notify();
        }
    }
    fn resize(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.scroll.0.borrow().base_handle.bounds();
        let width = f32::from(bounds.size.width);
        if width <= 1. {
            return;
        }
        let min = (115. / width).clamp(0.15, 0.45);
        let frac = (f32::from(x - bounds.origin.x) / width).clamp(min, 1. - min);
        self.split = (frac * 1000.).round() as u16;
        cx.notify()
    }
    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if self.resizing {
            self.resizing = false;
            cx.emit(SplitMoved(self.split));
            cx.notify()
        }
    }
    fn height(&self) -> f32 {
        self.font + 9.
    }
    pub fn top(&self) -> usize {
        let state = self.scroll.0.borrow();
        if let Some(pending) = &state.deferred_scroll_to_item {
            return pending.item_index;
        }
        ((-f32::from(state.base_handle.offset().y) / self.height())
            .round()
            .max(0.) as usize)
            .min(self.row_count().saturating_sub(1))
    }
    fn page_size(&self) -> usize {
        (f32::from(self.scroll.0.borrow().base_handle.bounds().size.height) / self.height()).floor()
            as usize
    }
    fn jump(&mut self, row: usize, highlight: bool, cx: &mut Context<Self>) {
        self.leave(cx);
        self.anchor = row.min(self.row_count().saturating_sub(1));
        if self.row_count() == 0 {
            return;
        }
        self.scroll.scroll_to_item_strict(
            self.anchor,
            if highlight {
                ScrollStrategy::Center
            } else {
                ScrollStrategy::Top
            },
        );
        self.motion += 1;
        let version = self.motion;
        self.pulse = highlight.then_some((self.anchor, 1.));
        if highlight {
            cx.spawn(async move |view, cx| {
                // Hold the locator long enough to find it, then fade without
                // disturbing scroll position or overwriting a newer jump.
                for remaining in (0..7).rev() {
                    cx.background_executor()
                        .timer(Duration::from_millis(if remaining == 6 { 600 } else { 50 }))
                        .await;
                    let active = view.update(cx, |v, cx| {
                        if v.motion != version || v.pulse.is_none() {
                            return false;
                        }
                        v.pulse = (remaining > 0).then_some((v.anchor, remaining as f32 / 7.));
                        cx.notify();
                        true
                    });
                    if !matches!(active, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.emit(Scrolled);
        cx.notify();
    }
    pub fn goto(&mut self, side: usize, line: usize, cx: &mut Context<Self>) -> bool {
        if let Some(i) = self.diff.locate(side, line) {
            self.jump(i, true, cx);
            true
        } else {
            false
        }
    }
    pub fn page(&mut self, key: &str, cx: &mut Context<Self>) {
        let step = self.page_size().saturating_sub(2).max(1);
        let to = match key {
            "end" => self.row_count().saturating_sub(1),
            "home" => 0,
            "pageup" => self.top().saturating_sub(step),
            _ => self.top() + step,
        };
        self.jump(to, false, cx);
    }
    pub fn style(&mut self, font: f32, dark: Option<bool>, cx: &mut Context<Self>) {
        let at = self.top();
        self.font = font;
        self.dark = dark;
        self.jump(at, false, cx);
    }
    pub fn horizontal(&mut self, steps: isize, cx: &mut Context<Self>) {
        self.leave(cx);
        self.column = self
            .column
            .saturating_add_signed(steps)
            .min(self.max.saturating_sub(8));
        cx.notify();
    }
    fn moved(&mut self, ev: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
        let d = ev.delta.pixel_delta(px(self.height()));
        if d.x.abs() > d.y.abs() {
            self.horizontal((-f32::from(d.x) / 6.).round() as isize, cx);
        } else {
            cx.on_next_frame(window, |v, _, cx| {
                let top = v.top();
                v.anchor = if top + v.page_size() + 1 >= v.row_count() {
                    v.row_count().saturating_sub(1)
                } else {
                    top
                };
                v.pulse = None;
                cx.emit(Scrolled);
                cx.notify();
            });
        }
    }
}

fn token(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}
fn keyword(w: &str) -> bool {
    matches!(
        w,
        "as" | "async"
            | "await"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "default"
            | "def"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "fn"
            | "for"
            | "from"
            | "function"
            | "if"
            | "impl"
            | "import"
            | "in"
            | "interface"
            | "let"
            | "match"
            | "mod"
            | "mut"
            | "new"
            | "null"
            | "None"
            | "package"
            | "private"
            | "pub"
            | "public"
            | "return"
            | "self"
            | "static"
            | "struct"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "trait"
            | "true"
            | "try"
            | "type"
            | "typeof"
            | "undefined"
            | "use"
            | "var"
            | "void"
            | "while"
            | "yield"
    )
}

// Navigation and clipping both count extended grapheme clusters. Counting
// scalars here can scroll past the end of an emoji- or accent-heavy line.
fn columns(source: &str) -> usize {
    if source.is_ascii() {
        source.len()
    } else {
        source.graphemes(true).count()
    }
}

fn column_slice(source: &str, start: usize) -> Range<usize> {
    const VIEW: usize = 640;
    if source.is_ascii() {
        return start.min(source.len())..start.saturating_add(VIEW).min(source.len());
    }
    let mut it = source.grapheme_indices(true).skip(start);
    let left = it.next().map_or(source.len(), |(i, _)| i);
    let right = it.nth(VIEW - 1).map_or(source.len(), |(i, _)| i);
    left..right
}

// Keep text shaping bounded even on minified files. A horizontal shift replaces
// the visible grapheme slice. The comparison keeps the complete source.
fn styled(
    source: &str,
    marks: &[Range<usize>],
    side: usize,
    range: Range<usize>,
    p: Palette,
    hover: Option<&Range<usize>>,
    word_hits: &[Range<usize>],
    find_hits: &[Range<usize>],
    active_find: Option<&Range<usize>>,
) -> StyledText {
    let left = range.start;
    let s = &source[range];
    let mut text = String::new();
    let mut runs = vec![];
    let mut cursor = 0;
    let tone = |a, b| color(if p.dark { b } else { a });
    let inline = if side == 0 {
        tone(0xf6c8cd, 0x57242c)
    } else {
        tone(0xc0ebd9, 0x1f5443)
    };
    let word_bg = if p.dark {
        color(0x524292).opacity(0.70)
    } else {
        color(0xc9dafd).opacity(0.88)
    };
    let find_bg = if p.dark {
        color(0x6b4e16).opacity(0.78)
    } else {
        color(0xfde68a).opacity(0.90)
    };
    let active_bg = if p.dark {
        color(0xc27803)
    } else {
        color(0xf59e0b).opacity(0.92)
    };
    let active_fg = if p.dark {
        color(0xffffff)
    } else {
        color(0x181a1f)
    };
    while cursor < s.len() {
        let rest = &s[cursor..];
        let ch = rest.chars().next().unwrap();
        let mut end = cursor + ch.len_utf8();
        let mut fg = p.text;
        if rest.starts_with("//")
            || rest.starts_with("/*")
            || rest.starts_with("<!--")
            || rest.starts_with("# ")
        {
            end = s.len();
            fg = tone(0x687b78, 0x90a0a6);
        } else if matches!(ch, '\'' | '"' | '\x60') {
            let mut escape = false;
            for c in s[end..].chars() {
                end += c.len_utf8();
                if !escape && c == ch {
                    break;
                }
                escape = !escape && c == '\\';
            }
            fg = tone(0x09695d, 0x8bdbc2);
        } else if token(ch) {
            for c in s[end..].chars().take_while(|v| token(*v)) {
                end += c.len_utf8();
            }
            let word = &s[cursor..end];
            if keyword(word) {
                fg = tone(0x8b3696, 0xd9a2ee);
            } else if ch.is_ascii_digit() {
                fg = tone(0x945400, 0xf1c177);
            } else if s[end..].starts_with('(') || ch.is_uppercase() {
                fg = tone(0x155dba, 0x88bdf6);
            }
        }
        let mut pos = cursor;
        while pos < end {
            let abs = pos + left;
            let active = marks.iter().any(|m| m.contains(&abs));
            let is_active_find = active_find.is_some_and(|m| m.contains(&abs));
            let is_find = !is_active_find && find_hits.iter().any(|m| m.contains(&abs));
            let is_word =
                !is_active_find && !is_find && word_hits.iter().any(|m| m.contains(&abs));
            let is_hover = hover.is_some_and(|m| m.contains(&abs));
            let next = marks
                .iter()
                .chain(word_hits.iter())
                .chain(find_hits.iter())
                .chain(active_find.into_iter())
                .chain(hover.into_iter())
                .flat_map(|m| [m.start, m.end])
                .filter(|&x| x > abs && x < end + left)
                .min()
                .map_or(end, |x| x - left);
            let a = text.len();
            for piece in s[pos..next].chars() {
                match piece {
                    '\t' => text.push_str("    "),
                    '\r' => text.push('␍'),
                    c if c.is_control() => text.push('�'),
                    c => text.push(c),
                }
            }
            let run_bg = if is_active_find {
                Some(active_bg)
            } else if is_find {
                Some(find_bg)
            } else if is_word {
                Some(word_bg)
            } else if active {
                Some(inline)
            } else {
                None
            };
            let run_fg = if is_hover {
                p.accent
            } else if is_active_find {
                active_fg
            } else {
                fg
            };
            runs.push((
                a..text.len(),
                HighlightStyle {
                    color: Some(run_fg),
                    underline: is_hover.then_some(UnderlineStyle {
                        color: Some(p.accent),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    background_color: run_bg,
                    ..Default::default()
                },
            ));
            pos = next;
        }
        cursor = end;
    }
    StyledText::new(text).with_highlights(runs)
}

// Map GPUI's shaped display bytes back to immutable source bytes, including
// tabs, control pictures and horizontally sliced Unicode source.
fn original_byte(line: &str, slice: Range<usize>, display: usize) -> Option<usize> {
    let mut painted = 0;
    for (i, c) in line[slice.clone()].char_indices() {
        painted += match c {
            '\t' => 4,
            c if c.is_control() => 3,
            c => c.len_utf8(),
        };
        if painted > display {
            return Some(slice.start + i);
        }
    }
    None
}

struct Paint {
    slices: Rc<ViewportSlices>,
    view: WeakEntity<CodeView>,
    diff: Rc<Comparison>,
    palette: Palette,
    font: f32,
    start: usize,
    flash: Option<(usize, f32)>,
    ratio: f32,
    single: bool,
    document: Option<Rc<SourceText>>,
    hover: Option<Link>,
    selected_word: Option<String>,
    selected_whole: bool,
    find_regex: Option<Rc<regex::Regex>>,
    active_find: Option<(usize, usize, Range<usize>)>,
    highlight: Option<(usize, Range<usize>)>,
}

impl Paint {
    fn cell(&self, i: usize, side: usize, n: usize) -> impl IntoElement {
        let (text, mut marks) = if let Some(file) = &self.document {
            (file.line(n), vec![])
        } else {
            (
                self.diff.text[side][n - 1].as_str(),
                self.diff.rows[i].spans[side].clone(),
            )
        };
        if let Some((line, r)) = &self.highlight
            && n == *line
        {
            marks.push(r.clone());
        }
        let hover = self
            .hover
            .as_ref()
            .filter(|l| l.line == n && (self.single || l.source.origin.side() == Some(side)))
            .map(|l| &l.token.range);
        let slice = self.slices.get(text, side, n, self.start);
        let word_hits = self
            .selected_word
            .as_deref()
            .map(|w| word_ranges(text, slice.clone(), w, self.selected_whole))
            .unwrap_or_default();
        let find_hits = self
            .find_regex
            .as_deref()
            .map(|re| find_literal_ranges(text, slice.clone(), re))
            .unwrap_or_default();
        let active_find = self
            .active_find
            .as_ref()
            .filter(|(r, s, _)| *r == i && *s == side)
            .map(|(_, _, range)| range);
        let label = styled(
            text,
            &marks,
            side,
            slice.clone(),
            self.palette,
            hover,
            &word_hits,
            &find_hits,
            active_find,
        );
        let layout = label.layout().clone();
        let get = move |v: &CodeView, position: Point<Pixels>| -> Option<Link> {
            let line = v.line(side, n);
            let byte = original_byte(
                line,
                slice.clone(),
                layout.index_for_position(position).ok()?,
            )?;
            Some(Link {
                source: v.source_for(side)?,
                line: n,
                token: token_at(line, byte)?,
            })
        };
        let click = get.clone();
        let a = self.view.clone();
        let b = self.view.clone();
        let c = self.view.clone();
        div()
            .id(("source-line", i * 2 + side))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .when(hover.is_some(), |el| el.cursor_pointer())
            .child(label)
            .on_mouse_move(move |e, _, cx| {
                let _ = a.update(cx, |v, cx| {
                    if v.resizing || v.scrubbing {
                        return;
                    }
                    v.pointer = get(v, e.position).map(|l| (l, e.position));
                    v.modifiers(e.modifiers.platform && e.pressed_button.is_none(), cx)
                });
            })
            .on_hover(move |over, _, cx| {
                if !over {
                    let _ = b.update(cx, |v, cx| {
                        if v.pointer.as_ref().is_some_and(|(l, _)| {
                            l.line == n
                                && (v.single.is_some() || l.source.origin.side() == Some(side))
                        }) {
                            v.pointer = None;
                            v.modifiers(false, cx);
                        }
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                if e.modifiers.control {
                    return;
                }
                let _ = c.update(cx, |v, cx| {
                    if let Some(link) = click(v, e.position) {
                        cx.stop_propagation();
                        if e.modifiers.platform {
                            v.pointer = None;
                            v.link = None;
                            cx.emit(Inspect::Follow(link));
                        } else {
                            // Plain click / double-click selects the word and highlights matches.
                            if v.link.take().is_some() {
                                cx.emit(Inspect::Leave);
                            }
                            let whole = !link.token.path;
                            v.set_selected_word(Some(link.token.text), whole);
                        }
                        cx.notify();
                    } else if v.selected_word.take().is_some() || v.link.take().is_some() {
                        v.selected_rows = Rc::default();
                        cx.emit(Inspect::Leave);
                        cx.notify();
                    }
                });
            })
    }

    fn row(&self, i: usize) -> Div {
        let single_row = Row {
            lines: [None, Some(i + 1)],
            ..Default::default()
        };
        let r = if self.single {
            &single_row
        } else {
            &self.diff.rows[i]
        };
        let p = self.palette;
        let height = px(self.font + 9.);
        row()
            .w_full()
            .h(height)
            .font_family("Menlo")
            .text_size(px(self.font))
            .line_height(height)
            .children((usize::from(self.single)..2).map(|side| {
                let n = r.lines[side];
                let changed = r.changed && n.is_some();
                let tint = if side == 0 { p.danger } else { p.good };
                let strength = self
                    .flash
                    .filter(|(row, _)| *row == i)
                    .map_or(0., |(_, a)| a);
                let base = if n.is_none() {
                    if p.dark { color(0x141127) } else { p.panel }
                } else if changed {
                    match (p.dark, side) {
                        (true, 0) => color(0x301828),
                        (true, _) => color(0x10282a),
                        (false, 0) => color(0xfceeef),
                        _ => color(0xeaf7f2),
                    }
                } else {
                    p.canvas
                };
                let focus = color(if p.dark { 0x443420 } else { 0xfef3d6 });
                let bg = if strength > 0. {
                    base.blend(focus.opacity(strength))
                } else {
                    base
                };
                let width = if self.single {
                    1.
                } else if side == 0 {
                    self.ratio
                } else {
                    1. - self.ratio
                };
                let view = self.view.clone();
                row()
                    .flex_none()
                    .w(gpui::relative(width))
                    .h_full()
                    .overflow_hidden()
                    .bg(bg)
                    .child(
                        div()
                            .id(("number", i * 2 + side))
                            .flex_none()
                            .w(px(if self.single { 58. } else { 42. }))
                            .pr_1()
                            .text_right()
                            .when(side == 0 || self.single, |el| {
                                el.border_l(px(2.)).border_color(p.warn.opacity(strength))
                            })
                            .text_size(px(self.font - 1.))
                            .text_color(if changed { tint } else { p.faint })
                            .child(n.map(|v| v.to_string()).unwrap_or_default())
                            .when_some(n.filter(|_| !self.single), |el, n| {
                                el.cursor_pointer()
                                    .hover(move |s| s.text_color(p.accent))
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |v, cx| {
                                            if let Some(s) = v.source_for(side) {
                                                cx.emit(Inspect::Open(s.at(n, 0)))
                                            }
                                        });
                                    })
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(if self.single { 14. } else { 12. }))
                            .text_color(tint)
                            .child(if !changed {
                                ""
                            } else if side == 0 {
                                "−"
                            } else {
                                "+"
                            }),
                    )
                    .when_some(n, |el, n| el.child(self.cell(i, side, n)))
            }))
    }
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self
            .dark
            .map(Palette::new)
            .unwrap_or_else(|| Palette::system(window));
        let d = self.diff.clone();
        let single = self.single.is_some();
        let width = f32::from(self.scroll.0.borrow().base_handle.bounds().size.width);
        let minimum = if width > 1. {
            (115. / width).clamp(0.15, 0.45)
        } else {
            0.15
        };
        let ratio = (self.split as f32 / 1000.).clamp(minimum, 1. - minimum);
        let header = row()
            .flex_none()
            .h(px(31.))
            .bg(p.panel)
            .border_b_1()
            .border_color(p.line)
            .children((0..2).map(|s| {
                let name = self.paths[s].as_deref().unwrap_or(if s == 0 {
                    tr("无旧版", "No old version")
                } else {
                    tr("无新版", "No new version")
                });
                let view = cx.entity().downgrade();
                row()
                    .id(("source-header", s))
                    .flex_none()
                    .w(gpui::relative(if s == 0 { ratio } else { 1. - ratio }))
                    .h_full()
                    .px_2()
                    .gap_2()
                    .child(
                        strong(
                            if s == 0 {
                                tr("旧", "Old")
                            } else {
                                tr("新", "New")
                            },
                            if s == 0 { p.danger } else { p.good },
                            12.,
                        )
                        .flex_none(),
                    )
                    .child(label(name.to_string(), p.weak, 12.).flex_1().truncate())
                    .when(self.paths[s].is_some(), |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(p.raised))
                            .child(
                                label(
                                    trf!(
                                        "{} 行{}",
                                        "{} lines{}",
                                        d.text[s].len(),
                                        if !d.text[s].is_empty() && !d.final_lf[s] {
                                            tr(" · 无末尾换行", " · no trailing newline")
                                        } else {
                                            ""
                                        }
                                    ),
                                    p.faint,
                                    11.,
                                )
                                .flex_none(),
                            )
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |v, cx| {
                                    let top = v.top();
                                    let n = v
                                        .diff
                                        .rows
                                        .iter()
                                        .skip(top)
                                        .find_map(|r| r.lines[s])
                                        .unwrap_or(1);
                                    if let Some(source) = v.source_for(s) {
                                        cx.emit(Inspect::Open(source.at(n, 0)))
                                    }
                                });
                            })
                    })
            }));
        let active_find = self
            .find_matches
            .get(self.find_index)
            .map(|m| (m.row, m.side, m.range.clone()));
        let paint = Paint {
            slices: self.slices.clone(),
            view: cx.entity().downgrade(),
            diff: d.clone(),
            document: self.document.clone(),
            palette: p,
            font: self.font,
            start: self.column,
            flash: self.pulse,
            ratio,
            single,
            hover: self.link.clone(),
            selected_word: self.selected_word.clone(),
            selected_whole: self.selected_whole,
            find_regex: self.find_regex.clone(),
            active_find,
            highlight: self.highlight.clone(),
        };
        let row_count = self.row_count();
        let show_minimap = !single && row_count > 0;
        let body = if row_count == 0 {
            row()
                .flex_1()
                .justify_center()
                .child(label(tr("空文件", "Empty file"), p.weak, 14.))
                .into_any_element()
        } else {
            let list = uniform_list("comparison", row_count, move |range, _, _| {
                range.map(|i| paint.row(i)).collect()
            })
            .size_full()
            .track_scroll(self.scroll.clone());
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .on_scroll_wheel(cx.listener(|v, e, w, cx| v.moved(e, w, cx)))
                .child(list)
                .into_any_element()
        };
        let mut compare = col()
            .flex_1()
            .h_full()
            .relative()
            .overflow_hidden()
            .when(!single, |el| el.child(header))
            .child(body);
        if show_minimap {
            let moving = self.resizing;
            compare = compare.child(
                div()
                    .id("diff-sash")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(ratio))
                    .ml(px(-5.))
                    .w(px(10.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .justify_center()
                    .occlude()
                    .hover(move |s| s.bg(p.accent.opacity(0.16)))
                    .child(
                        div()
                            .w(px(if moving { 2. } else { 1. }))
                            .h_full()
                            .bg(if moving { p.accent } else { p.line }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, e: &MouseDownEvent, _, cx| {
                            v.leave(cx);
                            if e.click_count >= 2 {
                                v.split = 500;
                                v.resizing = false;
                                cx.emit(SplitMoved(500));
                            } else {
                                v.resizing = true;
                            }
                            cx.stop_propagation();
                            cx.notify()
                        }),
                    ),
            );
        }
        let mut surface = div()
            .flex()
            .flex_row()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(compare);
        if show_minimap {
            let bounds_cell = self.minimap_bounds.clone();
            let bounds_paint = self.minimap_bounds.clone();
            let marks = self.minimap_marks.clone();
            let marker_rows = if !self.find_rows.is_empty() {
                (self.find_rows.clone(), p.warn.opacity(0.95))
            } else {
                (self.selected_rows.clone(), p.accent.opacity(0.8))
            };
            let scroll = self.scroll.clone();
            let row_h = self.height();
            let scrubbing = self.scrubbing;
            let track_bg = if p.dark { color(0x110e20) } else { p.panel };
            let thumb_bg = if p.dark {
                color(0xffffff).opacity(if scrubbing { 0.18 } else { 0.11 })
            } else {
                color(0x000000).opacity(if scrubbing { 0.16 } else { 0.09 })
            };
            let minimap = div()
                .id("diff-minimap")
                .flex_1()
                .w_full()
                .min_h_0()
                .bg(track_bg)
                .border_l_1()
                .border_color(p.line)
                .cursor_pointer()
                .occlude()
                .child(
                    canvas(
                        move |bounds, _, _| {
                            bounds_cell.set(bounds);
                            bounds
                        },
                        move |bounds, _, window, _| {
                            bounds_paint.set(bounds);
                            let track_h = f32::from(bounds.size.height);
                            let track_w = f32::from(bounds.size.width);
                            if track_h <= 1. || track_w <= 1. {
                                return;
                            }
                            let (visible, top) = {
                                let state = scroll.0.borrow();
                                let vh = f32::from(state.base_handle.bounds().size.height);
                                let visible = (vh / row_h).max(1.);
                                let top = if let Some(pending) = &state.deferred_scroll_to_item {
                                    match pending.strategy {
                                        ScrollStrategy::Center => {
                                            (pending.item_index as f32 - visible * 0.5).max(0.)
                                        }
                                        ScrollStrategy::Bottom => {
                                            (pending.item_index as f32 - visible).max(0.)
                                        }
                                        ScrollStrategy::Top => pending.item_index as f32,
                                    }
                                } else {
                                    (-f32::from(state.base_handle.offset().y) / row_h).max(0.)
                                };
                                (visible, top)
                            };
                            let (thumb_y, thumb_h) =
                                minimap_thumb(row_count, visible, top, track_h);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x, bounds.origin.y + px(thumb_y)),
                                    size(bounds.size.width, px(thumb_h)),
                                ),
                                thumb_bg,
                            ));
                            let mut del_runs = Vec::new();
                            let mut add_runs = Vec::new();
                            let inv = track_h / row_count as f32;
                            for &(start, end, mask) in marks.iter() {
                                let y0 = start as f32 * inv;
                                let y1 = (end as f32 * inv).max(y0 + 2.5).min(track_h);
                                if mask & MARK_DEL != 0 {
                                    merge_interval(&mut del_runs, y0, y1);
                                }
                                if mask & MARK_ADD != 0 {
                                    merge_interval(&mut add_runs, y0, y1);
                                }
                            }
                            let gap = 0.5;
                            let pad = 1.5;
                            let col_w = ((track_w - pad * 2. - gap) * 0.5).max(2.);
                            for (runs, x_off, tint) in [
                                (del_runs, pad, p.danger.opacity(0.9)),
                                (add_runs, pad + col_w + gap, p.good.opacity(0.9)),
                            ] {
                                for (y0, y1) in runs {
                                    let h = (y1 - y0).max(2.).min(track_h - y0);
                                    if h > 0. {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(
                                                    bounds.origin.x + px(x_off),
                                                    bounds.origin.y + px(y0),
                                                ),
                                                size(px(col_w), px(h)),
                                            ),
                                            tint,
                                        ));
                                    }
                                }
                            }
                            let (rows, tick_tint) = &marker_rows;
                            if !rows.is_empty() {
                                let mut ticks = Vec::new();
                                for &r in rows.iter() {
                                    let y0 = r as f32 * inv;
                                    let y1 = (y0 + 2.).min(track_h);
                                    merge_interval(&mut ticks, y0, y1);
                                }
                                for (y0, y1) in ticks {
                                    let h = (y1 - y0).max(2.).min(track_h - y0);
                                    if h > 0. {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(
                                                    bounds.origin.x + px(1.),
                                                    bounds.origin.y + px(y0),
                                                ),
                                                size(px((track_w - 2.).max(2.)), px(h)),
                                            ),
                                            *tick_tint,
                                        ));
                                    }
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, e: &MouseDownEvent, _, cx| {
                        v.scrubbing = true;
                        v.scrub_to(e.position.y, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                    if v.scrubbing {
                        v.drag_minimap(e, cx);
                    }
                }));
            surface = surface.child(
                col()
                    .flex_none()
                    .w(px(MINIMAP_WIDTH))
                    .h_full()
                    .child(
                        div()
                            .flex_none()
                            .h(px(31.))
                            .w_full()
                            .bg(p.panel)
                            .border_b_1()
                            .border_l_1()
                            .border_color(p.line),
                    )
                    .child(minimap),
            );
        }
        let mut footer = row()
            .flex_none()
            .px_3()
            .gap_2()
            .h(px(34.))
            .border_t_1()
            .border_color(p.line);
        if !single {
            let count = d.changes.len();
            let index = d.changes.partition_point(|&i| i <= self.anchor);
            footer = footer
                .child(
                    label(
                        if count == 0 {
                            tr("内容一致", "Identical").into()
                        } else {
                            trf!("变更 {} / {}", "Change {} / {}", index.max(1), count)
                        },
                        p.weak,
                        12.,
                    )
                    .flex_none(),
                )
                .when(d.simplified, |s| {
                    s.child(badge(tr("粗略对齐", "Rough alignment"), p.warn))
                });
            for (id, title, next) in [("previous", "↑", false), ("next", "↓", true)] {
                let to = d.adjacent(self.anchor, next);
                footer = footer.child(
                    button(
                        id,
                        title,
                        if to.is_none() {
                            Kind::Disabled
                        } else {
                            Kind::Quiet
                        },
                        p,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(i) = to {
                                v.jump(i, true, cx)
                            }
                        }),
                    )
                    .h(px(23.)),
                );
            }
        }
        footer = footer.child(spacer());
        if let Some(all_read) = self.review_state {
            footer = footer
                .child(
                    button(
                        "review-complete",
                        if all_read {
                            tr("✓ 全部已阅读", "✓ All read")
                        } else {
                            tr("已阅读完成", "Done reading")
                        },
                        if all_read { Kind::On } else { Kind::Primary },
                        p,
                        cx.listener(|_, _, _, cx| cx.emit(ReviewComplete)),
                    )
                    .h(px(24.))
                    .px_3()
                    .flex_none(),
                )
                .child(spacer());
        }
        if self.column > 0 {
            footer = footer.child(
                button(
                    "col-start",
                    trf!(
                        "↤  回行首 · 列 {}",
                        "↤  Line start · col {}",
                        self.column + 1
                    ),
                    Kind::Link,
                    p,
                    cx.listener(|v, _, _, cx| v.horizontal(isize::MIN, cx)),
                )
                .h(px(24.))
                .flex_none(),
            );
        } else {
            footer = footer.child(
                label(
                    tr(
                        "单击选中高亮 · ⌘悬停预览 · ⌘点击跳转",
                        "Click to highlight · ⌘-hover to peek · ⌘-click to jump",
                    ),
                    p.faint,
                    11.,
                )
                .min_w_0()
                .truncate(),
            );
        }
        col()
            .size_full()
            .bg(p.canvas)
            .text_color(p.text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    let cleared_sel = v.selected_word.take().is_some();
                    if cleared_sel {
                        v.selected_rows = Rc::default();
                    }
                    let cleared_link = v.link.take().is_some();
                    if cleared_link {
                        cx.emit(Inspect::Leave);
                    }
                    if cleared_sel || cleared_link {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.finish_resize(cx);
                    v.finish_scrub(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.finish_resize(cx);
                    v.finish_scrub(cx);
                }),
            )
            .child(surface)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MARK_ADD, MARK_DEL, build_minimap_marks, column_slice, columns, merge_interval,
        minimap_thumb, original_byte, word_ranges,
    };
    use crate::compare::Comparison;
    #[test]
    fn word_ranges_match_whole_words_only_when_requested() {
        let line = "const foo = fooBar + foo(bar) + _foo;";
        assert_eq!(
            word_ranges(line, 0..line.len(), "foo", true),
            vec![6..9, 21..24]
        );
        assert_eq!(
            word_ranges(line, 0..line.len(), "foo", false),
            vec![6..9, 12..15, 21..24, 33..36]
        );
    }
    #[test]
    fn minimap_marks_coalesce_and_track_sides() {
        let diff = Comparison::build("a\nb\nc\nd\n", "a\nB\nC\nd\ne\n");
        let marks = build_minimap_marks(&diff);
        assert_eq!(marks, vec![(1, 3, MARK_DEL | MARK_ADD), (4, 5, MARK_ADD)]);
        let deleted = Comparison::build("a\nb\nc\n", "a\nc\n");
        assert_eq!(build_minimap_marks(&deleted), vec![(1, 2, MARK_DEL)]);
        let mut merged = Vec::new();
        merge_interval(&mut merged, 10., 12.5);
        merge_interval(&mut merged, 12.8, 15.0);
        merge_interval(&mut merged, 30., 32.5);
        assert_eq!(merged, vec![(10., 15.0), (30., 32.5)]);
        assert_eq!(minimap_thumb(10, 20., 0., 100.), (0., 100.));
        assert_eq!(minimap_thumb(100, 10., 0., 200.), (0., 20.));
        assert_eq!(minimap_thumb(100, 10., 90., 200.), (180., 20.));
        assert_eq!(minimap_thumb(10_000, 10., 5_000., 200.).1, 18.);
    }
    #[test]
    fn preview_offsets_match_snapshot_line_numbers_including_empty_lines() {
        for input in ["", "\n", "\r\n", "\n\n\n", "🌟\n王\n\n", "a\r\n\t😁\nb"] {
            let doc = super::SourceText::prepare(input.into());
            assert_eq!(
                (1..=doc.len()).map(|n| doc.line(n)).collect::<Vec<_>>(),
                input.split_terminator('\n').collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn clicking_adjusts_for_display_tabs_and_unicode() {
        let src = "净\tlet 用户 = 0";
        assert_eq!(
            original_byte(src, column_slice(src, 0), 11),
            src.find("用户")
        );
        assert_eq!(
            original_byte(src, column_slice(src, 1), 8),
            src.find("用户")
        );
        assert_eq!(original_byte(src, column_slice(src, 0), 99), None);
    }
    #[test]
    fn end_of_line_uses_whole_graphemes() {
        for symbol in ["e\u{301}", "👨‍👩‍👧‍👦", "🇨🇳", "a"] {
            let row = format!("{}到末尾", symbol.repeat(1024));
            assert_eq!(columns(&row), 1027);
            let page = &row[column_slice(&row, 11)];
            assert_eq!(page, symbol.repeat(640));
            let last = &row[column_slice(&row, columns(&row) - 8)];
            assert_eq!(last, format!("{}到末尾", symbol.repeat(5)));
            assert!(row[column_slice(&row, 1100)].is_empty());
        }
    }
}
