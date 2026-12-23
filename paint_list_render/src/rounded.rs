use std::borrow::Borrow;

use netrender::ScenePath;

use super::*;

/// How far a cubic's control points sit along each side of a quarter circle.
const QUARTER_CIRCLE: f32 = 0.552_284_8;

/// One filled shape for a rounded clip around nothing but a rectangle of the same size, which
/// is how a rounded box's background arrives. A shape costs far less than a clip layer.
pub(crate) fn rounded_fill<C: Borrow<PaintCmd>>(
    clip: &ple::ClipSpec,
    after: &[C],
    transform_id: u32,
) -> Option<SceneShape> {
    let ple::ClipKind::RoundedRect {
        rect,
        radius,
        clip_out: false,
    } = &clip.kind
    else {
        return None;
    };
    let [fill, end, ..] = after else {
        return None;
    };
    let (PaintCmd::DrawRect(fill), PaintCmd::PopClip) = (fill.borrow(), end.borrow()) else {
        return None;
    };
    let bounds = rect_corners(rect);
    if rect_corners(&fill.placement.bounds) != bounds {
        return None;
    }
    let radii = [
        radius.top_left.width,
        radius.top_right.width,
        radius.bottom_right.width,
        radius.bottom_left.width,
    ];
    Some(SceneShape {
        path: rounded_path(bounds, radii),
        fill_color: Some(color_to_array(&fill.color)),
        stroke: None,
        transform_id,
        clip_rect: NO_CLIP,
        clip_corner_radii: SHARP_CLIP,
    })
}

fn rounded_path((x0, y0, x1, y1): (f32, f32, f32, f32), radii: [f32; 4]) -> ScenePath {
    let largest = ((x1 - x0).abs().min((y1 - y0).abs())) * 0.5;
    let [top_left, top_right, bottom_right, bottom_left] =
        radii.map(|radius| radius.abs().min(largest));
    let mut path = ScenePath::with_capacity(10);
    let mut corner = |radius: f32, from: [f32; 2], at: [f32; 2], to: [f32; 2]| {
        if path.ops.is_empty() {
            path.move_to(from[0], from[1]);
        } else {
            path.line_to(from[0], from[1]);
        }
        if radius > 0.0 {
            let toward = |end: [f32; 2]| {
                [
                    end[0] + (at[0] - end[0]) * QUARTER_CIRCLE,
                    end[1] + (at[1] - end[1]) * QUARTER_CIRCLE,
                ]
            };
            let ([ax, ay], [bx, by]) = (toward(from), toward(to));
            path.cubic_to(ax, ay, bx, by, to[0], to[1]);
        }
    };
    corner(top_left, [x0, y0 + top_left], [x0, y0], [x0 + top_left, y0]);
    corner(
        top_right,
        [x1 - top_right, y0],
        [x1, y0],
        [x1, y0 + top_right],
    );
    corner(
        bottom_right,
        [x1, y1 - bottom_right],
        [x1, y1],
        [x1 - bottom_right, y1],
    );
    corner(
        bottom_left,
        [x0 + bottom_left, y1],
        [x0, y1],
        [x0, y1 - bottom_left],
    );
    path.close();
    path
}
