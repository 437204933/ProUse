//! Phase-one smoke test of the exact read-only component used by the app.
use gpui::{prelude::*, *};
use prouse::{code::CodeView, compare::Comparison, ui::*};

struct Probe {
    active: Option<Entity<CodeView>>,
    focus: FocusHandle,
}
impl Probe {
    fn open(&mut self, cx: &mut Context<Self>) {
        let old = (1..=160)
            .map(|n| format!("const delay{n} = {n};"))
            .collect::<Vec<_>>();
        let mut new = old.clone();
        new[7] = "clearTimeout(id);  // 取消计时".to_string();
        new.insert(62, "if (stopped) return;".into());
        new[160] = "const delay160 = 0;  // 最后一行".to_string();
        let diff = Comparison::build(&old.join("\n"), &new.join("\n"));
        self.active = Some(cx.new(|cx| {
            CodeView::new(
                diff,
                [Some("timer.ts".into()), Some("timer.ts".into())],
                None,
                None,
                14.,
                None,
                cx,
            )
        }));
        cx.notify();
    }
}
impl Render for Probe {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w);
        let mut root = col()
            .size_full()
            .track_focus(&self.focus)
            .bg(p.canvas)
            .text_color(p.text)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                let key = e.keystroke.key.as_str();
                if key == "enter" && v.active.is_none() {
                    v.open(cx);
                } else if key == "escape" {
                    v.active = None;
                    cx.notify();
                } else if matches!(key, "space" | "end" | "home" | "pageup" | "pagedown")
                    && let Some(view) = &v.active
                {
                    view.update(cx, |v, cx| v.page(key, cx));
                }
            }));
        if let Some(view) = &self.active {
            root = root
                .child(
                    row()
                        .h(px(56.))
                        .px_4()
                        .child(strong("后台重试   /   timer.ts", p.text, 15.))
                        .child(spacer())
                        .child(button(
                            "close",
                            "返回概览",
                            Kind::Normal,
                            p,
                            cx.listener(|v, _, _, cx| {
                                v.active = None;
                                cx.notify()
                            }),
                        )),
                )
                .child(div().flex_1().min_h_0().child(view.clone()));
        } else {
            root = root.child(
                col()
                    .gap_4()
                    .p_8()
                    .child(strong("后台重试", p.text, 24.))
                    .child(label("取消之后，等待中的回调是否还会触发？", p.weak, 16.))
                    .child(row().child(button(
                        "open",
                        "打开 timer.ts",
                        Kind::Primary,
                        p,
                        cx.listener(|v, _, _, cx| {
                            v.open(cx);
                        }),
                    ))),
            );
        }
        root
    }
}
fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1060.), px(670.)), cx);
        let verify = std::env::args().any(|a| a == "--verify");
        let handle = cx
            .open_window(
                WindowOptions {
                    focus: !verify,
                    show: !verify,
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |w, cx| {
                    w.set_window_title("ProUse · 单文件验证");
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        focus.focus(w);
                        Probe {
                            active: None,
                            focus,
                        }
                    })
                },
            )
            .unwrap();
        if verify {
            let h: AnyWindowHandle = handle.into();
            let draw = |cx: &mut App| h.update(cx, |_, w, cx| w.draw(cx).clear()).unwrap();
            draw(cx);
            assert!(handle.read(cx).unwrap().active.is_none());
            println!("overview: 0 code views");
            h.update(cx, |_, w, cx| {
                w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
            })
            .unwrap();
            draw(cx);
            let v = handle
                .read(cx)
                .unwrap()
                .active
                .clone()
                .expect("explicit Enter opens one view");
            assert_eq!(v.read(cx).diff.text[0].len(), 160);
            assert_eq!(v.read(cx).diff.text[1].len(), 161);
            println!(
                "file: old 160, new 161, changes {:?}",
                v.read(cx).diff.changes
            );
            let key = |cx: &mut App, k: &str| {
                h.update(cx, |_, w, cx| {
                    w.dispatch_keystroke(Keystroke::parse(k).unwrap(), cx);
                })
                .unwrap();
                draw(cx);
            };
            key(cx, "end");
            let last = v.read(cx).top();
            assert!(last > 100, "End did not move the viewport, got {last}");
            key(cx, "space");
            assert_eq!(last, v.read(cx).top());
            assert_eq!(handle.read(cx).unwrap().active.as_ref().unwrap(), &v);
            key(cx, "a");
            assert_eq!(v.read(cx).diff.text[1][7], "clearTimeout(id);  // 取消计时");
            key(cx, "escape");
            assert!(handle.read(cx).unwrap().active.is_none());
            println!("End/Space clamped at row {last}, input immutable, Escape: 0 views");
            cx.quit();
        }
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
    });
}
