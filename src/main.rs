//! starts the app and opens the workspace window

mod gpu;
mod graph;
mod state;
mod ui;

use std::borrow::Cow;

use gpui::{
    App, AppContext, Application, AssetSource, Bounds, Result, SharedString, TitlebarOptions,
    WindowBounds, WindowOptions, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};

use state::Workspace;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/icons/", $name)).as_slice())),*]
    };
}

// gpui-component looks its icons up by this path, so ship our own set
const ICONS: &[(&str, &[u8])] = icons![
    "branch.svg",
    "center.svg",
    "chevron-down.svg",
    "circle-check.svg",
    "close.svg",
    "code.svg",
    "ellipsis.svg",
    "eye.svg",
    "file.svg",
    "folder-open.svg",
    "grip.svg",
    "minus.svg",
    "palette.svg",
    "pencil.svg",
    "play.svg",
    "plus-zoom.svg",
    "plus.svg",
    "save.svg",
    "triangle-alert.svg",
    "workflow.svg",
];

struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.rsplit('/').next().unwrap_or(path);
        Ok(ICONS
            .iter()
            .find(|(icon, _)| *icon == name)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .map(|(name, _)| format!("icons/{name}").into())
            .collect())
    }
}

fn main() {
    Application::new().with_assets(Icons).run(|cx: &mut App| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Rasterloom".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.0), px(420.0))),
            ..Default::default()
        };

        cx.open_window(options, |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(window, cx));
            let on_close = workspace.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                on_close
                    .update(cx, |workspace, cx| workspace.can_close(window, cx))
                    .unwrap_or(true)
            });
            cx.new(|cx| Root::new(workspace, window, cx))
        })
        .expect("failed to open the Rasterloom window");
        cx.activate(true);
    });
}
