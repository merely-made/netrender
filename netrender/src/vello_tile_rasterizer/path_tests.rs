use super::tile_test_support::{assert_near_parts_paint_every_pixel, indexed, lower_tile};
use super::*;
use crate::scene::{
    NO_CLIP, SHARP_CLIP, ScenePath, ScenePathStroke, SceneShape, SceneStrokeCap, SceneStrokeJoin,
    Transform,
};

fn filled(path: ScenePath, color: [f32; 4]) -> SceneShape {
    SceneShape {
        path,
        fill_color: Some(color),
        stroke: None,
        transform_id: 0,
        clip_rect: NO_CLIP,
        clip_corner_radii: SHARP_CLIP,
    }
}

fn stroked(path: ScenePath, width: f32, cap: SceneStrokeCap, join: SceneStrokeJoin) -> SceneShape {
    SceneShape {
        fill_color: None,
        stroke: Some(ScenePathStroke {
            color: [0.5, 0.2, 0.4, 0.5],
            width,
            cap,
            join,
            dash_pattern: Vec::new(),
            dash_offset: 0.0,
        }),
        ..filled(path, [0.0; 4])
    }
}

fn thin(path: ScenePath) -> SceneOp {
    SceneOp::Shape(stroked(
        path,
        1.0,
        SceneStrokeCap::Round,
        SceneStrokeJoin::Round,
    ))
}

fn circle(path: &mut ScenePath, x: f32, y: f32, radius: f32, turn: f32) {
    let k = 0.552_284_8;
    let at = |across: f32, down: f32| (x + across * radius, y + down * radius * turn);
    let start = at(1.0, 0.0);
    path.move_to(start.0, start.1);
    for [a, b, end] in [
        [at(1.0, k), at(k, 1.0), at(0.0, 1.0)],
        [at(-k, 1.0), at(-1.0, k), at(-1.0, 0.0)],
        [at(-1.0, -k), at(-k, -1.0), at(0.0, -1.0)],
        [at(k, -1.0), at(1.0, -k), at(1.0, 0.0)],
    ] {
        path.cubic_to(a.0, a.1, b.0, b.1, end.0, end.1);
    }
    path.close();
}

#[test]
fn a_tile_gets_only_the_contours_near_it() {
    let mut scene = Scene::new(1024, 64);
    let mut links = ScenePath::new();
    for link in 0..100 {
        let x = link as f32 * 10.0;
        links.move_to(x, 8.0).line_to(x + 6.0, 40.0);
    }
    scene.ops.push(thin(links));
    let cache = indexed(&scene);
    let segments = |coord, scale| {
        lower_tile(&scene, &cache, coord, scale)
            .encoding()
            .n_path_segments
    };
    for tile in 0..15 {
        let near = segments((tile, 0), Some(1.0));
        assert!(near > 0);
        assert!(near * 8 < segments((tile, 0), None));
    }
}

#[test]
fn a_slanted_line_reaches_only_the_tiles_it_crosses() {
    let mut scene = Scene::new(512, 512);
    let mut line = ScenePath::new();
    line.move_to(0.0, 0.0).line_to(512.0, 512.0);
    scene.ops.push(thin(line));
    let cache = indexed(&scene);
    let reached = (0..64)
        .filter(|tile| {
            let lowered = lower_tile(&scene, &cache, (tile % 8, tile / 8), Some(1.0));
            lowered.encoding().n_path_segments > 0
        })
        .count();
    assert_eq!(reached, 8 + 2 * 7);
}

#[test]
fn a_tile_inside_a_hole_keeps_both_outlines() {
    let mut scene = Scene::new(256, 256);
    let mut ring = ScenePath::new();
    circle(&mut ring, 128.0, 128.0, 126.0, 1.0);
    circle(&mut ring, 128.0, 128.0, 110.0, -1.0);
    scene.ops.push(SceneOp::Shape(filled(ring, [1.0; 4])));
    let cache = indexed(&scene);
    let segments = |scale| {
        lower_tile(&scene, &cache, (1, 1), scale)
            .encoding()
            .n_path_segments
    };
    assert_eq!(segments(Some(1.0)), segments(None));
}

#[test]
fn leaving_far_contours_out_keeps_every_pixel() {
    let mut scene = Scene::new(256, 256);
    let turned = scene.push_transform(Transform::rotate_2d(0.21));
    let mut rings = ScenePath::new();
    let mut dots = ScenePath::new();
    for row in 0..5 {
        for col in 0..5 {
            let (x, y) = (26.0 + col as f32 * 51.0, 26.0 + row as f32 * 51.0);
            circle(&mut rings, x, y, 24.5, 1.0);
            circle(&mut rings, x, y, 15.0, -1.0);
            circle(&mut dots, x + 25.0, y + 25.0, 3.3, 1.0);
        }
    }
    circle(&mut rings, 128.0, 128.0, 180.0, 1.0);
    circle(&mut rings, 128.0, 128.0, 120.0, -1.0);
    scene
        .ops
        .push(SceneOp::Shape(filled(rings, [0.1, 0.3, 0.4, 0.5])));
    scene
        .ops
        .push(SceneOp::Shape(filled(dots, [0.4, 0.4, 0.1, 0.5])));
    for (step, cap, join) in [
        (0.0, SceneStrokeCap::Butt, SceneStrokeJoin::Miter),
        (7.0, SceneStrokeCap::Round, SceneStrokeJoin::Round),
        (13.0, SceneStrokeCap::Square, SceneStrokeJoin::Bevel),
    ] {
        let mut spikes = ScenePath::new();
        for spike in 0..12 {
            let x = step + spike as f32 * 21.0;
            spikes
                .move_to(x, 20.0 + step)
                .line_to(x + 6.0, 60.5 + step)
                .line_to(x + 12.0, 20.0 + step);
            spikes
                .move_to(x, 130.0 + step)
                .quad_to(x + 30.0, 140.0, x + 2.0, 190.0 + step)
                .line_to(x + 64.0, 236.0);
        }
        let mut shape = stroked(spikes, 5.0, cap, join);
        if step > 0.0 {
            shape.transform_id = turned;
        }
        if step > 7.0 {
            let stroke = shape.stroke.as_mut().unwrap();
            stroke.dash_pattern = vec![9.0, 4.0];
            stroke.dash_offset = 3.0;
        }
        scene.ops.push(SceneOp::Shape(shape));
    }
    assert_near_parts_paint_every_pixel(&scene);
}
