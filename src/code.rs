//! One immutable document pair. The code cells are styled labels, never editors.
use crate::{
    compare::{Comparison, Row},
    navigation::{Link, Location, Origin, Source, token_at},
    ui::*,
};
use gpui::{prelude::*, *};
use std::{ops::Range, rc::Rc, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

pub struct Scrolled;
pub struct SplitMoved(pub u16);
#[derive(Clone, Debug)]
pub enum Inspect {
    Hover(Link, Point<Pixels>),
    Follow(Link),
    Open(Location),
    Leave,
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
    single: Option<Source>,
    document: Option<Rc<SourceText>>,
    slices: Rc<ViewportSlices>,
    pointer: Option<(Link, Point<Pixels>)>,
    link: Option<Link>,
    highlight: Option<(usize, Range<usize>)>,
}
impl EventEmitter<Scrolled> for CodeView {}
impl EventEmitter<SplitMoved> for CodeView {}
impl EventEmitter<Inspect> for CodeView {}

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
            single: None,
            document: None,
            slices: Rc::default(),
            pointer: None,
            link: None,
            highlight: None,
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
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.pointer = None;
        self.modifiers(false, cx);
    }
    pub fn dragging_split(&self) -> bool {
        self.resizing
    }
    pub fn drag_split(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button == Some(MouseButton::Left) {
            self.resize(e.position.x, cx)
        } else {
            self.finish_resize(cx)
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
            let active = marks.iter().any(|m| m.contains(&(pos + left)));
            let next = marks
                .iter()
                .flat_map(|m| [m.start, m.end])
                .chain(hover.into_iter().flat_map(|m| [m.start, m.end]))
                .filter(|&x| x > pos + left && x < end + left)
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
            runs.push((
                a..text.len(),
                HighlightStyle {
                    color: Some(if hover.is_some_and(|m| m.contains(&(pos + left))) {
                        p.accent
                    } else {
                        fg
                    }),
                    underline: hover.filter(|m| m.contains(&(pos + left))).map(|_| {
                        UnderlineStyle {
                            color: Some(p.accent),
                            thickness: px(1.),
                            wavy: false,
                        }
                    }),
                    background_color: active.then_some(inline),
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
        let label = styled(text, &marks, side, slice.clone(), self.palette, hover);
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
                    if v.resizing {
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
                            v.leave(cx)
                        }
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                if !e.modifiers.platform {
                    return;
                }
                let _ = c.update(cx, |v, cx| {
                    if let Some(link) = click(v, e.position) {
                        v.pointer = None;
                        v.link = None;
                        cx.stop_propagation();
                        cx.emit(Inspect::Follow(link));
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
                    "无旧版"
                } else {
                    "无新版"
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
                            if s == 0 { "旧" } else { "新" },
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
                                    format!(
                                        "{} 行{}",
                                        d.text[s].len(),
                                        if !d.text[s].is_empty() && !d.final_lf[s] {
                                            " · 无末尾换行"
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
            highlight: self.highlight.clone(),
        };
        let body = if self.row_count() == 0 {
            row()
                .flex_1()
                .justify_center()
                .child(label("空文件", p.weak, 14.))
                .into_any_element()
        } else {
            let list = uniform_list("comparison", self.row_count(), move |range, _, _| {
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
        let mut surface = col()
            .flex_1()
            .relative()
            .overflow_hidden()
            .when(!single, |el| el.child(header))
            .child(body);
        if !single && self.row_count() > 0 {
            let moving = self.resizing;
            surface = surface.child(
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
                            "内容一致".into()
                        } else {
                            format!("变更 {} / {}", index.max(1), count)
                        },
                        p.weak,
                        12.,
                    )
                    .flex_none(),
                )
                .when(d.simplified, |s| s.child(badge("粗略对齐", p.warn)));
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
        if self.column > 0 {
            footer = footer.child(
                button(
                    "col-start",
                    format!("↤  回行首 · 列 {}", self.column + 1),
                    Kind::Link,
                    p,
                    cx.listener(|v, _, _, cx| v.horizontal(isize::MIN, cx)),
                )
                .h(px(24.)),
            );
        } else {
            footer = footer.child(label("⌘ 悬停预览 · 点击跳转", p.faint, 11.).truncate());
        }
        col()
            .size_full()
            .bg(p.canvas)
            .text_color(p.text)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| v.finish_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| v.finish_resize(cx)),
            )
            .child(surface)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{column_slice, columns, original_byte};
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
