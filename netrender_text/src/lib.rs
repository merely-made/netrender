use netrender::{FontBlob, FontRegistry, Glyph, Scene};
use parley::{Layout, PositionedLayoutItem};

pub fn push_layout(scene: &mut Scene, layout: &Layout<[f32; 4]>, origin: [f32; 2]) {
    let mut registry = FontRegistry::new();
    push_layout_with_registry(scene, &mut registry, layout, origin);
}

pub fn push_layout_with_registry(
    scene: &mut Scene,
    registry: &mut FontRegistry,
    layout: &Layout<[f32; 4]>,
    origin: [f32; 2],
) {
    push_layout_with_inline_boxes(scene, registry, layout, origin, |_| {});
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InlineBoxPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub id: u64,
}

pub fn push_layout_with_inline_boxes(
    scene: &mut Scene,
    registry: &mut FontRegistry,
    layout: &Layout<[f32; 4]>,
    origin: [f32; 2],
    mut on_inline_box: impl FnMut(InlineBoxPlacement),
) {
    for line in layout.lines() {
        for item in line.items() {
            match item {
                PositionedLayoutItem::GlyphRun(glyph_run) => {
                    emit_glyph_run(scene, registry, &glyph_run, origin);
                }
                PositionedLayoutItem::InlineBox(box_) => {
                    on_inline_box(InlineBoxPlacement {
                        x: origin[0] + box_.x,
                        y: origin[1] + box_.y,
                        width: box_.width,
                        height: box_.height,
                        id: box_.id,
                    });
                }
            }
        }
    }
}

fn emit_glyph_run(
    scene: &mut Scene,
    registry: &mut FontRegistry,
    glyph_run: &parley::layout::GlyphRun<'_, [f32; 4]>,
    origin: [f32; 2],
) {
    let run = glyph_run.run();
    let font_data = run.font();
    let font_id = registry.intern(
        scene,
        FontBlob {
            data: font_data.data.clone(),
            index: font_data.index,
        },
    );

    let style = glyph_run.style();
    let color = style.brush;
    let font_size = run.font_size();
    let metrics = run.font_metrics();

    let run_x0 = origin[0] + glyph_run.offset();
    let run_x1 = run_x0 + glyph_run.advance();
    let baseline_y = origin[1] + glyph_run.baseline();

    if let Some(underline) = &style.underline {
        let offset = underline.offset.unwrap_or(metrics.underline_offset);
        let thickness = underline.size.unwrap_or(metrics.underline_size);
        let y_top = baseline_y - offset;
        let y_bot = y_top + thickness;
        scene.push_rect(run_x0, y_top, run_x1, y_bot, underline.brush);
    }

    let glyphs: Vec<Glyph> = glyph_run
        .positioned_glyphs()
        .map(|g| Glyph {
            id: g.id,
            x: origin[0] + g.x,
            y: origin[1] + g.y,
        })
        .collect();

    if !glyphs.is_empty() {
        scene.push_glyph_run(font_id, font_size, glyphs, color);
    }

    if let Some(strikethrough) = &style.strikethrough {
        let offset = strikethrough.offset.unwrap_or(metrics.strikethrough_offset);
        let thickness = strikethrough.size.unwrap_or(metrics.strikethrough_size);
        let y_top = baseline_y - offset;
        let y_bot = y_top + thickness;
        scene.push_rect(run_x0, y_top, run_x1, y_bot, strikethrough.brush);
    }
}

pub fn selection_rects<B: parley::style::Brush>(
    layout: &parley::Layout<B>,
    range: core::ops::Range<usize>,
) -> Vec<[f32; 4]> {
    use parley::{Affinity, Cursor, Selection};
    if range.start >= range.end {
        return Vec::new();
    }
    let anchor = Cursor::from_byte_index(layout, range.start, Affinity::Downstream);
    let focus = Cursor::from_byte_index(layout, range.end, Affinity::Upstream);
    Selection::new(anchor, focus)
        .geometry(layout)
        .into_iter()
        .map(|(bb, _line_idx)| [bb.x0 as f32, bb.y0 as f32, bb.x1 as f32, bb.y1 as f32])
        .collect()
}

pub fn caret_rect<B: parley::style::Brush>(
    layout: &parley::Layout<B>,
    byte_index: usize,
    affinity: parley::Affinity,
    width: f32,
) -> [f32; 4] {
    use parley::Cursor;
    let cursor = Cursor::from_byte_index(layout, byte_index, affinity);
    let bb = cursor.geometry(layout, width);
    [bb.x0 as f32, bb.y0 as f32, bb.x1 as f32, bb.y1 as f32]
}

pub use parley;
