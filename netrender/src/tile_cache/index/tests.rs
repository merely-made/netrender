// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::scene::{
    FontBlob, Glyph, ImageData, Scene, SceneClip, SceneLayer, ScenePath, SceneStroke,
    SceneStrokeCap, SceneStrokeJoin, Transform, NO_CLIP, SHARP_CLIP,
};
use std::sync::Arc;
use vello::peniko::Blob;

const TILE: u32 = 64;
const DIM: u32 = 256;

fn grid() -> TileGrid {
    TileGrid::new(TILE, DIM.div_ceil(TILE), DIM.div_ceil(TILE))
}

/// Tiles whose hash differs between `a` and `b`, via the pre-E3
/// per-tile rescan. This is the oracle.
fn dirty_reference(a: &Scene, b: &Scene) -> Vec<(i32, i32)> {
    let g = grid();
    let mut out = Vec::new();
    for row in 0..g.n_rows {
        for col in 0..g.n_cols {
            let rect = [
                (col * TILE as i32) as f32,
                (row * TILE as i32) as f32,
                ((col + 1) * TILE as i32) as f32,
                ((row + 1) * TILE as i32) as f32,
            ];
            let ha = super::super::hash::hash_tile_deps_reference(a, rect);
            let hb = super::super::hash::hash_tile_deps_reference(b, rect);
            if ha != hb {
                out.push((col, row));
            }
        }
    }
    out
}

/// Same question, via the E3 index.
fn dirty_fast(a: &Scene, b: &Scene) -> Vec<(i32, i32)> {
    let g = grid();
    let mut ia = FrameIndex::default();
    let mut ib = FrameIndex::default();
    ia.build(a, g, false);
    ib.build(b, g, false);
    let mut out = Vec::new();
    for row in 0..g.n_rows {
        for col in 0..g.n_cols {
            if ia.tile_hash(col, row) != ib.tile_hash(col, row) {
                out.push((col, row));
            }
        }
    }
    out
}

#[track_caller]
fn assert_same_dirty_set(label: &str, a: &Scene, b: &Scene) {
    let expected = dirty_reference(a, b);
    let actual = dirty_fast(a, b);
    assert_eq!(
        actual, expected,
        "{label}: E3 index disagreed with the pre-E3 reference on which tiles are dirty"
    );
}

/// The pre-index tile filter, kept independent from `FrameIndex`: walk the
/// complete painter-order stream and select each op using its world bounds.
fn full_scan_op_indices(scene: &Scene, tile_rect: [f32; 4]) -> Vec<usize> {
    use crate::tile_cache::{
        aabb_intersects, world_aabb, world_aabb_glyph_run, world_aabb_gradient, world_aabb_image,
        world_aabb_rect, world_aabb_shape, world_aabb_stroke,
    };
    use crate::scene::SceneOp;

    scene
        .ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| {
            let intersects = match op {
                SceneOp::Rect(rect) => aabb_intersects(world_aabb_rect(rect, scene), tile_rect),
                SceneOp::Image(image) => aabb_intersects(world_aabb_image(image, scene), tile_rect),
                SceneOp::Pattern(pattern) => aabb_intersects(
                    world_aabb(pattern.extent, pattern.transform_id, scene),
                    tile_rect,
                ),
                SceneOp::Gradient(gradient) => {
                    aabb_intersects(world_aabb_gradient(gradient, scene), tile_rect)
                }
                SceneOp::Stroke(stroke) => {
                    aabb_intersects(world_aabb_stroke(stroke, scene), tile_rect)
                }
                SceneOp::Shape(shape) => world_aabb_shape(shape, scene)
                    .is_some_and(|aabb| aabb_intersects(aabb, tile_rect)),
                SceneOp::BoxShadow(shadow) => shadow.clip.local_aabb().is_some_and(|bounds| {
                    aabb_intersects(world_aabb(bounds, shadow.transform_id, scene), tile_rect)
                }),
                SceneOp::GlyphRun(run) => world_aabb_glyph_run(run, scene)
                    .is_some_and(|aabb| aabb_intersects(aabb, tile_rect)),
                // Scope operations are global so every selected tile keeps
                // a balanced stream and observes identical layer state.
                SceneOp::PushLayer(_) | SceneOp::PopLayer => true,
                SceneOp::Fragment(_) => true,
            };
            intersects.then_some(index)
        })
        .collect()
}

fn indexed_op_indices(index: &FrameIndex, col: i32, row: i32) -> Vec<usize> {
    index.op_indices(col, row).collect()
}

fn tile_rect(col: i32, row: i32) -> [f32; 4] {
    [
        (col * TILE as i32) as f32,
        (row * TILE as i32) as f32,
        ((col + 1) * TILE as i32) as f32,
        ((row + 1) * TILE as i32) as f32,
    ]
}

fn indexed_scene_with_all_primitive_kinds() -> Scene {
    use crate::scene::{PathOp, SceneOp};

    let mut scene = Scene::new(DIM, DIM);
    let shifted = scene.push_transform(Transform::translate_2d(24.0, 8.0));
    scene.push_rect_transformed(8.0, 8.0, 44.0, 42.0, [1.0, 0.0, 0.0, 1.0], shifted);
    scene.push_stroke_op(stroke_at(54.0, 20.0, 68.0, 20.0, [0.0, 1.0, 0.0, 1.0]));
    scene.push_linear_gradient(
        58.0,
        2.0,
        86.0,
        22.0,
        [58.0, 2.0],
        [86.0, 22.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    );
    scene.push_image(
        80.0,
        8.0,
        110.0,
        38.0,
        11,
        ImageData::from_bytes(1, 1, vec![0; 4]),
    );
    scene.push_pattern(11, [110.0, 8.0, 150.0, 50.0], [1.0, 1.0]);

    let mut path = ScenePath::new();
    path.move_to(132.0, 8.0)
        .line_to(150.0, 8.0)
        .line_to(150.0, 28.0)
        .close();
    scene.push_shape_filled(path, [0.0, 0.0, 0.0, 1.0]);

    let font_id = font(&mut scene);
    scene.push_glyph_run(
        font_id,
        12.0,
        vec![
            Glyph {
                id: 4,
                x: 158.0,
                y: 22.0,
            },
            Glyph {
                id: 5,
                x: 170.0,
                y: 22.0,
            },
        ],
        [0.0, 0.0, 0.0, 1.0],
    );
    let mut shadow_clip = ScenePath::new();
    shadow_clip.move_to(114.0, 8.0)
        .line_to(140.0, 8.0)
        .line_to(140.0, 36.0)
        .line_to(114.0, 36.0)
        .close();
    scene.ops.push(SceneOp::BoxShadow(crate::scene::SceneBoxShadow {
        clip: shadow_clip,
        blur_rect: [120.0, 14.0, 134.0, 30.0],
        color: [0.0, 0.0, 0.0, 0.6],
        radius: 4.0,
        std_dev: 2.0,
        invert: false,
        transform_id: 0,
    }));
    // Fragments normally bypass tile indexing, but the index conservatively
    // treats a misplaced fragment op as global. Keep that contract covered.
    scene.place_fragment(7, Transform::IDENTITY);

    scene.push_layer(SceneLayer::clip(SceneClip::Rect {
        rect: [0.0, 0.0, DIM as f32, DIM as f32],
        radii: [0.0; 4],
    }));
    scene.push_rect(12.0, 12.0, 34.0, 34.0, [0.4, 0.4, 0.4, 1.0]);
    scene.push_layer(SceneLayer::alpha(0.5));
    scene.push_rect(72.0, 12.0, 94.0, 34.0, [0.4, 0.4, 0.4, 1.0]);
    scene.ops.push(SceneOp::PopLayer);
    scene.ops.push(SceneOp::PopLayer);

    // An empty shape has no derivable bounds and therefore is absent from
    // every tile, unlike the globally retained layer scopes above.
    scene.push_shape_filled(
        ScenePath {
            ops: vec![PathOp::Close],
        },
        [1.0; 4],
    );
    scene
}

#[test]
fn op_indices_match_full_scan_for_all_primitive_kinds_and_nested_scopes() {
    let scene = indexed_scene_with_all_primitive_kinds();
    let mut index = FrameIndex::default();
    index.build(&scene, grid(), false);

    for row in 0..grid().n_rows {
        for col in 0..grid().n_cols {
            let expected = full_scan_op_indices(&scene, tile_rect(col, row));
            let actual = indexed_op_indices(&index, col, row);
            assert_eq!(
                actual, expected,
                "tile ({col}, {row}) selected different ops or painter order"
            );
            assert!(actual.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}

#[test]
fn op_indices_preserve_transforms_edges_degenerate_and_off_grid_rules() {
    use crate::scene::SceneOp;

    let mut scene = Scene::new(DIM, DIM);
    let translated = scene.push_transform(Transform::translate_2d(64.0, 0.0));
    scene.push_rect_transformed(0.0, 4.0, 1.0, 10.0, [1.0; 4], translated);
    scene.push_rect(64.0, 64.0, 64.0, 72.0, [1.0; 4]);
    scene.push_rect(128.0, 0.0, 192.0, 64.0, [1.0; 4]);
    scene.push_rect(-900.0, -900.0, -800.0, -800.0, [1.0; 4]);
    scene.push_rect(900.0, 900.0, 1000.0, 1000.0, [1.0; 4]);
    scene.ops.push(SceneOp::PushLayer(SceneLayer::alpha(0.75)));
    scene.push_rect(8.0, 8.0, 16.0, 16.0, [0.0, 0.0, 0.0, 1.0]);
    scene.ops.push(SceneOp::PopLayer);

    let mut index = FrameIndex::default();
    index.build(&scene, grid(), false);
    for row in 0..grid().n_rows {
        for col in 0..grid().n_cols {
            assert_eq!(
                indexed_op_indices(&index, col, row),
                full_scan_op_indices(&scene, tile_rect(col, row)),
                "tile ({col}, {row}) disagreed at an edge or after a transform"
            );
        }
    }
    assert_eq!(indexed_op_indices(&index, 0, 0), vec![5, 6, 7]);
    assert_eq!(indexed_op_indices(&index, 1, 1), vec![5, 7]);
    assert_eq!(indexed_op_indices(&index, 2, 0), vec![2, 5, 7]);
}

#[test]
fn op_indices_match_full_scan_for_nonfinite_overflow_and_inverted_bounds() {
    use crate::scene::SceneOp;

    let mut scene = Scene::new(DIM, DIM);
    let positive_overflow = scene.push_transform(Transform::scale_2d(1.0e20, 1.0));
    scene.push_rect_transformed(1.0e20, 4.0, 2.0e20, 12.0, [1.0; 4], positive_overflow);
    let negative_overflow = scene.push_transform(Transform::scale_2d(-1.0e20, 1.0));
    scene.push_rect_transformed(1.0e20, 4.0, 2.0e20, 12.0, [1.0; 4], negative_overflow);
    scene.push_rect(f32::INFINITY, 8.0, f32::INFINITY, 20.0, [1.0; 4]);
    scene.push_rect(f32::NEG_INFINITY, 8.0, f32::NEG_INFINITY, 20.0, [1.0; 4]);
    scene.push_rect(f32::NAN, 8.0, 20.0, 20.0, [1.0; 4]);
    scene.push_rect(70.0, 8.0, 60.0, 20.0, [1.0; 4]);
    scene.ops.push(SceneOp::PushLayer(SceneLayer::alpha(0.5)));
    scene.ops.push(SceneOp::PopLayer);

    for index in [0, 1] {
        let SceneOp::Rect(rect) = &scene.ops[index] else {
            panic!("overflow fixture should be a rect")
        };
        let bounds = super::world_aabb_rect(rect, &scene);
        assert!(
            bounds.iter().any(|value| !value.is_finite()),
            "fixture {index} must derive nonfinite world bounds: {bounds:?}"
        );
    }

    let mut index = FrameIndex::default();
    index.build(&scene, grid(), false);
    for row in 0..grid().n_rows {
        for col in 0..grid().n_cols {
            assert_eq!(
                indexed_op_indices(&index, col, row),
                full_scan_op_indices(&scene, tile_rect(col, row)),
                "tile ({col}, {row}) disagreed for nonfinite, overflowed, or inverted bounds"
            );
        }
    }
}

#[test]
fn finite_overflow_finite_transitions_match_reference_membership_and_dirty_sets() {
    use crate::scene::SceneOp;

    fn scene(rect: [f32; 4], transform: Transform) -> Scene {
        let mut scene = Scene::new(DIM, DIM);
        let transform_id = scene.push_transform(transform);
        scene.push_rect_transformed(
            rect[0],
            rect[1],
            rect[2],
            rect[3],
            [1.0, 0.0, 0.0, 1.0],
            transform_id,
        );
        scene
    }

    let finite_before = scene([8.0, 4.0, 20.0, 12.0], Transform::IDENTITY);
    let overflow = scene(
        [1.0e20, 4.0, 2.0e20, 12.0],
        Transform::scale_2d(1.0e20, 1.0),
    );
    let finite_after = scene([72.0, 4.0, 84.0, 12.0], Transform::IDENTITY);

    let SceneOp::Rect(rect) = &overflow.ops[0] else {
        panic!("overflow transition fixture should be a rect")
    };
    let bounds = super::world_aabb_rect(rect, &overflow);
    assert!(bounds[0].is_infinite() && bounds[2].is_infinite());

    for frame in [&finite_before, &overflow, &finite_after] {
        let mut index = FrameIndex::default();
        index.build(frame, grid(), false);
        for row in 0..grid().n_rows {
            for col in 0..grid().n_cols {
                assert_eq!(
                    indexed_op_indices(&index, col, row),
                    full_scan_op_indices(frame, tile_rect(col, row)),
                    "frame membership differs at tile ({col}, {row})"
                );
            }
        }
    }
    assert_same_dirty_set("finite to overflow", &finite_before, &overflow);
    assert_same_dirty_set("overflow to finite", &overflow, &finite_after);
}

#[test]
fn op_indices_keep_global_ops_interleaved_in_painter_order() {
    use crate::scene::SceneOp;

    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(2.0, 2.0, 12.0, 12.0, [1.0; 4]);
    scene.ops.push(SceneOp::PushLayer(SceneLayer::alpha(0.5)));
    scene.push_rect(4.0, 4.0, 14.0, 14.0, [1.0; 4]);
    scene.ops.push(SceneOp::PopLayer);
    scene.push_rect(16.0, 16.0, 20.0, 20.0, [1.0; 4]);

    let mut index = FrameIndex::default();
    index.build(&scene, grid(), false);
    assert_eq!(indexed_op_indices(&index, 0, 0), vec![0, 1, 2, 3, 4]);
    assert_eq!(indexed_op_indices(&index, 1, 0), vec![1, 3]);
}

#[test]
fn op_indices_bound_tile_selection_when_scene_has_many_off_tile_ops() {
    let mut scene = Scene::new(DIM, DIM);
    for i in 0..4096 {
        let x = 1000.0 + i as f32 * 2.0;
        scene.push_rect(x, x, x + 1.0, x + 1.0, [1.0; 4]);
    }
    scene.push_rect(8.0, 8.0, 24.0, 24.0, [0.0, 0.0, 0.0, 1.0]);

    let mut index = FrameIndex::default();
    index.build(&scene, grid(), false);
    let selected = indexed_op_indices(&index, 0, 0);
    assert_eq!(selected, vec![4096]);
    assert!(
        selected.len() < scene.ops.len() / 100,
        "tile selection should depend on local ops, not scan all {} ops",
        scene.ops.len()
    );
}

fn font(scene: &mut Scene) -> u32 {
    scene.push_font(FontBlob {
        data: Blob::new(Arc::new(vec![0xABu8; 64])),
        index: 0,
    })
}

fn stroke_at(x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) -> SceneStroke {
    SceneStroke {
        x0,
        y0,
        x1,
        y1,
        color,
        stroke_width: 4.0,
        stroke_corner_radii: [0.0; 4],
        transform_id: 0,
        clip_rect: NO_CLIP,
        clip_corner_radii: SHARP_CLIP,
        cap: SceneStrokeCap::Butt,
        join: SceneStrokeJoin::Miter,
        dash_pattern: Vec::new(),
        dash_offset: 0.0,
    }
}

/// A scene touching every op kind the index bins, plus transforms
/// and a nested layer scope.
fn rich(nudge: f32, color: [f32; 4]) -> Scene {
    let mut s = Scene::new(DIM, DIM);
    let xf = s.push_transform(Transform::translate_2d(12.0 + nudge, 8.0));

    s.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 1.0, 1.0, 1.0]);
    s.push_rect(10.0, 10.0, 70.0, 70.0, color);
    s.push_rect_transformed(90.0, 20.0, 150.0, 60.0, [0.2, 0.4, 0.8, 1.0], xf);

    s.push_stroke_op(stroke_at(20.0 + nudge, 120.0, 200.0, 124.0, color));

    let f = font(&mut s);
    let glyphs: Vec<Glyph> = (0..12)
        .map(|i| Glyph {
            id: i + 4,
            x: 16.0 + i as f32 * 9.0 + nudge,
            y: 180.0,
        })
        .collect();
    s.push_glyph_run(f, 16.0, glyphs, [0.1, 0.1, 0.1, 1.0]);

    s.push_layer(SceneLayer::clip(SceneClip::Rect {
        rect: [40.0, 40.0, 220.0, 220.0],
        radii: [0.0; 4],
    }));
    s.push_rect(50.0, 50.0, 120.0, 120.0, [0.9, 0.2, 0.2, 0.5]);
    s.ops.push(SceneOp::PopLayer);

    s
}

#[test]
fn agrees_when_nothing_changed() {
    let a = rich(0.0, [1.0, 0.0, 0.0, 1.0]);
    let b = rich(0.0, [1.0, 0.0, 0.0, 1.0]);
    assert!(dirty_reference(&a, &b).is_empty(), "oracle sanity");
    assert_same_dirty_set("identical scenes", &a, &b);
}

#[test]
fn agrees_on_a_color_change() {
    let a = rich(0.0, [1.0, 0.0, 0.0, 1.0]);
    let b = rich(0.0, [0.0, 1.0, 0.0, 1.0]);
    assert!(
        !dirty_reference(&a, &b).is_empty(),
        "a color change must dirty something"
    );
    assert_same_dirty_set("color change", &a, &b);
}

#[test]
fn agrees_on_a_positional_nudge() {
    let a = rich(0.0, [1.0, 0.0, 0.0, 1.0]);
    let b = rich(7.0, [1.0, 0.0, 0.0, 1.0]);
    assert_same_dirty_set("positional nudge", &a, &b);
}

#[test]
fn agrees_on_scene_level_alpha_and_blend() {
    let a = rich(0.0, [1.0, 0.0, 0.0, 1.0]);
    let mut b = rich(0.0, [1.0, 0.0, 0.0, 1.0]);
    b.root_alpha = 0.5;
    assert_eq!(
        dirty_fast(&a, &b).len(),
        (grid().n_cols * grid().n_rows) as usize,
        "scene alpha is global; every tile must go dirty"
    );
    assert_same_dirty_set("root alpha", &a, &b);
}

/// Painter order is consumer push order, so reordering two
/// primitives that share a tile changes the render and must change
/// the hash. This is the property the bin/global merge exists for.
#[test]
fn agrees_when_two_overlapping_primitives_swap_order() {
    let mut a = Scene::new(DIM, DIM);
    a.push_rect(10.0, 10.0, 60.0, 60.0, [1.0, 0.0, 0.0, 1.0]);
    a.push_rect(20.0, 20.0, 70.0, 70.0, [0.0, 0.0, 1.0, 1.0]);

    let mut b = Scene::new(DIM, DIM);
    b.push_rect(20.0, 20.0, 70.0, 70.0, [0.0, 0.0, 1.0, 1.0]);
    b.push_rect(10.0, 10.0, 60.0, 60.0, [1.0, 0.0, 0.0, 1.0]);

    assert!(
        !dirty_reference(&a, &b).is_empty(),
        "a reorder must dirty something"
    );
    assert_same_dirty_set("reordered overlapping rects", &a, &b);
}

/// Moving a primitive across a layer boundary changes the render.
/// Concatenating bins after globals instead of merging would miss
/// this.
#[test]
fn agrees_when_a_primitive_moves_across_a_layer_boundary() {
    let layer = || {
        SceneLayer::clip(SceneClip::Rect {
            rect: [0.0, 0.0, DIM as f32, DIM as f32],
            radii: [0.0; 4],
        })
    };

    let mut a = Scene::new(DIM, DIM);
    a.push_rect(10.0, 10.0, 60.0, 60.0, [1.0, 0.0, 0.0, 1.0]);
    a.push_layer(layer());
    a.ops.push(SceneOp::PopLayer);

    let mut b = Scene::new(DIM, DIM);
    b.push_layer(layer());
    b.push_rect(10.0, 10.0, 60.0, 60.0, [1.0, 0.0, 0.0, 1.0]);
    b.ops.push(SceneOp::PopLayer);

    assert!(
        !dirty_reference(&a, &b).is_empty(),
        "crossing a layer boundary must dirty something"
    );
    assert_same_dirty_set("primitive crosses a layer boundary", &a, &b);
}

/// Primitives entirely outside the grid contribute to no tile, and
/// one spanning the whole viewport contributes to all of them.
#[test]
fn agrees_on_out_of_bounds_and_full_bleed_primitives() {
    let mut a = Scene::new(DIM, DIM);
    a.push_rect(-500.0, -500.0, -400.0, -400.0, [1.0, 0.0, 0.0, 1.0]);
    a.push_rect(900.0, 900.0, 1000.0, 1000.0, [1.0, 0.0, 0.0, 1.0]);

    let mut b = Scene::new(DIM, DIM);
    b.push_rect(-500.0, -500.0, -400.0, -400.0, [0.0, 1.0, 0.0, 1.0]);
    b.push_rect(900.0, 900.0, 1000.0, 1000.0, [1.0, 0.0, 0.0, 1.0]);
    assert!(
        dirty_reference(&a, &b).is_empty(),
        "off-grid changes touch no tile"
    );
    assert_same_dirty_set("off-grid change", &a, &b);

    let mut c = Scene::new(DIM, DIM);
    c.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 1.0, 1.0, 1.0]);
    let mut d = Scene::new(DIM, DIM);
    d.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(
        dirty_fast(&c, &d).len(),
        (grid().n_cols * grid().n_rows) as usize,
        "a full-bleed rect covers every tile"
    );
    assert_same_dirty_set("full-bleed change", &c, &d);
}

/// A zero-area primitive still sits in exactly one tile under the
/// half-open intersection rule, and the cover range has to agree.
#[test]
fn agrees_on_degenerate_and_tile_aligned_primitives() {
    let mut a = Scene::new(DIM, DIM);
    a.push_rect(64.0, 64.0, 64.0, 96.0, [1.0, 0.0, 0.0, 1.0]);
    a.push_rect(128.0, 0.0, 192.0, 64.0, [0.0, 0.0, 1.0, 1.0]);

    let mut b = Scene::new(DIM, DIM);
    b.push_rect(64.0, 64.0, 64.0, 96.0, [0.0, 1.0, 0.0, 1.0]);
    b.push_rect(128.0, 0.0, 192.0, 64.0, [0.0, 0.0, 1.0, 1.0]);

    assert_same_dirty_set("degenerate + tile-aligned", &a, &b);
}
