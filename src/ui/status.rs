//! reports render timing, shader state and the gpu behind the preview

use gpui::{Context, Div, div, prelude::*, rgb};

use crate::gpu::{PREVIEW_SIZE, READBACK_BYTES};

use super::{BORDER, ERROR, MUTED, OK, PANEL, Workspace};

impl Workspace {
    pub(super) fn status_bar(&self, _: &mut Context<'_, Self>) -> Div {
        let (health, health_color, glyph) = match (&self.diagnostic, self.project.output()) {
            (Some(_), _) => ("WGSL error", ERROR, "triangle-alert"),
            (None, Some(_)) => ("WGSL OK", OK, "circle-check"),
            (None, None) => ("No output", MUTED, "circle-check"),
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
        let document = self.path.as_deref().map_or_else(
            || "Untitled".to_owned(),
            |path| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            },
        );

        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_3()
            .px_4()
            .py_2()
            .overflow_hidden()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER))
            .text_xs()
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
                    .child(super::icon("branch", MUTED))
                    .child(self.branch.clone().unwrap_or_else(|| "detached".into())),
            )
            .child(dot())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(super::icon("workflow", MUTED))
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
            .child(dot())
            .child(format!(
                "{}×{} · {} KB readback",
                PREVIEW_SIZE.0,
                PREVIEW_SIZE.1,
                READBACK_BYTES / 1024
            ))
    }
}

fn dot() -> Div {
    div().text_color(rgb(BORDER)).child("·")
}
