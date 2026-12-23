//! paints the canvas backdrop and the wire between two node ports

use gpui::{Background, Bounds, Pixels, Point, Window, point, px, rgb, size};

use super::{ACCENT, GRID};

const GRID_STEP: f32 = 22.0;
const DOT: f32 = 2.0;

/// Where the first dot sits inside a visible span beginning `from` pixels into
/// the canvas, and how many of them the span holds.
///
/// Both are measured from the start of the span rather than from the graph
/// origin: the count bounds the loop, and the small coordinates keep the dots
/// on their lattice however far the graph has been scrolled. Stepping a
/// coordinate taken from the origin instead would, once it is large enough,
/// leave it unchanged by a step while the loop condition still held.
fn dots(from: f32, span: f32, step: f32) -> (f32, u32) {
    if !step.is_normal() || !from.is_finite() || !span.is_finite() || span <= 0.0 {
        return (0.0, 0);
    }
    let first = (step - from.rem_euclid(step)).rem_euclid(step);
    if first >= span {
        return (first, 0);
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a span is a viewport's worth of pixels, so the count is small"
    )]
    let count = ((span - first) / step).floor() as u32 + 1;
    (first, count)
}

pub(super) fn paint_grid(bounds: Bounds<Pixels>, zoom: f32, window: &mut Window) {
    let dot: Background = rgb(GRID).into();
    let step = GRID_STEP * zoom;
    // the canvas is as large as the graph reaches, so only the scrolled-to part
    // of it is painted: the rest would be thousands of quads nobody can see
    let visible = bounds.intersect(&window.content_mask().bounds);
    let left = f32::from(visible.origin.x - bounds.origin.x).max(0.0);
    let top = f32::from(visible.origin.y - bounds.origin.y).max(0.0);
    let right = f32::from(visible.right() - bounds.origin.x).min(f32::from(bounds.size.width));
    let bottom = f32::from(visible.bottom() - bounds.origin.y).min(f32::from(bounds.size.height));
    let anchor = bounds.origin + point(px(left), px(top));

    let (first_x, columns) = dots(left, right - left, step);
    let (first_y, rows) = dots(top, bottom - top, step);
    let mut y = first_y;
    for _ in 0..rows {
        let mut x = first_x;
        for _ in 0..columns {
            window.paint_quad(gpui::fill(
                Bounds::new(anchor + point(px(x), px(y)), size(px(DOT), px(DOT))),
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
    // horizontal tangents, so the wire meets each dot flat
    let reach = ((end.x - start.x).abs() * 0.6).clamp(REACH_RANGE[0], REACH_RANGE[1]) * zoom;
    let curve = [
        start,
        point(start.x + reach, start.y),
        point(end.x - reach, end.y),
        end,
    ];

    // the control polygon bounds the arc, so stamps never gap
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

#[cfg(test)]
mod tests {
    use super::*;

    // painting only the visible part must not shift the dots under the cards
    #[test]
    fn a_scrolled_grid_keeps_the_lattice_it_was_laid_out_on() {
        for zoom in [0.5, 1.0, 2.0] {
            let step = GRID_STEP * zoom;
            for from in [0.0, 1.0, step - 0.1, step, step * 3.5, step * 40.0] {
                let (first, count) = dots(from, 640.0, step);
                assert!(
                    first < step,
                    "{from} at {zoom}: {first} is a step or more in"
                );
                let lattice = (from + first) / step;
                assert!(
                    (lattice - lattice.round()).abs() < 1.0e-3,
                    "{from}: off grid"
                );
                assert!(count > 0 && f32::from(u16::try_from(count).unwrap()) < 640.0 / step + 2.0);
            }
        }
    }

    // a coordinate taken from the graph origin used to be stepped directly,
    // which stops advancing once it is large enough
    #[test]
    fn a_span_far_from_the_origin_still_counts_its_dots() {
        let step = GRID_STEP;
        for from in [1.0e6, 1.0e9, f32::MAX / 2.0] {
            let (first, count) = dots(from, 640.0, step);
            assert!(first.is_finite() && first < step, "{from}: {first}");
            assert!(count > 0 && count < 40, "{from}: {count}");
        }
        // and a span with nothing to paint in it asks for no dots at all
        assert_eq!(dots(0.0, 0.0, step).1, 0);
        assert_eq!(dots(0.0, -10.0, step).1, 0);
        assert_eq!(dots(f32::NAN, 640.0, step).1, 0);
        assert_eq!(dots(0.0, f32::NAN, step).1, 0);
        assert_eq!(dots(0.0, 640.0, 0.0).1, 0);
    }
}
