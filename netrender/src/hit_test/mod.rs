use peniko::kurbo::{Rect, RoundedRect, RoundedRectRadii, Shape};

use crate::scene::{Scene, SceneClip, SceneOp, SHARP_CLIP};
use crate::scene::path_geometry::build_bez_path;

mod geometry;
use geometry::{
    aabb_contains, glyph_run_per_glyph_hit, hittable_kind, op_contains_point, world_point_to_local,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitResult {
    pub op_index: usize,
    pub kind: HitOpKind,
    pub glyph_index: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitOpKind {
    Rect,
    Stroke,
    Gradient,
    Image,
    Pattern,
    Shape,
    GlyphRun,
}

pub fn hit_test(scene: &Scene, point: [f32; 2]) -> Vec<HitResult> {
    let visibility = precompute_clip_visibility(scene, point);
    let mut hits = Vec::new();
    for (idx, op) in scene.ops.iter().enumerate().rev() {
        if !visibility[idx] {
            continue;
        }
        if let Some(kind) = hittable_kind(op) {
            if op_contains_point(op, point, scene) {
                let glyph_index = match op {
                    SceneOp::GlyphRun(run) => glyph_run_per_glyph_hit(run, point, scene),
                    _ => None,
                };
                hits.push(HitResult {
                    op_index: idx,
                    kind,
                    glyph_index,
                });
            }
        }
    }
    hits
}

pub fn hit_test_topmost(scene: &Scene, point: [f32; 2]) -> Option<HitResult> {
    let visibility = precompute_clip_visibility(scene, point);
    for (idx, op) in scene.ops.iter().enumerate().rev() {
        if !visibility[idx] {
            continue;
        }
        if let Some(kind) = hittable_kind(op) {
            if op_contains_point(op, point, scene) {
                let glyph_index = match op {
                    SceneOp::GlyphRun(run) => glyph_run_per_glyph_hit(run, point, scene),
                    _ => None,
                };
                return Some(HitResult {
                    op_index: idx,
                    kind,
                    glyph_index,
                });
            }
        }
    }
    None
}

fn precompute_clip_visibility(scene: &Scene, point: [f32; 2]) -> Vec<bool> {
    let mut visibility = Vec::with_capacity(scene.ops.len());
    let mut stack: Vec<bool> = Vec::new();
    let mut all_clips_inside = true;
    for op in &scene.ops {
        match op {
            SceneOp::PushLayer(layer) => {
                let inside =
                    clip_aabb_contains_point(&layer.clip, layer.transform_id, scene, point);
                stack.push(inside);
                all_clips_inside = all_clips_inside && inside;
            }
            SceneOp::PopLayer => {
                if stack.pop().is_some() {
                    all_clips_inside = stack.iter().all(|&b| b);
                }
            }
            _ => {}
        }
        visibility.push(all_clips_inside);
    }
    visibility
}

fn clip_aabb_contains_point(
    clip: &SceneClip,
    transform_id: u32,
    scene: &Scene,
    point: [f32; 2],
) -> bool {
    use crate::tile_cache::world_aabb;
    let transform = &scene.transforms[transform_id as usize];
    if transform.plane().needs_projection() && !matches!(clip, SceneClip::None) {
        return transform
            .unproject_point(point)
            .is_some_and(|local| clip_aabb_contains_point(clip, 0, scene, local));
    }
    match clip {
        SceneClip::None => true,
        SceneClip::Rect { rect, radii } => {
            let world_box = world_aabb(*rect, transform_id, scene);
            if !aabb_contains(world_box, point) {
                return false;
            }
            if *radii == SHARP_CLIP {
                return true;
            }
            let Some(local) = world_point_to_local(point, transform_id, scene) else {
                return true;
            };
            let r = Rect::new(
                rect[0] as f64,
                rect[1] as f64,
                rect[2] as f64,
                rect[3] as f64,
            );
            let rrect = RoundedRect::from_rect(
                r,
                RoundedRectRadii::new(
                    radii[0] as f64,
                    radii[1] as f64,
                    radii[2] as f64,
                    radii[3] as f64,
                ),
            );
            rrect.contains(local)
        }
        SceneClip::Path(path) => {
            let Some(local_aabb) = path.local_aabb() else {
                return false;
            };
            let world_box = world_aabb(local_aabb, transform_id, scene);
            if !aabb_contains(world_box, point) {
                return false;
            }
            let Some(local) = world_point_to_local(point, transform_id, scene) else {
                return true;
            };
            let bez = build_bez_path(path);
            bez.contains(local)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    #[test]
    fn empty_scene_hits_nothing() {
        let scene = Scene::new(64, 64);
        assert!(hit_test(&scene, [10.0, 10.0]).is_empty());
        assert!(hit_test_topmost(&scene, [10.0, 10.0]).is_none());
    }

    #[test]
    fn point_inside_rect_hits() {
        let mut scene = Scene::new(64, 64);
        scene.push_rect(10.0, 10.0, 30.0, 30.0, [1.0, 0.0, 0.0, 1.0]);
        let hits = hit_test(&scene, [20.0, 20.0]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, HitOpKind::Rect);
        assert_eq!(hits[0].op_index, 0);
    }

    #[test]
    fn point_outside_rect_misses() {
        let mut scene = Scene::new(64, 64);
        scene.push_rect(10.0, 10.0, 30.0, 30.0, [1.0, 0.0, 0.0, 1.0]);
        assert!(hit_test(&scene, [5.0, 5.0]).is_empty());
        assert!(hit_test(&scene, [50.0, 50.0]).is_empty());
    }

    #[test]
    fn stack_returns_top_first() {
        let mut scene = Scene::new(64, 64);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [0.0, 1.0, 0.0, 1.0]);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]);

        let hits = hit_test(&scene, [32.0, 32.0]);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].op_index, 2, "top is the last-pushed (index 2)");
        assert_eq!(hits[1].op_index, 1);
        assert_eq!(hits[2].op_index, 0);
    }

    #[test]
    fn topmost_short_circuits() {
        let mut scene = Scene::new(64, 64);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [0.0, 1.0, 0.0, 1.0]);
        let top = hit_test_topmost(&scene, [32.0, 32.0]).unwrap();
        assert_eq!(top.op_index, 1);
        assert_eq!(top.kind, HitOpKind::Rect);
    }

    #[test]
    fn clip_rect_excludes_outside_points() {
        let mut scene = Scene::new(64, 64);
        scene.push_rect_clipped(
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
            0,
            [32.0, 32.0, 64.0, 64.0],
        );
        assert!(
            hit_test(&scene, [10.0, 10.0]).is_empty(),
            "point inside primitive AABB but outside clip should miss"
        );
        assert_eq!(
            hit_test(&scene, [40.0, 40.0]).len(),
            1,
            "point inside both should hit"
        );
    }

    #[test]
    fn per_glyph_hit_returns_glyph_index() {
        use crate::scene::Glyph;

        let mut scene = Scene::new(128, 64);
        let glyphs = vec![
            Glyph {
                id: 1,
                x: 10.0,
                y: 32.0,
            },
            Glyph {
                id: 2,
                x: 30.0,
                y: 32.0,
            },
            Glyph {
                id: 3,
                x: 50.0,
                y: 32.0,
            },
        ];
        scene.push_glyph_run(
            0,
            16.0,
            glyphs,
            [1.0, 1.0, 1.0, 1.0],
        );

        let hit = hit_test_topmost(&scene, [40.0, 24.0]).unwrap();
        assert_eq!(hit.kind, HitOpKind::GlyphRun);
        assert_eq!(
            hit.glyph_index,
            Some(1),
            "expected glyph index 1; got {:?}",
            hit
        );

        let hit = hit_test_topmost(&scene, [55.0, 24.0]).unwrap();
        assert_eq!(hit.glyph_index, Some(2));

        scene.push_rect(0.0, 0.0, 128.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        let hit = hit_test_topmost(&scene, [4.0, 4.0]).unwrap();
        assert_eq!(hit.kind, HitOpKind::Rect);
        assert_eq!(
            hit.glyph_index, None,
            "non-glyph-run hits must have glyph_index = None"
        );
    }

    #[test]
    fn layer_clip_culls_inner_op_outside_clip() {
        use crate::scene::SceneClip;

        let mut scene = Scene::new(64, 64);
        scene.push_layer_clip(SceneClip::Rect {
            rect: [10.0, 10.0, 50.0, 50.0],
            radii: [0.0; 4],
        });
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        scene.pop_layer();

        assert!(
            hit_test(&scene, [4.0, 4.0]).is_empty(),
            "point outside layer clip should not hit inner rect",
        );
        let hits = hit_test(&scene, [32.0, 32.0]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, HitOpKind::Rect);
    }

    #[test]
    fn nested_layer_clips_intersect() {
        use crate::scene::SceneClip;

        let mut scene = Scene::new(64, 64);
        scene.push_layer_clip(SceneClip::Rect {
            rect: [0.0, 0.0, 32.0, 64.0],
            radii: [0.0; 4],
        });
        scene.push_layer_clip(SceneClip::Rect {
            rect: [16.0, 0.0, 48.0, 64.0],
            radii: [0.0; 4],
        });
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        scene.pop_layer();
        scene.pop_layer();

        assert_eq!(hit_test(&scene, [24.0, 32.0]).len(), 1, "in intersection");
        assert!(hit_test(&scene, [40.0, 32.0]).is_empty(), "outside outer");
        assert!(hit_test(&scene, [8.0, 32.0]).is_empty(), "outside inner");
    }

    #[test]
    fn layer_ops_skipped_in_hit_walk() {
        use crate::scene::SceneClip;

        let mut scene = Scene::new(64, 64);
        scene.push_layer_alpha(0.5);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        scene.pop_layer();

        let hits = hit_test(&scene, [32.0, 32.0]);
        assert_eq!(hits.len(), 1, "only the rect should hit, not layer ops");
        assert_eq!(hits[0].kind, HitOpKind::Rect);
        assert_eq!(hits[0].op_index, 1);

        let mut scene2 = Scene::new(64, 64);
        scene2.push_layer_clip(SceneClip::Rect {
            rect: [10.0, 10.0, 50.0, 50.0],
            radii: [0.0; 4],
        });
        scene2.pop_layer();
        assert!(
            hit_test(&scene2, [32.0, 32.0]).is_empty(),
            "clip-only layer with no inner content shouldn't hit"
        );
    }

    #[test]
    fn mixed_kinds_in_stack() {
        let mut scene = Scene::new(64, 64);
        scene.push_rect(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]);
        scene.push_stroke(0.0, 0.0, 64.0, 64.0, [0.0, 1.0, 0.0, 1.0], 4.0);
        let hits = hit_test(&scene, [32.0, 32.0]);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].kind, HitOpKind::Stroke);
        assert_eq!(hits[1].kind, HitOpKind::Rect);
    }
}
