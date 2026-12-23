use super::*;
use crate::scene::SceneOp;

/// Every op that could draw inside the viewport, in painter's order.
///
/// Glyph runs always stay, because measuring one costs more than drawing it.
pub(crate) fn ops_in_view(scene: &Scene) -> Vec<&SceneOp> {
    let view = [
        0.0,
        0.0,
        scene.viewport_width as f32,
        scene.viewport_height as f32,
    ];
    let meets =
        |aabb: [f32; 4]| aabb.iter().any(|edge| !edge.is_finite()) || aabb_intersects(aabb, view);
    scene
        .ops
        .iter()
        .filter(|op| match op {
            SceneOp::Rect(rect) => meets(world_aabb_rect(rect, scene)),
            SceneOp::Image(image) => meets(world_aabb_image(image, scene)),
            SceneOp::Pattern(p) => meets(world_aabb(p.extent, p.transform_id, scene)),
            SceneOp::Gradient(gradient) => meets(world_aabb_gradient(gradient, scene)),
            SceneOp::Stroke(stroke) => meets(world_aabb_stroke(stroke, scene)),
            SceneOp::Shape(shape) => world_aabb_shape(shape, scene).is_some_and(meets),
            SceneOp::BoxShadow(shadow) => shadow
                .clip
                .local_aabb()
                .is_some_and(|bounds| meets(world_aabb(bounds, shadow.transform_id, scene))),
            SceneOp::GlyphRun(run) => !run.glyphs.is_empty(),
            SceneOp::PushLayer(_) | SceneOp::PopLayer | SceneOp::Fragment(_) => true,
        })
        .collect()
}
