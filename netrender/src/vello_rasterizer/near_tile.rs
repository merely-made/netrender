use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::SQRT_2;
use std::ops::Range;
use std::rc::Rc;

use peniko::kurbo::{Affine, BezPath, Join, Rect, Stroke};

use crate::scene::path_geometry::{bez_path_of, build_bez_path};
use crate::scene::{PathOp, ScenePath, points_aabb};
use crate::tile_cache::aabb_intersects;

const MARGIN_PIXELS: f64 = 2.0;
const ROUNDING: f64 = 1e-6;
const REMEMBERED_FROM: usize = 64;
const EVERYWHERE: [f32; 4] = [
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
    f32::INFINITY,
    f32::INFINITY,
];

type Contour = ([f32; 4], Range<usize>);

#[derive(Default)]
pub(super) struct Contours(RefCell<HashMap<*const PathOp, Rc<[Contour]>>>);

impl Contours {
    fn of(&self, ops: &[PathOp]) -> Rc<[Contour]> {
        if ops.len() < REMEMBERED_FROM {
            return find_contours(ops);
        }
        let mut known = self.0.borrow_mut();
        let contours = known
            .entry(ops.as_ptr())
            .or_insert_with(|| find_contours(ops));
        Rc::clone(contours)
    }
}

pub(super) fn path_near_tile(
    path: &ScenePath,
    contours: &Contours,
    stroke: Option<&Stroke>,
    to_world: Affine,
    tile: Option<([f32; 4], f32)>,
) -> BezPath {
    let Some(area) = tile.and_then(|tile| paints_from(stroke, to_world, tile)) else {
        return build_bez_path(path);
    };
    bez_path_of(
        contours
            .of(&path.ops)
            .iter()
            .filter(|(bounds, _)| aabb_intersects(*bounds, area))
            .map(|(_, ops)| &path.ops[ops.clone()])
            .filter(|contour| !passes_by(contour, area))
            .flatten(),
    )
}

fn find_contours(ops: &[PathOp]) -> Rc<[Contour]> {
    let mut end = 0;
    ops.chunk_by(|_, next| !matches!(next, PathOp::MoveTo(..)))
        .filter_map(|contour| {
            let start = end;
            end += contour.len();
            let bounds = points_aabb(contour)?;
            let finite = bounds.iter().all(|side| side.is_finite());
            Some((if finite { bounds } else { EVERYWHERE }, start..end))
        })
        .collect()
}

fn paints_from(
    stroke: Option<&Stroke>,
    to_world: Affine,
    (tile, scale): ([f32; 4], f32),
) -> Option<[f32; 4]> {
    let reach = match stroke {
        Some(stroke) if stroke.join == Join::Miter => {
            stroke.width * 0.5 * stroke.miter_limit.max(SQRT_2)
        }
        Some(stroke) => stroke.width * 0.5 * SQRT_2,
        None => 0.0,
    };
    let to_local = to_world.inverse();
    let tile = Rect::new(
        tile[0] as f64,
        tile[1] as f64,
        tile[2] as f64,
        tile[3] as f64,
    );
    let local = to_local.transform_rect_bbox(tile);
    let x = local.x0.abs().max(local.x1.abs());
    let y = local.y0.abs().max(local.y1.abs());
    let [a, b, c, d, e, f] = to_world.as_coeffs();
    let largest = (a.abs() * x + c.abs() * y + e.abs()).max(b.abs() * x + d.abs() * y + f.abs());
    let margin = MARGIN_PIXELS / scale as f64 + largest * ROUNDING;
    let near = to_local
        .transform_rect_bbox(tile.inflate(margin, margin))
        .inflate(reach, reach);
    let area = [
        near.x0 as f32,
        near.y0 as f32,
        near.x1 as f32,
        near.y1 as f32,
    ];
    (scale > 0.0 && area.iter().all(|side| side.is_finite())).then_some(area)
}

fn passes_by(contour: &[PathOp], area: [f32; 4]) -> bool {
    let [PathOp::MoveTo(x0, y0), PathOp::LineTo(x1, y1)] = *contour else {
        return false;
    };
    let along = (x1 - x0, y1 - y0);
    let middle = ((area[0] + area[2]) * 0.5, (area[1] + area[3]) * 0.5);
    let half = ((area[2] - area[0]) * 0.5, (area[3] - area[1]) * 0.5);
    let aside = along.0 * (middle.1 - y0) - along.1 * (middle.0 - x0);
    aside.abs() > half.0 * along.1.abs() + half.1 * along.0.abs()
}
