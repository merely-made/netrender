use netrender::scene::{Scene, SceneClip, ScenePath, SHARP_CLIP, Transform};
use netrender::{hit_test, hit_test_topmost};

fn triangle_path() -> ScenePath {
    let mut p = ScenePath::new();
    p.move_to(0.0, 0.0);
    p.line_to(100.0, 0.0);
    p.line_to(50.0, 100.0);
    p.close();
    p
}

#[test]
fn r2_triangle_centroid_hits() {
    let mut scene = Scene::new(200, 200);
    scene.push_shape_filled(triangle_path(), [1.0, 0.0, 0.0, 1.0]);

    let hit = hit_test_topmost(&scene, [50.0, 33.0]);
    assert!(hit.is_some(), "centroid of triangle hits the shape");
}

#[test]
fn r2_triangle_aabb_corner_misses() {
    let mut scene = Scene::new(200, 200);
    scene.push_shape_filled(triangle_path(), [1.0, 0.0, 0.0, 1.0]);

    let hit = hit_test_topmost(&scene, [95.0, 95.0]);
    assert!(
        hit.is_none(),
        "AABB-corner point that's outside the triangle should miss (got {hit:?})"
    );
}

#[test]
fn r2_triangle_with_transform_still_path_precise() {
    let mut scene = Scene::new(400, 400);
    let xf = scene.push_transform(Transform::translate_2d(100.0, 100.0));
    scene.ops.push(netrender::scene::SceneOp::Shape(
        netrender::scene::SceneShape {
            path: triangle_path(),
            fill_color: Some([1.0, 0.0, 0.0, 1.0]),
            stroke: None,
            transform_id: xf,
            clip_rect: netrender::NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
        },
    ));

    assert!(
        hit_test_topmost(&scene, [150.0, 133.0]).is_some(),
        "centroid (post-translate) hits"
    );
    assert!(
        hit_test_topmost(&scene, [195.0, 195.0]).is_none(),
        "AABB corner outside triangle (post-translate) still misses"
    );
}

#[test]
fn r3_rounded_rect_clip_corner_misses() {
    let mut scene = Scene::new(200, 200);
    scene.push_layer_clip(SceneClip::Rect {
        rect: [0.0, 0.0, 100.0, 100.0],
        radii: [30.0, 30.0, 30.0, 30.0],
    });
    scene.push_rect(0.0, 0.0, 100.0, 100.0, [1.0, 0.0, 0.0, 1.0]);
    scene.ops.push(netrender::scene::SceneOp::PopLayer);

    assert!(
        hit_test_topmost(&scene, [50.0, 50.0]).is_some(),
        "center hits inside rounded clip"
    );
    assert!(
        hit_test_topmost(&scene, [5.0, 5.0]).is_none(),
        "AABB corner misses with rounded clip (got {:?})",
        hit_test_topmost(&scene, [5.0, 5.0])
    );
}

#[test]
fn r3_rounded_rect_clip_just_inside_radius_hits() {
    let mut scene = Scene::new(200, 200);
    scene.push_layer_clip(SceneClip::Rect {
        rect: [0.0, 0.0, 100.0, 100.0],
        radii: [30.0, 30.0, 30.0, 30.0],
    });
    scene.push_rect(0.0, 0.0, 100.0, 100.0, [1.0, 0.0, 0.0, 1.0]);
    scene.ops.push(netrender::scene::SceneOp::PopLayer);

    assert!(hit_test_topmost(&scene, [30.0, 30.0]).is_some());
    assert!(hit_test_topmost(&scene, [40.0, 40.0]).is_some());
}

#[test]
fn r3_path_clip_triangle_corner_misses() {
    let mut scene = Scene::new(200, 200);
    scene.push_layer_clip(SceneClip::Path(triangle_path()));
    scene.push_rect(0.0, 0.0, 100.0, 100.0, [1.0, 0.0, 0.0, 1.0]);
    scene.ops.push(netrender::scene::SceneOp::PopLayer);

    assert!(
        hit_test_topmost(&scene, [50.0, 33.0]).is_some(),
        "triangle centroid hits through path clip"
    );
    assert!(
        hit_test_topmost(&scene, [95.0, 95.0]).is_none(),
        "AABB corner outside triangle clip should miss (got {:?})",
        hit_test_topmost(&scene, [95.0, 95.0])
    );
}

#[test]
fn r3_sharp_rect_clip_unchanged_by_r3_refactor() {
    let mut scene = Scene::new(200, 200);
    scene.push_layer_clip(SceneClip::Rect {
        rect: [10.0, 10.0, 90.0, 90.0],
        radii: SHARP_CLIP,
    });
    scene.push_rect(0.0, 0.0, 200.0, 200.0, [1.0, 0.0, 0.0, 1.0]);
    scene.ops.push(netrender::scene::SceneOp::PopLayer);

    assert!(
        hit_test_topmost(&scene, [50.0, 50.0]).is_some(),
        "center hits"
    );
    assert!(
        hit_test_topmost(&scene, [5.0, 5.0]).is_none(),
        "outside clip rect misses"
    );
}

#[test]
fn r2_r3_combined_shape_inside_path_clipped_layer() {
    let mut scene = Scene::new(400, 400);
    scene.push_layer_clip(SceneClip::Path(triangle_path()));
    scene.push_shape_filled(triangle_path(), [0.0, 1.0, 0.0, 1.0]);
    scene.ops.push(netrender::scene::SceneOp::PopLayer);

    let centroid_hits = hit_test(&scene, [50.0, 33.0]);
    assert!(!centroid_hits.is_empty(), "centroid hits");
    let corner_hits = hit_test(&scene, [95.0, 95.0]);
    assert!(
        corner_hits.is_empty(),
        "AABB corner misses both shape and clip"
    );
}
