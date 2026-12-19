#![forbid(unsafe_code)]
mod app;
use gpui::{prelude::*, *};
use gpui_component::Root;
use prouse::storage::Store;
use std::path::PathBuf;

actions!(
    prouse,
    [
        Quit,
        Close,
        Choose,
        Find,
        FindCode,
        Palette,
        ToggleSidebar,
        ToggleZen
    ]
);

fn main() {
    #[cfg(feature = "qa")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--verify")) {
        app::checks::run();
        return;
    }
    let (sender, inbox) = async_channel::unbounded::<(PathBuf, bool)>();
    let mut has_cli_target = false;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Some(pos) = args
        .iter()
        .position(|a| a == "--workspace" || a == "--folder")
        && let Some(dir) = args.get(pos + 1)
    {
        has_cli_target = true;
        let _ = sender.try_send((PathBuf::from(dir), true));
    } else if let Some(arg) = args.iter().find(|a| !a.to_string_lossy().starts_with('-')) {
        has_cli_target = true;
        let _ = sender.try_send((PathBuf::from(arg), false));
    } else if let Some(dir) = prouse::workspace::from_cwd() {
        has_cli_target = true;
        let _ = sender.try_send((dir, false));
    }
    let application = Application::new();
    application.on_open_urls(move |urls| {
        for address in urls {
            // macOS document events only. Never resolve a remote URL.
            if let Ok(url) = url::Url::parse(&address)
                && url.scheme() == "file"
                && url.host().is_none()
                && let Ok(path) = url.to_file_path()
            {
                let _ = sender.try_send((path, false));
            }
        }
    });
    application.run(move |cx: &mut App| {
        gpui_component::init(cx);
        gpui_component::set_locale("zh-CN");
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-w", Close, None),
            KeyBinding::new("cmd-o", Choose, None),
            KeyBinding::new("cmd-f", Find, None),
            KeyBinding::new("cmd-shift-f", FindCode, None),
            KeyBinding::new("cmd-shift-p", Palette, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-shift-enter", ToggleZen, None),
        ]);
        cx.set_menus(vec![Menu {
            name: "ProUse".into(),
            items: vec![
                MenuItem::action("命令面板…", Palette),
                MenuItem::action("打开工作区或草案…", Choose),
                MenuItem::action("查找文件", Find),
                MenuItem::action("搜索代码", FindCode),
                MenuItem::action("收起 / 显示功能点", ToggleSidebar),
                MenuItem::action("切换禅模式", ToggleZen),
                MenuItem::separator(),
                MenuItem::action("关闭窗口", Close),
                MenuItem::action("退出 ProUse", Quit),
            ],
        }]);
        let display = cx
            .primary_display()
            .map(|d| d.bounds().size)
            .unwrap_or(size(px(1400.), px(900.)));
        let bounds = Bounds::centered(
            None,
            size(
                (display.width - px(48.)).min(px(1280.)),
                (display.height - px(102.)).min(px(820.)),
            ),
            cx,
        );
        let _handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(920.), px(600.))),
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title("ProUse");
                    let reader =
                        cx.new(|cx| app::Reader::new(Store::system(), !has_cli_target, window, cx));
                    let target = reader.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        target.update(cx, |v, cx| v.persist(cx)).unwrap_or(true)
                    });
                    let target = reader.downgrade();
                    cx.spawn(async move |cx| {
                        while let Ok((path, folder_only)) = inbox.recv().await {
                            let res = target.update(cx, |v, cx| {
                                if folder_only {
                                    v.open_folder(path, cx);
                                } else {
                                    v.import(path, cx);
                                }
                            });
                            if res.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    cx.new(|cx| Root::new(reader, window, cx))
                },
            )
            .expect("无法创建阅读窗口");
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
    });
}
