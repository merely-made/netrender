// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

use crate::scene::{path_geometry::build_bez_path, PathOp, SceneClip, ScenePath, Transform};
use peniko::kurbo::{flatten, PathEl, Rect, RoundedRect, RoundedRectRadii, Shape};

pub(super) fn project(clip: &SceneClip, t: &Transform, viewport: [f32; 4]) -> SceneClip {
    let path = match clip {
        SceneClip::None => return SceneClip::None,
        SceneClip::Path(p) => build_bez_path(p),
        SceneClip::Rect { rect, radii } => {
            let [x, y, r, b] = rect.map(f64::from);
            let [a, c, d, e] = radii.map(f64::from);
            RoundedRect::from_rect(Rect::new(x, y, r, b), RoundedRectRadii::new(a, c, d, e))
                .to_path(0.05)
        }
    };
    // A projected cubic is rational. Flatten each subpath before clipping
    // and keep the original winding (including holes).
    let mut projected = ScenePath::new();
    let mut finish = |points: &mut Vec<[f32; 2]>| {
        let polygon = t.plane().project_polygon(points, viewport);
        points.clear();
        if polygon.len() < 3 {
            return;
        }
        projected
            .ops
            .push(PathOp::MoveTo(polygon[0][0], polygon[0][1]));
        for &[x, y] in &polygon[1..] {
            projected.ops.push(PathOp::LineTo(x, y));
        }
        projected.ops.push(PathOp::Close);
    };
    let mut points = Vec::new();
    flatten(path.iter(), 0.05, |el| match el {
        PathEl::MoveTo(p) => {
            finish(&mut points);
            points.push([p.x as f32, p.y as f32]);
        }
        PathEl::LineTo(p) => points.push([p.x as f32, p.y as f32]),
        PathEl::ClosePath => finish(&mut points),
        _ => unreachable!("flattened segment"),
    });
    finish(&mut points);
    if projected.ops.is_empty() {
        SceneClip::Rect {
            rect: [0.; 4],
            radii: [0.; 4],
        }
    } else {
        SceneClip::Path(projected)
    }
}
