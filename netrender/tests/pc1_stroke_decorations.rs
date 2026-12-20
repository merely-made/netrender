use netrender::scene::{Scene, SceneOp, SceneStroke, SceneStrokeCap, SceneStrokeJoin};
use netrender::tile_cache::TileCache;

const TILE: u32 = 32;

#[test]
fn pc1_default_cap_is_butt_join_is_miter() {
    assert_eq!(SceneStrokeCap::default(), SceneStrokeCap::Butt);
    assert_eq!(SceneStrokeJoin::default(), SceneStrokeJoin::Miter);
}

#[test]
fn pc1_push_stroke_defaults_to_butt_miter_solid() {
    let mut scene = Scene::new(64, 64);
    scene.push_stroke(0.0, 0.0, 32.0, 32.0, [1.0, 0.0, 0.0, 1.0], 2.0);

    match scene.ops.last().unwrap() {
        SceneOp::Stroke(s) => {
            assert_eq!(s.cap, SceneStrokeCap::Butt);
            assert_eq!(s.join, SceneStrokeJoin::Miter);
            assert!(s.dash_pattern.is_empty());
            assert_eq!(s.dash_offset, 0.0);
        }
        other => panic!("expected SceneOp::Stroke, got {other:?}"),
    }
}

#[test]
fn pc1_push_stroke_decorated_applies_args() {
    let mut scene = Scene::new(64, 64);
    scene.push_stroke_decorated(
        0.0,
        0.0,
        32.0,
        32.0,
        [1.0, 0.0, 0.0, 1.0],
        2.0,
        SceneStrokeCap::Round,
        SceneStrokeJoin::Bevel,
        vec![4.0, 2.0],
    );

    match scene.ops.last().unwrap() {
        SceneOp::Stroke(s) => {
            assert_eq!(s.cap, SceneStrokeCap::Round);
            assert_eq!(s.join, SceneStrokeJoin::Bevel);
            assert_eq!(s.dash_pattern, vec![4.0, 2.0]);
        }
        other => panic!("expected SceneOp::Stroke, got {other:?}"),
    }
}

fn dirty_count_after_change(decorate: impl FnOnce(&mut SceneStroke)) -> usize {
    let mut scene = Scene::new(64, 64);
    scene.push_stroke(8.0, 8.0, 56.0, 56.0, [1.0, 0.0, 0.0, 1.0], 2.0);

    let mut cache = TileCache::new(TILE);
    let _ = cache.invalidate(&scene);
    let _ = cache.invalidate(&scene);

    if let SceneOp::Stroke(s) = scene.ops.last_mut().unwrap() {
        decorate(s);
    }
    cache.invalidate(&scene).len()
}

#[test]
fn pc1_changing_cap_invalidates_tile() {
    let dirty = dirty_count_after_change(|s| s.cap = SceneStrokeCap::Round);
    assert!(dirty > 0, "cap change should invalidate tiles, got {dirty}");
}

#[test]
fn pc1_changing_join_invalidates_tile() {
    let dirty = dirty_count_after_change(|s| s.join = SceneStrokeJoin::Bevel);
    assert!(
        dirty > 0,
        "join change should invalidate tiles, got {dirty}"
    );
}

#[test]
fn pc1_adding_dash_pattern_invalidates_tile() {
    let dirty = dirty_count_after_change(|s| s.dash_pattern = vec![4.0, 2.0]);
    assert!(dirty > 0, "dash pattern change invalidates: {dirty}");
}

#[test]
fn pc1_changing_dash_offset_invalidates_tile() {
    let mut scene = Scene::new(64, 64);
    scene.push_stroke_decorated(
        8.0,
        8.0,
        56.0,
        56.0,
        [1.0, 0.0, 0.0, 1.0],
        2.0,
        SceneStrokeCap::Butt,
        SceneStrokeJoin::Miter,
        vec![4.0, 2.0],
    );
    let mut cache = TileCache::new(TILE);
    let _ = cache.invalidate(&scene);
    let _ = cache.invalidate(&scene);

    if let SceneOp::Stroke(s) = scene.ops.last_mut().unwrap() {
        s.dash_offset = 3.0;
    }
    let dirty = cache.invalidate(&scene);
    assert!(
        !dirty.is_empty(),
        "dash_offset change invalidates: {}",
        dirty.len()
    );
}

#[test]
fn pc1_unchanged_decorations_keep_tiles_clean() {
    let mut scene = Scene::new(64, 64);
    scene.push_stroke_decorated(
        8.0,
        8.0,
        56.0,
        56.0,
        [1.0, 0.0, 0.0, 1.0],
        2.0,
        SceneStrokeCap::Round,
        SceneStrokeJoin::Bevel,
        vec![4.0, 2.0],
    );
    let mut cache = TileCache::new(TILE);
    let _ = cache.invalidate(&scene);
    let dirty = cache.invalidate(&scene);
    assert_eq!(dirty.len(), 0, "unchanged scene reports no dirty tiles");
}
