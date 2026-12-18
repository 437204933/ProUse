//! One immutable document pair. The code cells are styled labels, never editors.
use crate::{compare::Comparison, ui::*};
use gpui::{prelude::*, *};
use std::{ops::Range, rc::Rc, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

pub struct Scrolled;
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
}
impl EventEmitter<Scrolled> for CodeView {}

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
        };
        view.jump(anchor, target.is_some() || saved.is_none(), cx);
        view
    }
    fn height(&self) -> f32 {
        self.font + 10.
    }
    pub fn top(&self) -> usize {
        let state = self.scroll.0.borrow();
        if let Some(pending) = &state.deferred_scroll_to_item {
            return pending.item_index;
        }
        ((-f32::from(state.base_handle.offset().y) / self.height())
            .round()
            .max(0.) as usize)
            .min(self.diff.rows.len().saturating_sub(1))
    }
    fn page_size(&self) -> usize {
        (f32::from(self.scroll.0.borrow().base_handle.bounds().size.height) / self.height()).floor()
            as usize
    }
    fn jump(&mut self, row: usize, highlight: bool, cx: &mut Context<Self>) {
        self.anchor = row.min(self.diff.rows.len().saturating_sub(1));
        if self.diff.rows.is_empty() {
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
            "end" => self.diff.rows.len().saturating_sub(1),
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
    fn horizontal(&mut self, steps: isize, cx: &mut Context<Self>) {
        self.column = self
            .column
            .saturating_add_signed(steps)
            .min(self.max.saturating_sub(8));
        cx.notify();
    }
    fn moved(&mut self, ev: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(self.height()));
        if d.x.abs() > d.y.abs() {
            self.horizontal((-f32::from(d.x) / 6.).round() as isize, cx);
        } else {
            cx.on_next_frame(window, |v, _, cx| {
                let top = v.top();
                v.anchor = if top + v.page_size() + 1 >= v.diff.rows.len() {
                    v.diff.rows.len().saturating_sub(1)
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
    start: usize,
    p: Palette,
) -> StyledText {
    let range = column_slice(source, start);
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
                    color: Some(fg),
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

fn code_row(
    d: &Comparison,
    i: usize,
    p: Palette,
    font: f32,
    start: usize,
    flash: Option<(usize, f32)>,
) -> Div {
    let r = &d.rows[i];
    let height = px(font + 10.);
    row()
        .w_full()
        .h(height)
        .font_family("Menlo")
        .text_size(px(font))
        .line_height(height)
        .children((0..2).map(|side| {
            let n = r.lines[side];
            let changed = r.changed && n.is_some();
            let tint = if side == 0 { p.danger } else { p.good };
            let strength = flash
                .filter(|(row, _)| *row == i)
                .map_or(0., |(_, alpha)| alpha);
            let base = if n.is_none() {
                if p.dark { color(0x181c23) } else { p.panel }
            } else if changed {
                match (p.dark, side) {
                    (true, 0) => color(0x2b181c),
                    (true, _) => color(0x132a23),
                    (false, 0) => color(0xfceeef),
                    _ => color(0xeaf7f2),
                }
            } else {
                p.canvas
            };
            let focus = color(if p.dark { 0x3a2f18 } else { 0xfef3d6 });
            let background = if strength > 0. {
                base.blend(focus.opacity(strength))
            } else {
                base
            };
            row()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .bg(background)
                .when(side == 1, |s| s.border_l_1().border_color(p.line))
                .child(
                    div()
                        .flex_none()
                        .w(px(59.))
                        .when(side == 0, |line| {
                            line.border_l(px(3.)).border_color(p.warn.opacity(strength))
                        })
                        .pr_2()
                        .text_right()
                        .text_size(px(font - 1.))
                        .text_color(if changed { tint } else { p.faint })
                        .child(n.map(|v| v.to_string()).unwrap_or_default()),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(18.))
                        .text_color(tint)
                        .child(if !changed {
                            ""
                        } else if side == 0 {
                            "−"
                        } else {
                            "+"
                        }),
                )
                .when_some(n, |el, n| {
                    el.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(styled(&d.text[side][n - 1], &r.spans[side], side, start, p)),
                    )
                })
        }))
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self
            .dark
            .map(Palette::new)
            .unwrap_or_else(|| Palette::system(window));
        let d = self.diff.clone();
        let (start, pulse, font) = (self.column, self.pulse, self.font);
        let header = row()
            .flex_none()
            .bg(p.panel)
            .border_b_1()
            .border_color(p.line)
            .h(px(35.))
            .children((0..2).map(|s| {
                let name = self.paths[s].as_deref().unwrap_or(if s == 0 {
                    "新增文件 · 无旧版"
                } else {
                    "文件已删除 · 无新版"
                });
                row()
                    .flex_1()
                    .h_full()
                    .gap_2()
                    .px_3()
                    .when(s == 1, |el| el.border_l_1().border_color(p.line))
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
                        el.child(
                            label(
                                format!(
                                    "{} 行{}",
                                    d.text[s].len(),
                                    if !d.text[s].is_empty() && !d.final_lf[s] {
                                        " · 末行无换行"
                                    } else {
                                        ""
                                    }
                                ),
                                p.faint,
                                11.,
                            )
                            .flex_none(),
                        )
                    })
            }));
        let body = if d.rows.is_empty() {
            row()
                .flex_1()
                .justify_center()
                .child(label("空文件 · 两侧均无文本行", p.weak, 14.))
                .into_any_element()
        } else {
            let list = uniform_list("comparison", d.rows.len(), move |range, _, _| {
                range
                    .map(|i| code_row(&d, i, p, font, start, pulse))
                    .collect()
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
        let count = self.diff.changes.len();
        let index = self.diff.changes.partition_point(|&i| i <= self.anchor);
        let change = if count == 0 {
            "内容一致".to_string()
        } else {
            format!("变更 {} / {}", index.max(1), count)
        };
        let mut footer = row()
            .flex_none()
            .h(px(44.))
            .gap_2()
            .px_3()
            .border_t_1()
            .border_color(p.line)
            .bg(p.canvas)
            .child(label(change, p.weak, 12.))
            .when(self.diff.simplified, |el| {
                el.child(badge("粗略对齐 · 全文保留", p.warn))
            })
            .child(spacer());
        if self.max > 12 {
            for (id, title, steps) in [
                ("col-start", "行首", isize::MIN),
                ("col-left", "‹", -10),
                ("col-right", "›", 10),
                ("col-end", "行尾", isize::MAX),
            ] {
                let disabled = if steps < 0 {
                    start == 0
                } else {
                    start >= self.max.saturating_sub(8)
                };
                footer = footer.child(button(
                    id,
                    title,
                    if disabled {
                        Kind::Disabled
                    } else {
                        Kind::Quiet
                    },
                    p,
                    cx.listener(move |v, _, _, cx| v.horizontal(steps, cx)),
                ));
            }
            if start > 0 {
                footer = footer.child(label(format!("第 {} 列起", start + 1), p.weak, 11.));
            }
        }
        for (id, title, next) in [("previous", "↑ 上一处", false), ("next", "↓ 下一处", true)]
        {
            let to = self.diff.adjacent(self.anchor, next);
            footer = footer.child(button(
                id,
                title,
                if to.is_none() {
                    Kind::Disabled
                } else {
                    Kind::Normal
                },
                p,
                cx.listener(move |v, _, _, cx| {
                    if let Some(i) = to {
                        v.jump(i, true, cx);
                    }
                }),
            ));
        }
        col()
            .size_full()
            .bg(p.canvas)
            .text_color(p.text)
            .child(header)
            .child(body)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{column_slice, columns};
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
