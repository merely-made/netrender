use std::collections::HashSet;

use netrender::{Scene, TileCache, TileCoord};

fn one_rect_scene(viewport: (u32, u32), rect: [f32; 4], color: [f32; 4]) -> Scene {
    let mut s = Scene::new(viewport.0, viewport.1);
    s.push_rect(rect[0], rect[1], rect[2], rect[3], color);
    s
}

fn dirty_set(dirty: Vec<TileCoord>) -> HashSet<TileCoord> {
    dirty.into_iter().collect()
}

#[test]
fn p7_01_identical_scene_zero_dirty() {
    let mut tc = TileCache::new(64);
    let scene = one_rect_scene((256, 256), [10.0, 10.0, 30.0, 30.0], [1.0, 0.0, 0.0, 1.0]);

    let dirty1 = tc.invalidate(&scene);
    assert_eq!(
        dirty1.len(),
        16,
        "first invalidate should mark every tile dirty (all are new); got {}",
        dirty1.len()
    );
    assert_eq!(tc.tile_count(), 16);
    assert_eq!(tc.current_frame(), 1);

    let dirty2 = tc.invalidate(&scene);
    assert_eq!(
        dirty2.len(),
        0,
        "identical scene must report zero dirty tiles, got {}: {:?}",
        dirty2.len(),
        dirty2
    );
    assert_eq!(tc.dirty_count_last_invalidate(), 0);
    assert_eq!(tc.current_frame(), 2);
}

#[test]
fn p7_02_translation_dirties_only_affected_tiles() {
    let mut tc = TileCache::new(64);

    let s1 = one_rect_scene((256, 256), [10.0, 10.0, 30.0, 30.0], [1.0, 0.0, 0.0, 1.0]);
    let _ = tc.invalidate(&s1);

    let s2 = one_rect_scene((256, 256), [74.0, 74.0, 94.0, 94.0], [1.0, 0.0, 0.0, 1.0]);
    let dirty = tc.invalidate(&s2);

    let dirty = dirty_set(dirty);
    let expected: HashSet<TileCoord> = [(0, 0), (1, 1)].iter().copied().collect();
    assert_eq!(
        dirty, expected,
        "expected exactly tiles (0,0) and (1,1) dirty after translation; got {:?}",
        dirty
    );
}

#[test]
fn p7_03_dirty_count_independent_of_viewport_size() {
    fn dirty_count_for(viewport: (u32, u32), s1_rect: [f32; 4], s2_rect: [f32; 4]) -> usize {
        let mut tc = TileCache::new(64);
        let s1 = one_rect_scene(viewport, s1_rect, [1.0, 0.0, 0.0, 1.0]);
        let _ = tc.invalidate(&s1);

        let s2 = one_rect_scene(viewport, s2_rect, [1.0, 0.0, 0.0, 1.0]);
        tc.invalidate(&s2).len()
    }

    let small_scroll_a = [10.0, 10.0, 30.0, 30.0];
    let small_scroll_b = [15.0, 15.0, 35.0, 35.0];

    let big_scroll_a = [10.0, 10.0, 30.0, 30.0];
    let big_scroll_b = [74.0, 74.0, 94.0, 94.0];

    for viewport in [(256, 256), (1024, 1024), (2048, 512)] {
        let small = dirty_count_for(viewport, small_scroll_a, small_scroll_b);
        let big = dirty_count_for(viewport, big_scroll_a, big_scroll_b);
        assert_eq!(
            small, 1,
            "tiny scroll within one tile must dirty 1 tile (viewport {:?})",
            viewport
        );
        assert_eq!(
            big, 2,
            "cross-tile scroll must dirty exactly 2 tiles (viewport {:?})",
            viewport
        );
    }
}

#[test]
fn p7_04_empty_scene_stable_after_first_frame() {
    let mut tc = TileCache::new(64);
    let scene = Scene::new(128, 128);

    let dirty1 = tc.invalidate(&scene);
    assert_eq!(dirty1.len(), 4, "first invalidate marks all 4 tiles new");

    let dirty2 = tc.invalidate(&scene);
    assert_eq!(dirty2.len(), 0, "empty scene re-invalidate dirties nothing");
}

#[test]
fn p7_05_color_change_dirties_only_affected_tiles() {
    let mut tc = TileCache::new(64);

    let s1 = one_rect_scene((256, 256), [10.0, 10.0, 30.0, 30.0], [1.0, 0.0, 0.0, 1.0]);
    let _ = tc.invalidate(&s1);

    let s2 = one_rect_scene((256, 256), [10.0, 10.0, 30.0, 30.0], [0.0, 1.0, 0.0, 1.0]);
    let dirty = tc.invalidate(&s2);

    assert_eq!(
        dirty,
        vec![(0, 0)],
        "color change must dirty only the rect's tile"
    );
}

#[test]
fn p7_07_gradient_change_dirties_only_its_tile() {
    let mut tc = TileCache::new(64);

    let mut s1 = Scene::new(256, 256);
    s1.push_linear_gradient(
        0.0,
        0.0,
        32.0,
        32.0,
        [0.0, 0.0],
        [32.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    );
    let _ = tc.invalidate(&s1);

    let dirty_unchanged = tc.invalidate(&s1);
    assert_eq!(
        dirty_unchanged.len(),
        0,
        "identical gradient scene must dirty 0 tiles, got {}",
        dirty_unchanged.len()
    );

    let mut s2 = Scene::new(256, 256);
    s2.push_linear_gradient(
        0.0,
        0.0,
        32.0,
        32.0,
        [0.0, 0.0],
        [32.0, 0.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    );
    let dirty = tc.invalidate(&s2);
    assert_eq!(
        dirty,
        vec![(0, 0)],
        "gradient color change must dirty exactly tile (0, 0), got {:?}",
        dirty
    );
}

#[test]
fn p7_06_add_remove_primitive_localizes_dirt() {
    let mut tc = TileCache::new(64);

    let s_empty = Scene::new(256, 256);
    let _ = tc.invalidate(&s_empty);

    let s_with_rect = one_rect_scene(
        (256, 256),
        [140.0, 80.0, 180.0, 120.0],
        [1.0, 0.0, 0.0, 1.0],
    );
    let dirty_add = tc.invalidate(&s_with_rect);
    assert_eq!(
        dirty_add,
        vec![(2, 1)],
        "adding a rect dirties only its tile"
    );

    let dirty_remove = tc.invalidate(&s_empty);
    assert_eq!(
        dirty_remove,
        vec![(2, 1)],
        "removing the rect dirties only that same tile"
    );
}
