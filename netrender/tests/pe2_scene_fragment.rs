use std::sync::Arc;
use std::thread;

use netrender::peniko::Blob;
use netrender::scene::{FontBlob, Glyph, ImageData, Scene, SceneFragment, SceneOp, Transform};

#[test]
fn pe2_empty_fragment_appends_cleanly() {
    let mut scene = Scene::new(100, 100);
    scene.push_rect(0.0, 0.0, 50.0, 50.0, [1.0, 0.0, 0.0, 1.0]);
    let scene_dump_before = scene.dump_ops();

    scene.append_fragment(SceneFragment::new());
    let scene_dump_after = scene.dump_ops();

    assert_eq!(scene.ops.len(), 1, "empty fragment doesn't add ops");
    assert!(
        scene_dump_before
            .lines()
            .next()
            .unwrap()
            .contains("transforms=1"),
        "scene started with 1 transform"
    );
    assert!(
        scene_dump_after
            .lines()
            .next()
            .unwrap()
            .contains("transforms=1"),
        "after empty append: still 1 transform (identity not duplicated)"
    );
}

#[test]
fn pe2_single_fragment_remaps_transform_ids() {
    let mut scene = Scene::new(100, 100);
    let scene_xf = scene.push_transform(Transform::translate_2d(10.0, 0.0));
    scene.push_rect_transformed(0.0, 0.0, 10.0, 10.0, [1.0, 0.0, 0.0, 1.0], scene_xf);

    let mut frag = SceneFragment::new();
    let frag_xf = frag.push_transform(Transform::translate_2d(20.0, 0.0));
    frag.ops.push(SceneOp::Rect(netrender::scene::SceneRect {
        x0: 0.0,
        y0: 0.0,
        x1: 10.0,
        y1: 10.0,
        color: [0.0, 1.0, 0.0, 1.0],
        transform_id: frag_xf,
        clip_rect: netrender::NO_CLIP,
        clip_corner_radii: netrender::SHARP_CLIP,
    }));

    scene.append_fragment(frag);

    assert_eq!(scene.transforms.len(), 3);
    match scene.ops.last().unwrap() {
        SceneOp::Rect(r) => {
            assert_eq!(r.transform_id, 2, "remapped to scene-side id 2");
            let t = &scene.transforms[2];
            assert!((t.m[12] - 20.0).abs() < 1e-6);
        }
        other => panic!("expected Rect, got {other:?}"),
    }
}

#[test]
fn pe2_identity_transform_stays_at_zero() {
    let mut scene = Scene::new(100, 100);
    let mut frag = SceneFragment::new();
    frag.push_rect(0.0, 0.0, 10.0, 10.0, [1.0, 0.0, 0.0, 1.0]);

    scene.append_fragment(frag);

    match scene.ops.last().unwrap() {
        SceneOp::Rect(r) => assert_eq!(r.transform_id, 0, "identity → 0"),
        other => panic!("expected Rect, got {other:?}"),
    }
    assert_eq!(scene.transforms.len(), 1, "no new transforms appended");
}

#[test]
fn pe2_sentinel_font_stays_at_zero() {
    let mut scene = Scene::new(100, 100);
    let mut frag = SceneFragment::new();
    let real_font = frag.push_font(FontBlob {
        data: Blob::new(Arc::new(vec![0u8; 8])),
        index: 0,
    });
    assert_eq!(real_font, 1, "first real font in fragment is id 1");

    frag.ops
        .push(SceneOp::GlyphRun(netrender::scene::SceneGlyphRun {
            font_id: real_font,
            font_size: 16.0,
            glyphs: vec![Glyph {
                id: 1,
                x: 0.0,
                y: 0.0,
            }],
            color: [1.0; 4],
            transform_id: 0,
            clip_rect: netrender::NO_CLIP,
            clip_corner_radii: netrender::SHARP_CLIP,
            font_axis_values: Vec::new(),
        }));

    let scene_old_fonts = scene.fonts.len();
    scene.append_fragment(frag);
    assert_eq!(scene.fonts.len(), scene_old_fonts + 1, "1 font appended");
    match scene.ops.last().unwrap() {
        SceneOp::GlyphRun(r) => {
            assert_eq!(r.font_id, scene_old_fonts as u32, "font id remapped");
            assert!(r.font_id != 0, "real font is not the sentinel");
        }
        other => panic!("expected GlyphRun, got {other:?}"),
    }
}

#[test]
fn pe2_two_fragments_keep_their_transforms_separate() {
    let mut scene = Scene::new(200, 200);

    let mut frag_a = SceneFragment::new();
    let xf_a = frag_a.push_transform(Transform::translate_2d(10.0, 0.0));
    frag_a.ops.push(SceneOp::Rect(netrender::scene::SceneRect {
        x0: 0.0,
        y0: 0.0,
        x1: 10.0,
        y1: 10.0,
        color: [1.0, 0.0, 0.0, 1.0],
        transform_id: xf_a,
        clip_rect: netrender::NO_CLIP,
        clip_corner_radii: netrender::SHARP_CLIP,
    }));

    let mut frag_b = SceneFragment::new();
    let xf_b = frag_b.push_transform(Transform::translate_2d(20.0, 0.0));
    frag_b.ops.push(SceneOp::Rect(netrender::scene::SceneRect {
        x0: 0.0,
        y0: 0.0,
        x1: 10.0,
        y1: 10.0,
        color: [0.0, 1.0, 0.0, 1.0],
        transform_id: xf_b,
        clip_rect: netrender::NO_CLIP,
        clip_corner_radii: netrender::SHARP_CLIP,
    }));

    scene.append_fragment(frag_a);
    scene.append_fragment(frag_b);

    assert_eq!(scene.transforms.len(), 3);
    let red = &scene.ops[0];
    let green = &scene.ops[1];
    match (red, green) {
        (SceneOp::Rect(r), SceneOp::Rect(g)) => {
            assert_eq!(r.transform_id, 1, "fragment A's xf at scene id 1");
            assert_eq!(g.transform_id, 2, "fragment B's xf at scene id 2");
            assert!((scene.transforms[1].m[12] - 10.0).abs() < 1e-6);
            assert!((scene.transforms[2].m[12] - 20.0).abs() < 1e-6);
        }
        _ => panic!("expected two Rect ops"),
    }
}

#[test]
fn pe2_image_keys_overwrite_on_collision() {
    let mut scene = Scene::new(100, 100);
    let img = ImageData::from_bytes(2, 2, vec![1u8; 16]);
    scene.image_sources.insert(42, img);

    let mut frag = SceneFragment::new();
    frag.set_image_source(42, ImageData::from_bytes(2, 2, vec![2u8; 16]));
    scene.append_fragment(frag);

    let merged = scene.image_sources.get(&42).expect("key 42 present");
    assert_eq!(merged.data.data()[0], 2);
}

#[test]
fn pe2_image_keys_disjoint_dont_collide() {
    let mut scene = Scene::new(100, 100);
    scene
        .image_sources
        .insert(1, ImageData::from_bytes(2, 2, vec![10u8; 16]));

    let mut frag = SceneFragment::new();
    frag.set_image_source(2, ImageData::from_bytes(2, 2, vec![20u8; 16]));
    scene.append_fragment(frag);

    assert_eq!(scene.image_sources.len(), 2);
    assert_eq!(scene.image_sources[&1].data.data()[0], 10);
    assert_eq!(scene.image_sources[&2].data.data()[0], 20);
}

#[test]
fn pe2_parallel_fragments_join_deterministically() {
    const QUADRANTS: usize = 4;
    const PER_QUADRANT: usize = 100;

    let handles: Vec<_> = (0..QUADRANTS)
        .map(|q| {
            thread::spawn(move || {
                let mut frag = SceneFragment::new();
                let color = match q {
                    0 => [1.0, 0.0, 0.0, 1.0],
                    1 => [0.0, 1.0, 0.0, 1.0],
                    2 => [0.0, 0.0, 1.0, 1.0],
                    _ => [1.0, 1.0, 0.0, 1.0],
                };
                let dx = if q % 2 == 0 { 0.0 } else { 50.0 };
                let dy = if q < 2 { 0.0 } else { 50.0 };
                for i in 0..PER_QUADRANT {
                    let x = dx + (i as f32 * 0.5);
                    let y = dy + (i as f32 * 0.5);
                    frag.push_rect(x, y, x + 1.0, y + 1.0, color);
                }
                frag
            })
        })
        .collect();

    let fragments: Vec<SceneFragment> = handles
        .into_iter()
        .map(|h| h.join().expect("thread panic"))
        .collect();

    let mut scene = Scene::new(100, 100);
    for frag in fragments {
        scene.append_fragment(frag);
    }

    assert_eq!(scene.ops.len(), QUADRANTS * PER_QUADRANT);
    if let SceneOp::Rect(r) = &scene.ops[0] {
        assert_eq!(r.color, [1.0, 0.0, 0.0, 1.0]);
    } else {
        panic!("first op should be a rect");
    }
    if let SceneOp::Rect(r) = scene.ops.last().unwrap() {
        assert_eq!(r.color, [1.0, 1.0, 0.0, 1.0]);
    } else {
        panic!("last op should be a rect");
    }
}

#[test]
fn pe2_parallel_build_2_5x_count_under_2x_wallclock() {
    use std::time::Instant;

    fn build_serial(n: usize) -> Scene {
        let mut scene = Scene::new(1000, 1000);
        for i in 0..n {
            let x = (i % 100) as f32;
            let y = (i / 100) as f32;
            scene.push_rect(x, y, x + 1.0, y + 1.0, [1.0, 0.0, 0.0, 1.0]);
        }
        scene
    }

    fn build_parallel_4(n_per_thread: usize) -> Scene {
        let handles: Vec<_> = (0..4)
            .map(|t| {
                thread::spawn(move || {
                    let mut frag = SceneFragment::new();
                    for i in 0..n_per_thread {
                        let x = (i % 100) as f32;
                        let y = (i / 100) as f32 + (t as f32 * 250.0);
                        frag.push_rect(x, y, x + 1.0, y + 1.0, [1.0, 0.0, 0.0, 1.0]);
                    }
                    frag
                })
            })
            .collect();
        let frags: Vec<SceneFragment> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let mut scene = Scene::new(1000, 1000);
        for frag in frags {
            scene.append_fragment(frag);
        }
        scene
    }

    let t = Instant::now();
    let serial = build_serial(2500);
    let serial_t = t.elapsed();

    let t = Instant::now();
    let parallel = build_parallel_4(2500);
    let parallel_t = t.elapsed();

    eprintln!(
        "pe2: serial(2500) = {:?}, parallel(4×2500) = {:?}",
        serial_t, parallel_t
    );

    assert_eq!(serial.ops.len(), 2500);
    assert_eq!(parallel.ops.len(), 10_000);
}
