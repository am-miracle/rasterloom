//! paints the canvas backdrop and the wire between two node ports

use gpui::{Background, Bounds, Pixels, Point, Window, point, px, rgb, size};

use crate::graph::Position;

use super::{
    ACCENT,
    canvas::{NODE_WIDTH, PORT_ROW},
};

const GRID_STEP: f32 = 22.0;
const DOT: f32 = 2.0;

pub(super) fn paint_grid(bounds: Bounds<Pixels>, zoom: f32, window: &mut Window) {
    let dot: Background = rgb(0x22_2b36).into();
    let step = GRID_STEP * zoom;
    let mut y = step;
    while y < f32::from(bounds.size.height) {
        let mut x = step;
        while x < f32::from(bounds.size.width) {
            window.paint_quad(gpui::fill(
                Bounds::new(bounds.origin + point(px(x), px(y)), size(px(DOT), px(DOT))),
                dot,
            ));
            x += step;
        }
        y += step;
    }
}

// paths fill rather than stroke, so the wire is stamped along the curve instead
pub(super) fn paint_wire(
    origin: Point<Pixels>,
    from: Position,
    to: Position,
    zoom: f32,
    window: &mut Window,
) {
    const STEPS: u16 = 160;
    const THICKNESS: f32 = 1.6;

    let start = point(
        (from[0] + NODE_WIDTH) * zoom + 8.0,
        from[1] * zoom + PORT_ROW * zoom,
    );
    let end = point(to[0] * zoom - 8.0, to[1] * zoom + PORT_ROW * zoom);
    let reach = ((end.x - start.x).abs() * 0.5).max(48.0);
    let control = [point(start.x + reach, start.y), point(end.x - reach, end.y)];
    let ink: Background = rgb(ACCENT).into();

    for step in 0..=STEPS {
        let t = f32::from(step) / f32::from(STEPS);
        let inverse = 1.0 - t;
        let x = inverse.powi(3) * start.x
            + 3.0 * inverse.powi(2) * t * control[0].x
            + 3.0 * inverse * t * t * control[1].x
            + t.powi(3) * end.x;
        let y = inverse.powi(3) * start.y
            + 3.0 * inverse.powi(2) * t * control[0].y
            + 3.0 * inverse * t * t * control[1].y
            + t.powi(3) * end.y;
        window.paint_quad(gpui::fill(
            Bounds::new(
                origin + point(px(x - THICKNESS / 2.0), px(y - THICKNESS / 2.0)),
                size(px(THICKNESS), px(THICKNESS)),
            ),
            ink,
        ));
    }
}
