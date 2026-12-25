use netrender::{NO_CLIP, SHARP_CLIP, Scene};
use paint_list_api as ple;

use crate::convert::*;
use crate::emit::{normalized_radii, rounded_contour};

/// Draws a shadow outside its box, or inside it when it is inset, as CSS asks for.
pub(crate) fn emit_shadow(scene: &mut Scene, shadow: &ple::ShadowItem, transform_id: u32) {
    use netrender::scene::SceneBoxShadow;

    let (x0, y0, x1, y1) = rect_corners(&shadow.box_bounds);
    let bounds = [x0, y0, x1, y1];
    let invert = shadow.clip_mode == ple::BoxShadowClipMode::Inset;
    let spread = if invert { -shadow.spread_radius } else { shadow.spread_radius };
    let dx = shadow.offset.x;
    let dy = shadow.offset.y;
    let cast = [
        x0 + dx - spread,
        y0 + dy - spread,
        x1 + dx + spread,
        y1 + dy + spread,
    ];
    let std_dev = shadow.blur_radius * 0.5;
    let color = color_to_array(&shadow.color);
    if x0 >= x1 || y0 >= y1 || std_dev < 0.0 || color[3] == 0.0
        || !bounds.into_iter().chain(cast).chain([std_dev]).all(f32::is_finite)
    {
        return;
    }

    let radii = &shadow.border_radius;
    let axes = |size: ple::LayoutSize| [size.width, size.height];
    let radii = normalized_radii(
        [axes(radii.top_left), axes(radii.top_right), axes(radii.bottom_right), axes(radii.bottom_left)],
        x1 - x0,
        y1 - y0,
    );
    let [left, top, right, bottom] = cast;
    let is_empty = left >= right || top >= bottom;
    if std_dev == 0.0 {
        let cast_radii = radii.map(|corner| corner.map(|radius| spread_radius(radius, spread)));
        let cast = (!is_empty)
            .then(|| (cast, normalized_radii(cast_radii, right - left, bottom - top)));
        emit_sharp_shadow(scene, (bounds, radii), cast, invert, color, transform_id);
        return;
    }

    let mut clip = netrender::ScenePath::new();
    if invert {
        rounded_contour(&mut clip, bounds, radii, true);
    } else {
        let margin = std_dev * 3.0;
        let halo = [x0.min(left - margin), y0.min(top - margin), x1.max(right + margin), y1.max(bottom + margin)];
        rounded_contour(&mut clip, halo, [[0.0; 2]; 4], true);
        rounded_contour(&mut clip, bounds, radii, false);
    }
    if is_empty {
        if invert {
            push_filled(scene, clip, color, transform_id);
        }
        return;
    }

    let radius = radii.into_iter().flatten().fold(f32::INFINITY, f32::min);
    let radius = if radius > 0.0 { (radius + spread).max(0.0) } else { 0.0 };
    scene.ops.push(netrender::SceneOp::BoxShadow(SceneBoxShadow {
        clip,
        blur_rect: cast,
        color,
        radius: radius.min((right - left).min(bottom - top) * 0.5),
        std_dev,
        invert,
        transform_id,
    }));
}

/// CSS keeps a small corner sharp when a larger spread moves it outwards.
fn spread_radius(radius: f32, spread: f32) -> f32 {
    if radius < spread {
        radius + spread * (1.0 + (radius / spread - 1.0).powi(3))
    } else {
        (radius + spread).max(0.0)
    }
}

type RoundedBox = ([f32; 4], [[f32; 2]; 4]);

/// A shadow without a blur: what it casts minus the box, or the box minus the hole it leaves.
fn emit_sharp_shadow(
    scene: &mut Scene,
    of: RoundedBox,
    cast: Option<RoundedBox>,
    invert: bool,
    color: [f32; 4],
    transform_id: u32,
) {
    let (whole, hole) = match (cast, invert) {
        (Some(cast), false) => (cast, Some(of)),
        (None, false) => return,
        (cast, true) => (of, cast),
    };
    let is_square = |(_, radii): &RoundedBox| radii.iter().flatten().all(|radius| *radius == 0.0);
    let [x0, y0, x1, y1] = whole.0;
    let Some(hole) = hole else {
        let mut path = netrender::ScenePath::new();
        rounded_contour(&mut path, whole.0, whole.1, true);
        push_filled(scene, path, color, transform_id);
        return;
    };
    if is_square(&whole) && is_square(&hole) {
        let [hx0, hy0, hx1, hy1] = hole.0;
        let (hx0, hx1) = (hx0.clamp(x0, x1), hx1.clamp(x0, x1));
        let (hy0, hy1) = (hy0.clamp(y0, y1), hy1.clamp(y0, y1));
        let strips = if hx0 >= hx1 || hy0 >= hy1 {
            vec![[x0, y0, x1, y1]]
        } else {
            vec![
                [x0, y0, x1, hy0],
                [x0, hy1, x1, y1],
                [x0, hy0, hx0, hy1],
                [hx1, hy0, x1, hy1],
            ]
        };
        for [x0, y0, x1, y1] in strips {
            if x1 > x0 && y1 > y0 {
                scene.push_rect_transformed(x0, y0, x1, y1, color, transform_id);
            }
        }
        return;
    }

    let [left, top, right, bottom] = hole.0;
    let (before, after) = ([left - x0, top - y0], [x1 - right, y1 - bottom]);
    let is_within = before.into_iter().chain(after).all(|gap| gap >= 0.0);
    let is_centred = before == after && before[0] == before[1];
    let mut path = netrender::ScenePath::new();
    if is_within && (is_centred || is_square(&whole)) {
        rounded_contour(&mut path, whole.0, whole.1, true);
        rounded_contour(&mut path, hole.0, hole.1, false);
        push_filled(scene, path, color, transform_id);
        return;
    }
    // The hole reaches past the edge, so the two contours can't cancel out in one path.
    rounded_contour(&mut path, whole.0, whole.1, true);
    let around = [
        x0.min(left) - 1.0,
        y0.min(top) - 1.0,
        x1.max(right) + 1.0,
        y1.max(bottom) + 1.0,
    ];
    let mut outside = netrender::ScenePath::new();
    rounded_contour(&mut outside, around, [[0.0; 2]; 4], true);
    rounded_contour(&mut outside, hole.0, hole.1, false);
    let mut layer = netrender::SceneLayer::clip(netrender::SceneClip::Path(outside));
    layer.transform_id = transform_id;
    scene.push_layer(layer);
    push_filled(scene, path, color, transform_id);
    scene.pop_layer();
}

fn push_filled(
    scene: &mut Scene,
    path: netrender::ScenePath,
    color: [f32; 4],
    transform_id: u32,
) {
    scene.push_shape(netrender::SceneShape {
        path,
        fill_color: Some(color),
        stroke: None,
        transform_id,
        clip_rect: NO_CLIP,
        clip_corner_radii: SHARP_CLIP,
    });
}
