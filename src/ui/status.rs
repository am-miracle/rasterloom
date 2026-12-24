//! reports render timing, shader state and the gpu behind the preview

use gpui::{Context, Div, div, prelude::*, px, rgb};

use super::{BORDER, CHROME, ERROR, MONO_FONT, MUTED, OK, SMALL_SIZE, Workspace};

// the checkout this graph is being edited in, read once at startup
pub(super) fn checkout_branch() -> Option<String> {
    let head = std::fs::read_to_string(".git/HEAD").ok()?;
    let name = head.trim().strip_prefix("ref: refs/heads/")?;
    Some(name.to_owned())
}

impl Workspace {
    pub(super) fn status_bar(&self, _: &mut Context<'_, Self>) -> Div {
        let (health, health_color, glyph) = match (&self.diagnostic, self.project.output_node()) {
            (Some(_), _) => ("WGSL error", ERROR, "warning"),
            (None, Some(_)) => ("WGSL OK", OK, "check"),
            (None, None) => ("No output", MUTED, "check"),
        };
        let timing = match self.frame_rate {
            Some((fps, ms)) => format!("{fps:.0} FPS · {ms:.1} ms"),
            None => "idle".into(),
        };
        let gpu = self
            .renderer
            .adapter()
            .unwrap_or("GPU starting…")
            .to_owned();
        // the shader nodes plus the single output node
        let nodes = self.project.shaders().count() + 1;
        let file = self.path.as_deref().map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        // a preset arrives named but with no path of its own
        let document = match (self.project.name(), file) {
            (Some(name), Some(file)) => format!("{name} · {file}"),
            (Some(name), None) => name.to_owned(),
            (None, Some(file)) => file,
            (None, None) => "Untitled".to_owned(),
        };

        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_3()
            .px_4()
            .py_2()
            .overflow_hidden()
            .bg(rgb(CHROME))
            .border_t_1()
            .border_color(rgb(BORDER))
            .font_family(MONO_FONT)
            .text_size(px(SMALL_SIZE))
            .text_color(rgb(MUTED))
            .child(format!("Rasterloom v{}", env!("CARGO_PKG_VERSION")))
            .child(dot())
            .child(document)
            .child(dot())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(super::icon("git_branch", MUTED))
                    .child(self.branch.clone().unwrap_or_else(|| "detached".into())),
            )
            .child(dot())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(super::icon("git_graph", MUTED))
                    .child(format!(
                        "Graph · {} node{}",
                        nodes,
                        if nodes == 1 { "" } else { "s" }
                    )),
            )
            .child(div().flex_1())
            .child(timing)
            .child(dot())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_color(rgb(health_color))
                    .child(super::icon(glyph, health_color))
                    .child(health),
            )
            .child(dot())
            .child(div().truncate().min_w_0().child(gpu))
            // nothing has been read back yet, so there is no size to report
            .children((self.readback_bytes > 0).then(dot))
            .children((self.readback_bytes > 0).then(|| {
                format!(
                    "{}×{} · {} KB readback",
                    self.preview_size.0,
                    self.preview_size.1,
                    self.readback_bytes / 1024
                )
            }))
    }
}

fn dot() -> Div {
    div().text_color(rgb(BORDER)).child("·")
}
