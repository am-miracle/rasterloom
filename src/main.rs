//! starts the app and opens the workspace window

mod gpu;
mod graph;
mod state;
mod ui;

use std::borrow::Cow;

use gpui::{
    App, AppContext, Application, AssetSource, Bounds, KeyBinding, Menu, MenuItem, Result,
    SharedString, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};

use state::Workspace;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/icons/", $name)).as_slice())),*]
    };
}

// Zed's icon set (Lucide, ISC — see assets/icons/LICENSES), tuned for gpui's svg element
const ICONS: &[(&str, &[u8])] = icons![
    "blocks.svg",
    "check.svg",
    "chevron_down.svg",
    "close.svg",
    "code.svg",
    "crosshair.svg",
    "dash.svg",
    "download.svg",
    "ellipsis.svg",
    "eye.svg",
    "file.svg",
    "file_code.svg",
    "git_branch.svg",
    "git_graph.svg",
    "pencil.svg",
    "play_outlined.svg",
    "plus.svg",
    "warning.svg",
];

/// Quits Rasterloom, from the application menu, the File menu or ⌘Q.
#[derive(Clone, Debug, Default, PartialEq, Eq, gpui::Action)]
#[action(namespace = rasterloom)]
pub(crate) struct Quit;

// bundled so Rasterloom reads the same whatever fonts a machine happens to have
const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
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
        #[expect(
            clippy::print_stderr,
            reason = "the window is not open yet and the crate has no logger"
        )]
        if let Err(error) = cx
            .text_system()
            .add_fonts(FONTS.iter().map(|font| Cow::Borrowed(*font)).collect())
        {
            // the OS fallback still renders, so a missing face is not fatal
            eprintln!("Rasterloom could not load its bundled fonts: {error}");
        }
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "Rasterloom".into(),
            items: vec![MenuItem::action("Quit Rasterloom", Quit)],
        }]);
        // gpui keeps running without windows, so the last one closing ends the app
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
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
