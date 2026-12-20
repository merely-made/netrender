use std::sync::Arc;

use netrender::{FontBlob, Glyph, Scene, TileCache, peniko::Blob};

#[test]
fn p10a_01_font_palette_starts_at_one() {
    let scene = Scene::new(64, 64);
    assert_eq!(
        scene.fonts.len(),
        1,
        "scene starts with the no-font sentinel"
    );
    assert_eq!(scene.fonts[0].index, 0);
    assert!(scene.fonts[0].data.is_empty());
}

#[test]
fn p10a_02_push_font_returns_nonzero_id() {
    let mut scene = Scene::new(64, 64);
    let id_a = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(vec![1, 2, 3])),
        index: 0,
    });
    let id_b = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(vec![4, 5, 6])),
        index: 1,
    });
    assert_eq!(id_a, 1);
    assert_eq!(id_b, 2);
    assert_eq!(scene.fonts.len(), 3);
}

#[test]
fn p10a_03_push_glyph_run_storage() {
    let mut scene = Scene::new(64, 64);
    let id = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(vec![0u8; 100])),
        index: 0,
    });
    scene.push_glyph_run(
        id,
        16.0,
        vec![
            Glyph {
                id: 10,
                x: 0.0,
                y: 16.0,
            },
            Glyph {
                id: 11,
                x: 8.0,
                y: 16.0,
            },
            Glyph {
                id: 12,
                x: 16.0,
                y: 16.0,
            },
        ],
        [0.0, 0.0, 0.0, 1.0],
    );
    let runs: Vec<_> = scene.iter_glyph_runs().collect();
    assert_eq!(runs.len(), 1);
    let run = runs[0];
    assert_eq!(run.font_id, 1);
    assert_eq!(run.font_size, 16.0);
    assert_eq!(run.glyphs.len(), 3);
    assert_eq!(run.glyphs[1].id, 11);
    assert_eq!(run.glyphs[1].x, 8.0);
}

#[test]
fn p10a_04_tile_cache_hashes_glyph_runs() {
    let mut scene = Scene::new(64, 64);
    let id = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(vec![0u8; 100])),
        index: 0,
    });
    scene.push_glyph_run(
        id,
        16.0,
        vec![Glyph {
            id: 1,
            x: 16.0,
            y: 16.0,
        }],
        [1.0, 0.0, 0.0, 1.0],
    );

    let mut tc = TileCache::new(32);
    let dirty = tc.invalidate(&scene);
    assert!(
        !dirty.is_empty(),
        "first frame with one glyph run should report dirty tiles"
    );
}

#[test]
fn p10a_05_changing_glyph_invalidates_tile() {
    let id_font = 1u32;
    let mk_scene = |x: f32| {
        let mut s = Scene::new(64, 64);
        s.push_font(FontBlob {
            data: Blob::new(Arc::new(vec![0u8; 100])),
            index: 0,
        });
        s.push_glyph_run(
            id_font,
            16.0,
            vec![Glyph { id: 5, x, y: 16.0 }],
            [1.0, 1.0, 1.0, 1.0],
        );
        s
    };

    let mut tc = TileCache::new(32);
    let scene_a = mk_scene(16.0);
    let _ = tc.invalidate(&scene_a);
    let dirty_unchanged = tc.invalidate(&scene_a);
    assert_eq!(
        dirty_unchanged.len(),
        0,
        "re-invalidate with unchanged scene: zero dirty tiles"
    );

    let scene_b = mk_scene(20.0);
    let dirty_changed = tc.invalidate(&scene_b);
    assert!(
        !dirty_changed.is_empty(),
        "moved-glyph scene should report dirty tiles"
    );
}
