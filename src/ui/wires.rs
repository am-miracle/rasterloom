//! paints the canvas backdrop and the wire between two node ports

use gpui::{Background, Bounds, Pixels, Point, Window, point, px, rgb, size};

use super::{ACCENT, GRID};

const GRID_STEP: f32 = 22.0;
const DOT: f32 = 2.0;

pub(super) fn paint_grid(bounds: Bounds<Pixels>, zoom: f32, window: &mut Window) {
    let dot: Background = rgb(GRID).into();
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

fn cubic(curve: [Point<f32>; 4], t: f32) -> Point<f32> {
    let inverse = 1.0 - t;
    let weights = [
        inverse.powi(3),
        3.0 * inverse.powi(2) * t,
        3.0 * inverse * t * t,
        t.powi(3),
    ];
    point(
        weights
            .iter()
            .zip(curve)
            .map(|(weight, at)| weight * at.x)
            .sum(),
        weights
            .iter()
            .zip(curve)
            .map(|(weight, at)| weight * at.y)
            .sum(),
    )
}

// paths fill rather than stroke, so the wire is stamped along the curve instead
pub(super) fn paint_wire(
    origin: Point<Pixels>,
    start: Point<f32>,
    end: Point<f32>,
    zoom: f32,
    window: &mut Window,
) {
    const REACH_RANGE: [f32; 2] = [36.0, 160.0];
    const SPACING: f32 = 0.4;

    let thickness = (1.8 * zoom).max(1.2);
    // horizontal tangents at both ends, so the wire leaves and meets each dot flat
    let reach = ((end.x - start.x).abs() * 0.6).clamp(REACH_RANGE[0], REACH_RANGE[1]) * zoom;
    let curve = [
        start,
        point(start.x + reach, start.y),
        point(end.x - reach, end.y),
        end,
    ];

    // the control polygon bounds the arc, so sampling against it never leaves gaps
    let span: f32 = curve
        .windows(2)
        .map(|leg| (leg[1].x - leg[0].x).hypot(leg[1].y - leg[0].y))
        .sum();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a wire spans at most a few thousand canvas pixels"
    )]
    let steps = (span / (thickness * SPACING)).clamp(2.0, 4096.0) as u32;

    let ink: Background = rgb(ACCENT).into();
    let half = thickness / 2.0;
    for step in 0..=steps {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "the step count is bounded well inside f32's exact integer range"
        )]
        let t = step as f32 / steps as f32;
        let at = cubic(curve, t);
        window.paint_quad(gpui::fill(
            Bounds::new(
                origin + point(px(at.x - half), px(at.y - half)),
                size(px(thickness), px(thickness)),
            ),
            ink,
        ));
    }
}
