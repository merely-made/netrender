use std::sync::Arc;

use netrender::{hit_test_topmost, FontBlob, Glyph, Scene};
use netrender::peniko::Blob;

fn try_load_system_font() -> Option<Vec<u8>> {
    let candidates = [
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "/Library/Fonts/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            return Some(bytes);
        }
    }
    None
}

fn glyph_id_for_char(bytes: &[u8], ch: char) -> Option<u32> {
    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::new(bytes).ok()?;
    let cmap = font.charmap();
    Some(cmap.map(ch as u32)?.to_u32())
}

#[test]
fn pr1_lowercase_g_descender_hits_under_real_metrics() {
    let Some(font_bytes) = try_load_system_font() else {
        eprintln!("pr1: no system font; skipping");
        return;
    };

    let Some(g_id) = glyph_id_for_char(&font_bytes, 'g') else {
        eprintln!("pr1: 'g' not in font's cmap; skipping");
        return;
    };

    let mut scene = Scene::new(200, 100);
    let font_id = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(font_bytes.clone())),
        index: 0,
    });

    scene.push_glyph_run(
        font_id,
        32.0,
        vec![Glyph {
            id: g_id,
            x: 50.0,
            y: 50.0,
        }],
        [1.0, 1.0, 1.0, 1.0],
    );

    let center = hit_test_topmost(&scene, [55.0, 40.0]);
    assert!(
        center.and_then(|h| h.glyph_index) == Some(0),
        "center of 'g' hits glyph 0 (got {center:?})"
    );

    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::new(&font_bytes).expect("font parses");
    let metrics = font.glyph_metrics(
        skrifa::instance::Size::new(32.0),
        skrifa::instance::LocationRef::default(),
    );
    let bounds = metrics
        .bounds(skrifa::GlyphId::new(g_id))
        .expect("'g' has bounds in this font");
    let descender_screen_y = 50.0 - bounds.y_min;
    let em_box_descender_y = 50.0 + 32.0 * 0.25;
    if descender_screen_y <= em_box_descender_y + 1.0 {
        eprintln!(
            "pr1: this font's 'g' descender ({:.1}) doesn't reach past em-box ({:.1}); skipping discriminator",
            descender_screen_y, em_box_descender_y
        );
        return;
    }
    let probe_y = (descender_screen_y - 1.0).max(em_box_descender_y + 1.0);
    let probe_x = 50.0 + (bounds.x_min + bounds.x_max) * 0.5;
    let descender = hit_test_topmost(&scene, [probe_x, probe_y]);
    assert!(
        descender.and_then(|h| h.glyph_index) == Some(0),
        "deep-descender point ({:.1}, {:.1}) hits 'g' under real metrics \
         (em-box bottom was {:.1}, real descender at {:.1}); got {descender:?}",
        probe_x,
        probe_y,
        em_box_descender_y,
        descender_screen_y,
    );
}

#[test]
fn pr1_above_glyph_top_misses() {
    let Some(font_bytes) = try_load_system_font() else {
        return;
    };
    let Some(g_id) = glyph_id_for_char(&font_bytes, 'A') else {
        return;
    };

    let mut scene = Scene::new(200, 100);
    let font_id = scene.push_font(FontBlob {
        data: Blob::new(Arc::new(font_bytes)),
        index: 0,
    });
    scene.push_glyph_run(
        font_id,
        32.0,
        vec![Glyph {
            id: g_id,
            x: 50.0,
            y: 50.0,
        }],
        [1.0, 1.0, 1.0, 1.0],
    );

    let above = hit_test_topmost(&scene, [55.0, 5.0]);
    assert!(
        above.is_none() || above.and_then(|h| h.glyph_index).is_none(),
        "point above the glyph misses (got {above:?})"
    );
}

#[test]
fn pr1_sentinel_font_falls_back_to_em_box() {
    use netrender::scene::{SceneGlyphRun, SceneOp, NO_CLIP, SHARP_CLIP};

    let mut scene = Scene::new(200, 100);
    scene.ops.push(SceneOp::GlyphRun(SceneGlyphRun {
        font_id: 0,
        font_size: 32.0,
        glyphs: vec![Glyph {
            id: 0,
            x: 50.0,
            y: 50.0,
        }],
        color: [1.0, 1.0, 1.0, 1.0],
        transform_id: 0,
        clip_rect: NO_CLIP,
        clip_corner_radii: SHARP_CLIP,
        font_axis_values: Vec::new(),
    }));

    let hit = hit_test_topmost(&scene, [60.0, 40.0]);
    assert!(
        hit.is_some(),
        "sentinel font falls back to em-box path; (60, 40) hits"
    );

    let miss = hit_test_topmost(&scene, [60.0, 70.0]);
    assert!(
        miss.is_none() || miss.and_then(|h| h.glyph_index).is_none(),
        "sentinel font em-box does not extend below y=58 (got {miss:?})"
    );
}
