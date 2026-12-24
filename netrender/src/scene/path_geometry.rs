use peniko::kurbo::{Affine, BezPath, Point};

use super::{PathOp, Transform};

pub(crate) fn build_bez_path(path: &crate::scene::ScenePath) -> BezPath {
    bez_path_of(&path.ops)
}

pub(crate) fn bez_path_of<'a>(ops: impl IntoIterator<Item = &'a PathOp>) -> BezPath {
    let mut bp = BezPath::new();
    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) => bp.move_to(Point::new(x as f64, y as f64)),
            PathOp::LineTo(x, y) => bp.line_to(Point::new(x as f64, y as f64)),
            PathOp::QuadTo(cx, cy, x, y) => bp.quad_to(
                Point::new(cx as f64, cy as f64),
                Point::new(x as f64, y as f64),
            ),
            PathOp::CubicTo(c1x, c1y, c2x, c2y, x, y) => bp.curve_to(
                Point::new(c1x as f64, c1y as f64),
                Point::new(c2x as f64, c2y as f64),
                Point::new(x as f64, y as f64),
            ),
            PathOp::Close => bp.close_path(),
        }
    }
    bp
}

pub(crate) fn transform_to_affine(t: &Transform) -> Affine {
    Affine::new([
        t.m[0] as f64,
        t.m[1] as f64,
        t.m[4] as f64,
        t.m[5] as f64,
        t.m[12] as f64,
        t.m[13] as f64,
    ])
}
