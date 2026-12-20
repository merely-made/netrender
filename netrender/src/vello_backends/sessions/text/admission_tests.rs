use super::super::SparseSessionError;
use super::{ADMISSION_CALLS, CULL_DISABLED, SparseTextLimits, TextState};
use crate::{
    Glyph,
    peniko::Blob,
    scene::{FontBlob, NO_CLIP, Scene, SceneOp},
};
use skrifa::{FontRef, MetadataProvider};
use std::sync::Arc;

const BOX_FONT: &[u8] =
    include_bytes!("../../../../tests/fixtures/vb3_fonts/variabletest_box.ttf");
fn fixture() -> Scene {
    let mut scene = Scene::new(128, 128);
    let id = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(BOX_FONT.to_vec())),
        index: 0,
    });
    let glyph = FontRef::new(BOX_FONT)
        .unwrap()
        .charmap()
        .map('A')
        .unwrap()
        .to_u32();
    for _ in 0..64 {
        scene.push_glyph_run(
            id,
            32.0,
            vec![Glyph {
                id: glyph,
                x: 8.0,
                y: 40.0,
            }],
            [1.0; 4],
        );
    }
    scene
}
#[test]
fn each_distinct_backing_and_face_is_admitted_once_per_frame() {
    let mut state = TextState::new(SparseTextLimits::default());
    let scene = fixture();
    ADMISSION_CALLS.with(|calls| calls.set(0));
    let plan = state.plan(&scene).unwrap();
    assert_eq!(plan.runs.len(), 64);
    assert_eq!(ADMISSION_CALLS.with(|calls| calls.get()), 1);
    state.commit(&plan);
    ADMISSION_CALLS.with(|calls| calls.set(0));
    let plan = state.plan(&scene).unwrap();
    assert_eq!(plan.prepared, 0);
    assert_eq!(
        ADMISSION_CALLS.with(|calls| calls.get()),
        1,
        "admission remains per frame rather than trusting a retained ID"
    );
}
fn set_font(scene: &mut Scene, data: Blob<u8>, index: u32) {
    scene.fonts[1] = FontBlob { data, index };
}
#[test]
fn shared_backing_with_different_ids_keeps_font_budget_accounting() {
    let mut scene = fixture();
    let backing = scene.fonts[1].data.clone().into_raw_parts().0;
    let other = scene.push_font(FontBlob {
        data: Blob::new(backing),
        index: 0,
    });
    if let SceneOp::GlyphRun(run) = &mut scene.ops[1] {
        run.font_id = other;
    }
    ADMISSION_CALLS.with(|n| n.set(0));
    let state = TextState::new(SparseTextLimits::default());
    let plan = state.plan(&scene).unwrap();
    assert_eq!(ADMISSION_CALLS.with(|n| n.get()), 1);
    assert_eq!(
        plan.fonts.len(),
        2,
        "shared backing must not collapse identity/face accounting"
    );
    let state = TextState::new(SparseTextLimits {
        max_fonts: 1,
        ..Default::default()
    });
    assert!(matches!(
        state.plan(&scene),
        Err(SparseSessionError::ResourceBudgetExceeded {
            resource: "text font count",
            ..
        })
    ));
}
#[test]
fn equal_bytes_in_different_backings_are_admitted_independently() {
    let mut scene = fixture();
    let id = scene.fonts[1].data.id();
    let alias = scene.push_font(FontBlob {
        data: Blob::from_raw_parts(Arc::new(BOX_FONT.to_vec()), id),
        index: 0,
    });
    if let SceneOp::GlyphRun(run) = &mut scene.ops[1] {
        run.font_id = alias;
    }
    ADMISSION_CALLS.with(|n| n.set(0));
    let plan = TextState::new(SparseTextLimits::default())
        .plan(&scene)
        .unwrap();
    assert_eq!(ADMISSION_CALLS.with(|n| n.get()), 2);
    assert_eq!(plan.fonts.len(), 1);
}
#[test]
fn collision_in_later_palette_alias_refuses_atomically_even_after_face_admission() {
    let mut state = TextState::new(SparseTextLimits::default());
    let mut scene = fixture();
    let plan = state.plan(&scene).unwrap();
    state.commit(&plan);
    let before = state.stats();
    let id = scene.fonts[1].data.id();
    let mut bytes = BOX_FONT.to_vec();
    bytes.push(0);
    let alias = scene.push_font(FontBlob {
        data: Blob::from_raw_parts(Arc::new(bytes), id),
        index: 0,
    });
    if let SceneOp::GlyphRun(run) = &mut scene.ops[63] {
        run.font_id = alias;
    }
    assert!(matches!(
        state.plan(&scene),
        Err(SparseSessionError::InvalidFont {
            op_index: 63,
            reason: "font blob identity reused with different bytes",
            ..
        })
    ));
    assert_eq!(state.stats(), before);
    let bad = scene.fonts[alias as usize].data.clone();
    set_font(&mut scene, bad, 0);
    assert!(matches!(
        state.plan(&scene),
        Err(SparseSessionError::InvalidFont {
            op_index: 0,
            reason: "font blob identity reused with different bytes",
            ..
        })
    ));
    assert_eq!(state.stats(), before);
}
#[test]
fn another_face_on_the_same_backing_is_not_a_cache_hit() {
    let mut scene = fixture();
    let alias = scene.push_font(FontBlob {
        data: scene.fonts[1].data.clone(),
        index: 1,
    });
    if let SceneOp::GlyphRun(run) = &mut scene.ops[1] {
        run.font_id = alias;
    }
    assert!(matches!(
        TextState::new(SparseTextLimits::default()).plan(&scene),
        Err(SparseSessionError::InvalidFont { op_index: 1, .. })
    ));
}
#[test]
fn cached_face_does_not_skip_later_glyph_and_transform_checks() {
    let mut scene = fixture();
    if let SceneOp::GlyphRun(run) = &mut scene.ops[63] {
        run.glyphs[0].id = u32::MAX;
    }
    assert!(matches!(
        TextState::new(SparseTextLimits::default()).plan(&scene),
        Err(SparseSessionError::InvalidGlyph { op_index: 63, .. })
    ));
    let mut scene = fixture();
    if let SceneOp::GlyphRun(run) = &mut scene.ops[63] {
        run.glyphs[0].x = f32::INFINITY;
    }
    assert!(matches!(
        TextState::new(SparseTextLimits::default()).plan(&scene),
        Err(SparseSessionError::InvalidGlyph { op_index: 63, .. })
    ));
}
#[test]
fn equal_identity_alias_is_compared_once_per_backing_with_retained_fonts() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counted(Arc<AtomicUsize>);
    impl AsRef<[u8]> for Counted {
        fn as_ref(&self) -> &[u8] {
            self.0.fetch_add(1, Ordering::Relaxed);
            BOX_FONT
        }
    }
    let mut scene = fixture();
    let calls = Arc::new(AtomicUsize::new(0));
    let alias = scene.push_font(FontBlob {
        data: Blob::from_raw_parts(Arc::new(Counted(calls.clone())), scene.fonts[1].data.id()),
        index: 0,
    });
    for (i, op) in scene.ops.iter_mut().enumerate() {
        if i % 2 == 1 {
            if let SceneOp::GlyphRun(run) = op {
                run.font_id = alias;
            }
        }
    }
    let mut state = TextState::new(SparseTextLimits::default());
    for _ in 0..2 {
        calls.store(0, Ordering::Relaxed);
        let plan = state.plan(&scene).unwrap();
        assert_eq!(
            calls.load(Ordering::Relaxed),
            2,
            "one byte comparison and one face parse, independent of run count"
        );
        state.commit(&plan);
    }
}
#[test]
fn collection_faces_on_one_backing_are_each_admitted_once() {
    let inter = include_bytes!("../../../../tests/fixtures/vb3_fonts/Inter.var.subset.ttf");
    let mut bytes = Vec::from(&b"ttcf\0\x01\0\0\0\0\0\x02\0\0\0\0\0\0\0\0"[..]);
    for (face, data) in [inter.as_slice(), BOX_FONT].into_iter().enumerate() {
        let start = bytes.len().next_multiple_of(4);
        bytes.resize(start, 0);
        bytes[12 + face * 4..16 + face * 4].copy_from_slice(&(start as u32).to_be_bytes());
        bytes.extend_from_slice(data);
        let count = u16::from_be_bytes(data[4..6].try_into().unwrap()) as usize;
        for table in 0..count {
            let record = 12 + table * 16;
            let offset =
                u32::from_be_bytes(data[record + 8..record + 12].try_into().unwrap()) as usize;
            bytes[start + record + 8..start + record + 12]
                .copy_from_slice(&((start + offset) as u32).to_be_bytes());
            if &data[record..record + 4] == b"head" {
                bytes[start + offset + 8..start + offset + 12].fill(0);
            }
        }
    }
    let mut scene = Scene::new(128, 128);
    let blob = Blob::new(Arc::new(bytes));
    for index in 0..2 {
        let font = FontRef::from_index(blob.as_ref(), index).unwrap();
        let glyph = font
            .charmap()
            .map(if index == 0 { 'a' } else { 'A' })
            .unwrap()
            .to_u32();
        let id = scene.push_font(FontBlob {
            data: blob.clone(),
            index,
        });
        for _ in 0..32 {
            scene.push_glyph_run(
                id,
                32.,
                vec![Glyph {
                    id: glyph,
                    x: 8.,
                    y: 40.,
                }],
                [1.; 4],
            );
        }
    }
    ADMISSION_CALLS.with(|n| n.set(0));
    let plan = TextState::new(SparseTextLimits::default())
        .plan(&scene)
        .unwrap();
    assert_eq!(ADMISSION_CALLS.with(|n| n.get()), 2);
    assert_eq!(plan.fonts.len(), 2);
}

const INTER: &[u8] = include_bytes!("../../../../tests/fixtures/vb3_fonts/Inter.var.subset.ttf");

fn glyph_of(font: &[u8], ch: char) -> u32 {
    FontRef::new(font)
        .unwrap()
        .charmap()
        .map(ch)
        .unwrap()
        .to_u32()
}

fn edge_scene() -> Scene {
    let mut scene = Scene::new(96, 72);
    let font = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(INTER.to_vec())),
        index: 0,
    });
    let ids: Vec<u32> = FontRef::new(INTER)
        .unwrap()
        .charmap()
        .mappings()
        .map(|(_, glyph)| glyph.to_u32())
        .filter(|&glyph| glyph != 0)
        .take(6)
        .collect();
    assert!(ids.len() >= 2);
    let grid = |size: f32, step: f32, phase: f32| {
        let mut glyphs = Vec::new();
        let mut y = -2.0 * size + phase;
        let mut n = 0;
        while y < 72.0 + 2.0 * size {
            let mut x = -2.0 * size + phase * 0.37;
            while x < 96.0 + 2.0 * size {
                glyphs.push(Glyph {
                    id: ids[n % ids.len()],
                    x,
                    y,
                });
                n += 1;
                x += step;
            }
            y += step * 0.83;
        }
        glyphs
    };
    scene.push_glyph_run(font, 23.0, grid(23.0, 13.37, 0.31), [0.9, 0.1, 0.2, 1.0]);
    scene.push_glyph_run(font, 3.5, grid(3.5, 2.71, 0.13), [0.2, 0.6, 0.3, 0.8]);
    scene.push_glyph_run_variable(
        font,
        41.0,
        grid(41.0, 19.9, 0.77),
        [0.1, 0.2, 0.6, 0.7],
        vec![(*b"wght", 900.0)],
    );
    let mut rotated = crate::scene::Transform::rotate_2d(0.41);
    rotated.m[12] = 30.25;
    rotated.m[13] = -12.5;
    let rotated = scene.push_transform(rotated);
    scene.push_glyph_run_full(
        font,
        17.0,
        grid(17.0, 11.1, 0.5),
        [0.5, 0.4, 0.1, 0.9],
        rotated,
        NO_CLIP,
        [0.0; 4],
    );
    scene.push_glyph_run_full(
        font,
        19.0,
        grid(19.0, 9.7, 0.21),
        [0.3, 0.3, 0.3, 0.6],
        0,
        [20.5, 30.25, 61.75, 50.5],
        [4.0, 0.0, 6.0, 2.0],
    );
    scene
}

#[test]
fn culling_runs_after_every_glyph_check() {
    let scene = edge_scene();
    let plan = TextState::new(SparseTextLimits::default())
        .plan(&scene)
        .unwrap();
    assert!(plan.culled > 0, "the fixture must exercise culling");
    let total: usize = scene
        .ops
        .iter()
        .filter_map(|op| match op {
            SceneOp::GlyphRun(run) => Some(run.glyphs.len()),
            _ => None,
        })
        .sum();
    assert!((plan.culled as usize) < total, "some glyphs remain visible");

    let mut bad = edge_scene();
    if let SceneOp::GlyphRun(run) = &mut bad.ops[0] {
        run.glyphs.push(Glyph {
            id: u32::MAX,
            x: -10_000.0,
            y: -10_000.0,
        });
    }
    assert!(matches!(
        TextState::new(SparseTextLimits::default()).plan(&bad),
        Err(SparseSessionError::InvalidGlyph {
            op_index: 0,
            glyph_id: u32::MAX,
            ..
        })
    ));

    for limits in [
        SparseTextLimits {
            max_glyphs: total - 1,
            ..Default::default()
        },
        SparseTextLimits {
            max_outline_segments: 1,
            ..Default::default()
        },
    ] {
        assert!(matches!(
            TextState::new(limits).plan(&scene),
            Err(SparseSessionError::ResourceBudgetExceeded { .. })
        ));
    }

    let mut away = Scene::new(32, 32);
    let font = away.push_font(FontBlob {
        data: Blob::new(Arc::new(INTER.to_vec())),
        index: 0,
    });
    away.push_glyph_run(
        font,
        20.0,
        vec![Glyph {
            id: glyph_of(INTER, 'a'),
            x: 500.0,
            y: 500.0,
        }],
        [1.0; 4],
    );
    let mut state = TextState::new(SparseTextLimits::default());
    let plan = state.plan(&away).unwrap();
    assert_eq!(plan.culled, 1);
    assert_eq!(plan.prepared, 1);
    assert_eq!(plan.runs[&0].visible.as_deref(), Some(&[][..]));
    state.commit(&plan);
    assert_eq!(state.stats().cached_glyphs, 1);
    assert_eq!(state.stats().culled_glyphs, 1);
}

#[cfg(feature = "vello-cpu")]
#[test]
fn culled_cpu_pixels_match_unculled_pixels_exactly() {
    use super::super::{CpuSession, SparseResourceLimits};
    let render = |disabled: bool| {
        CULL_DISABLED.with(|off| off.set(disabled));
        let pixels = CpuSession::new(SparseResourceLimits::default())
            .render(&edge_scene())
            .unwrap();
        CULL_DISABLED.with(|off| off.set(false));
        pixels.data_as_u8_slice().to_vec()
    };
    let reference = render(true);
    assert!(reference.iter().any(|&byte| byte != 0));
    assert!(reference == render(false), "culling changed pixels");
}
