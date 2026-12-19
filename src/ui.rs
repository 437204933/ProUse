use gpui::{prelude::*, *};

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub canvas: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub weak: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub accent_bg: Hsla,
    pub action: Hsla,
    pub good: Hsla,
    pub danger: Hsla,
    pub warn: Hsla,
    pub shared: Hsla,
}

pub fn color(value: u32) -> Hsla {
    rgb(value).into()
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let pick = |light, night| color(if dark { night } else { light });
        Self {
            dark,
            canvas: pick(0xfcfbf9, 0x151322),
            panel: pick(0xf4f3f0, 0x100e1c),
            raised: pick(0xeae8e3, 0x211d32),
            line: pick(0xe2dfd9, 0x302a45),
            text: pick(0x181a1f, 0xf1edf9),
            weak: pick(0x555c68, 0xb1a9c8),
            faint: pick(0x606875, 0xaaa1bd),
            accent: pick(0x1b56b5, 0xb9acff),
            accent_bg: pick(0xe8f0fd, 0x2b2359),
            action: pick(0x1950a8, 0x624ac7),
            good: pick(0x0e7c5c, 0x4dd0a4),
            danger: pick(0xb9383e, 0xf4838a),
            warn: pick(0x90520d, 0xe6b35a),
            shared: pick(0x4e5aa8, 0x9ca7f5),
        }
    }
    pub fn system(window: &Window) -> Self {
        Self::new(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ))
    }
}

pub fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}
pub fn col() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub fn spacer() -> Div {
    div().flex_1()
}
pub fn label(text: impl Into<SharedString>, fg: Hsla, size: f32) -> Div {
    div().text_size(px(size)).text_color(fg).child(text.into())
}
pub fn strong(text: impl Into<SharedString>, fg: Hsla, size: f32) -> Div {
    label(text, fg, size).font_weight(FontWeight::SEMIBOLD)
}
pub fn badge(text: impl Into<SharedString>, fg: Hsla) -> Div {
    strong(text, fg, 11.)
        .flex_none()
        .bg(fg.opacity(0.10))
        .px_2()
        .py_0p5()
        .rounded_md()
        .whitespace_nowrap()
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
    Quiet,
    Link,
    Disabled,
    Danger,
    On,
}
pub fn button(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    kind: Kind,
    p: Palette,
    callback: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, fg, stroke) = match kind {
        Kind::Primary => (p.action, color(0xffffff), p.action),
        Kind::Normal => (p.canvas, p.text, p.line),
        Kind::Disabled => (p.raised, p.faint, p.line),
        Kind::Quiet => (transparent_black(), p.weak, transparent_black()),
        Kind::Link => (transparent_black(), p.accent, transparent_black()),
        Kind::On => (p.accent_bg, p.accent, p.accent.opacity(0.18)),
        Kind::Danger => (p.danger.opacity(0.08), p.danger, p.danger.opacity(0.20)),
    };
    let item = row()
        .id(id)
        .flex_none()
        .justify_center()
        .h(px(30.))
        .px(px(if kind == Kind::Quiet { 7. } else { 11. }))
        .rounded(px(7.))
        .border_1()
        .border_color(stroke)
        .bg(bg)
        .text_color(fg)
        .whitespace_nowrap()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .child(title.into());
    if kind == Kind::Disabled {
        return item;
    }
    item.cursor_pointer()
        .hover(move |s| {
            s.bg(if kind == Kind::Primary {
                if p.dark {
                    color(0x336fd2)
                } else {
                    color(0x15478f)
                }
            } else {
                p.raised
            })
        })
        .on_click(move |ev, win, cx| {
            cx.stop_propagation();
            callback(ev, win, cx);
        })
}
fn transparent_black() -> Hsla {
    color(0).opacity(0.)
}
