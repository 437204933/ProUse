//! Opt-in native QA. Uses an isolated store and GPUI on the main thread.
//! The production bundle is built without this feature.
use super::*;
use gpui_component::Root;
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(reader_test_frames)]
mod frames;
#[cfg(not(reader_test_frames))]
mod verify;

struct Ui {
    h: AnyWindowHandle,
    r: Entity<Reader>,
    cx: AsyncApp,
}
impl Ui {
    fn frame<T>(&self, f: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        self.cx
            .update(|cx| self.h.update(cx, |_, w, cx| f(w, cx)).unwrap())
            .unwrap()
    }
    fn draw(&self) {
        self.frame(|w, cx| w.draw(cx).clear());
    }
    fn act<T>(&self, f: impl FnOnce(&mut Reader, &mut Window, &mut Context<Reader>) -> T) -> T {
        self.frame(|w, cx| {
            self.r.update(cx, |v, cx| {
                let res = f(v, w, cx);
                cx.notify();
                res
            })
        })
    }
    fn read<T>(&self, f: impl FnOnce(&Reader, &App) -> T) -> T {
        self.cx.update(|cx| f(self.r.read(cx), cx)).unwrap()
    }
    fn key(&self, key: &str) {
        self.frame(|w, cx| {
            w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
        });
        self.draw();
    }
    async fn until(&self, predicate: impl Fn(&Reader) -> bool) {
        let start = Instant::now();
        while !self.read(|v, _| predicate(v)) {
            assert!(
                start.elapsed() < Duration::from_secs(45),
                "native action timed out"
            );
            self.cx
                .background_executor()
                .timer(Duration::from_millis(1))
                .await;
        }
        self.draw();
    }
    async fn import(&self, path: impl AsRef<Path>) -> f64 {
        let path = path.as_ref().to_owned();
        let start = Instant::now();
        self.act(|v, _, cx| v.import(path, cx));
        self.draw();
        self.until(|v| v.opening.is_none()).await;
        let elapsed = ms(start);
        self.read(|v, _| {
            assert!(
                v.failure.is_empty() && v.save_error.is_empty(),
                "import failed"
            )
        });
        elapsed
    }
    async fn file(&self, m: &str, id: &str, loc: Option<(usize, usize)>) -> f64 {
        let start = Instant::now();
        self.act(|v, _, cx| v.open_file(m, id, loc, cx));
        self.draw();
        self.until(|v| !matches!(v.pane, Pane::Loading)).await;
        let elapsed = ms(start);
        self.read(|v, cx| {
            assert_eq!(v.selection.file.as_deref(), Some(id));
            assert_eq!(v.session().key(), m);
            match &v.pane {
                Pane::Code(code) => {
                    assert_eq!(code.read(cx).paths, v.snap().file(id).unwrap().paths())
                }
                Pane::Binary => (),
                _ => panic!("wrong file view"),
            }
        });
        elapsed
    }
    fn confirm(&self) {
        self.act(|v, w, cx| v.confirm(w, cx));
        self.draw();
        self.read(|v, _| {
            assert!(v.save_error.is_empty());
            assert_eq!(v.session().mode, Mode::Modules);
            assert!(matches!(v.pane, Pane::Overview));
        });
    }
    #[cfg(not(reader_test_frames))]
    fn module(&self, m: &str) -> f64 {
        let start = Instant::now();
        self.act(|v, _, cx| v.module(m, cx));
        self.draw();
        let elapsed = ms(start);
        self.read(|v, _| {
            assert!(v.selection.file.is_none() && matches!(v.pane, Pane::Overview));
            assert_eq!(v.session().key(), m);
        });
        elapsed
    }
    fn code<T>(&self, f: impl FnOnce(&CodeView) -> T) -> T {
        self.read(|v, cx| {
            if let Pane::Code(code) = &v.pane {
                f(code.read(cx))
            } else {
                panic!("missing code view")
            }
        })
    }
    fn get(&self, path: &str) -> String {
        self.read(|v, _| {
            v.snap()
                .manifest
                .files
                .iter()
                .find(|f| f.path() == path)
                .unwrap()
                .id
                .clone()
        })
    }
    fn overview(&self) {
        self.read(|v, _| assert!(v.selection.file.is_none() && matches!(v.pane, Pane::Overview)));
    }
}
fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
pub fn run() {
    let scratch = std::env::temp_dir().join(format!(
        "reader-native-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::DirBuilder::new().mode(0o700).create(&scratch).unwrap();
    let root = std::env::var_os("READER_QA_STORE")
        .map(PathBuf::from)
        .unwrap_or_else(|| scratch.clone());
    let store = Store::new(root);
    Application::new().run(move |cx: &mut App| {
        gpui_component::init(cx);
        gpui_component::set_locale("zh-CN");
        cx.bind_keys([
            KeyBinding::new("cmd-f", crate::Find, None),
            KeyBinding::new("cmd-shift-f", crate::FindCode, None),
            KeyBinding::new("cmd-shift-p", crate::Palette, None),
            KeyBinding::new("cmd-b", crate::ToggleSidebar, None),
            KeyBinding::new("cmd-shift-enter", crate::ToggleZen, None),
        ]);
        let mut reader = None;
        let compact = cfg!(reader_test_frames) && std::env::var_os("READER_TEST_NARROW").is_some();
        let viewport = if compact {
            size(px(920.), px(600.))
        } else {
            size(px(1366.), px(768.))
        };
        let bounds = Bounds::centered(None, viewport, cx);
        let h = cx
            .open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |w, cx| {
                    let r = cx.new(|cx| Reader::new(store, false, w, cx));
                    reader = Some(r.clone());
                    cx.new(|cx| Root::new(r, w, cx))
                },
            )
            .unwrap()
            .into();
        cx.spawn(async move |cx| {
            let ui = Ui {
                h,
                r: reader.unwrap(),
                cx: cx.clone(),
            };
            ui.draw();
            println!("native viewport={:?}", ui.frame(|w, _| w.viewport_size()));
            #[cfg(reader_test_frames)]
            frames::exercise(&ui).await;
            #[cfg(not(reader_test_frames))]
            verify::exercise(&ui).await;
            ui.frame(|w, _| w.remove_window());
            drop(ui);
            cx.update(|cx| cx.quit()).unwrap();
            fs::remove_dir_all(&scratch).unwrap();
            println!("complete");
        })
        .detach();
    });
}
