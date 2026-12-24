//! starts the app and opens the workspace window

mod gpu;
mod graph;
mod state;
mod ui;

use std::{borrow::Cow, cell::RefCell, rc::Rc};

use gpui::{
    AnyWindowHandle, App, AppContext, Application, AssetSource, Bounds, KeyBinding, Menu, MenuItem,
    Result, SharedString, TitlebarOptions, WeakEntity, WindowBounds, WindowOptions, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};

use state::Workspace;
use ui::{BINDING_CONTEXT, Redo, Undo};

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

/// The window and workspace Quit consults before quitting.
type OpenWorkspace = Rc<RefCell<Option<(AnyWindowHandle, WeakEntity<Workspace>)>>>;

/// Quits Rasterloom.
#[derive(Clone, Debug, Default, PartialEq, Eq, gpui::Action)]
#[action(namespace = rasterloom)]
pub(crate) struct Quit;

// bundled so the UI reads the same on every machine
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
            eprintln!("Rasterloom could not load its bundled fonts: {error}");
        }
        // filled in below, so Quit can ask about unsaved work first
        let open: OpenWorkspace = Rc::default();
        let quitting = Rc::clone(&open);
        cx.on_action(move |_: &Quit, cx: &mut App| {
            let Some((window, workspace)) = quitting.borrow().clone() else {
                cx.quit();
                return;
            };
            // gpui holds the window while dispatching, so wait it out
            cx.defer(move |cx| {
                let close = window
                    .update(cx, |_, window, cx| {
                        workspace
                            .update(cx, |workspace, cx| workspace.can_close(window, cx))
                            .unwrap_or(true)
                    })
                    // no window, no draft to protect
                    .unwrap_or(true);
                if close {
                    cx.quit();
                }
            });
        });
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            // not inside a text field, where gpui-component already undoes
            // typing and ⌘Z should go on doing that
            KeyBinding::new("cmd-z", Undo, Some(BINDING_CONTEXT)),
            KeyBinding::new("cmd-shift-z", Redo, Some(BINDING_CONTEXT)),
            KeyBinding::new("ctrl-z", Undo, Some(BINDING_CONTEXT)),
            KeyBinding::new("ctrl-y", Redo, Some(BINDING_CONTEXT)),
        ]);
        cx.set_menus(vec![Menu {
            name: "Rasterloom".into(),
            items: vec![MenuItem::action("Quit Rasterloom", Quit)],
        }]);
        // gpui keeps running without windows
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

        let opened: Rc<RefCell<Option<WeakEntity<Workspace>>>> = Rc::default();
        let captured = Rc::clone(&opened);
        let handle = cx
            .open_window(options, |window, cx| {
                let workspace = cx.new(|cx| Workspace::new(window, cx));
                let on_close = workspace.downgrade();
                captured.replace(Some(workspace.downgrade()));
                window.on_window_should_close(cx, move |window, cx| {
                    on_close
                        .update(cx, |workspace, cx| workspace.can_close(window, cx))
                        .unwrap_or(true)
                });
                cx.new(|cx| Root::new(workspace, window, cx))
            })
            .expect("failed to open the Rasterloom window");
        if let Some(workspace) = opened.take() {
            open.replace(Some((handle.into(), workspace)));
        }
        cx.activate(true);
    });
}
