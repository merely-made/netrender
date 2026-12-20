use super::super::{SparseSessionError, budget, validate};
use super::{
    FontKey, OutlineKey, OutlineRecord, PreparedRun, SparseTextLimits, TextPlan, TextState,
    font_bytes, segments,
};
#[cfg(test)]
use super::{ADMISSION_CALLS, CULL_DISABLED};
use crate::scene::{FontBlob, NO_CLIP, Scene, SceneGlyphRun, SceneOp};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::Size,
    outline::{DrawSettings, OutlinePen},
    raw::TableProvider,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use vello_sparse_common::{
    kurbo::{Affine, Point},
    peniko::FontData,
};

struct AdmittedFace<'a> {
    font: FontRef<'a>,
    upem: u16,
    glyph_count: u32,
}

fn admit_face<'a>(
    blob: &'a FontBlob,
    limits: SparseTextLimits,
    op_index: usize,
    font_id: u32,
) -> Result<AdmittedFace<'a>, SparseSessionError> {
    #[cfg(test)]
    ADMISSION_CALLS.with(|calls| calls.set(calls.get() + 1));
    let font_error = |reason| SparseSessionError::InvalidFont {
        op_index,
        font_id,
        reason,
    };
    let font = FontRef::from_index(blob.data.as_ref(), blob.index)
        .map_err(|_| font_error("invalid font bytes or collection index"))?;
    let upem = font
        .head()
        .map_err(|_| font_error("missing or malformed head table"))?
        .units_per_em();
    if !(16..=16_384).contains(&upem) {
        return Err(font_error(
            "units per em must be within the OpenType range 16..16384",
        ));
    }
    let glyph_count = font
        .maxp()
        .map_err(|_| font_error("missing or malformed maxp table"))?
        .num_glyphs() as u32;
    for tag in [
        *b"COLR", *b"CPAL", *b"CBDT", *b"CBLC", *b"EBDT", *b"EBLC", *b"sbix", *b"SVG ", *b"bdat",
        *b"bloc",
    ] {
        if font.table_data(skrifa::Tag::new(&tag)).is_some() {
            return Err(font_error(
                "color, bitmap and SVG font tables are not admitted by outline text sessions",
            ));
        }
    }
    budget(
        "font variation axes",
        font.axes().len(),
        limits.max_variation_axes,
    )?;
    if font.outline_glyphs().format().is_none() {
        return Err(font_error("font has no supported outlines"));
    }
    Ok(AdmittedFace {
        font,
        upem,
        glyph_count,
    })
}

fn cull_rect(scene: &Scene, run: &SceneGlyphRun) -> [f64; 4] {
    let mut rect = [
        0.0,
        0.0,
        scene.viewport_width as f64,
        scene.viewport_height as f64,
    ];
    if run.clip_rect != NO_CLIP {
        rect[0] = rect[0].max(run.clip_rect[0] as f64);
        rect[1] = rect[1].max(run.clip_rect[1] as f64);
        rect[2] = rect[2].min(run.clip_rect[2] as f64);
        rect[3] = rect[3].min(run.clip_rect[3] as f64);
    }
    rect
}

fn may_touch(transform: Affine, bounds: Option<[f32; 4]>, rect: [f64; 4]) -> bool {
    let Some(b) = bounds else {
        return false;
    };
    let mut extent = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for (x, y) in [(b[0], b[1]), (b[0], b[3]), (b[2], b[1]), (b[2], b[3])] {
        let p = transform * Point::new(x as f64, y as f64);
        extent[0] = extent[0].min(p.x);
        extent[1] = extent[1].min(p.y);
        extent[2] = extent[2].max(p.x);
        extent[3] = extent[3].max(p.y);
    }
    let margin = 2.0 + extent.iter().fold(0.0_f64, |m, v| m.max(v.abs())) * 1e-6;
    !(extent[2] + margin < rect[0]
        || extent[0] - margin > rect[2]
        || extent[3] + margin < rect[1]
        || extent[1] - margin > rect[3])
}

impl TextState {
    pub fn plan(&self, scene: &Scene) -> Result<TextPlan, SparseSessionError> {
        let limits = self.limits;
        if !limits.max_font_size.is_finite()
            || limits.max_font_size <= 0.0
            || limits.max_cache_frames == 0
            || limits.max_cache_frames == u32::MAX
        {
            return Err(SparseSessionError::InvalidScene {
                op_index: None,
                reason: "invalid text size/cache epoch limit",
            });
        }
        let mut fonts: HashMap<FontKey, FontBlob> = HashMap::new();
        let mut identities = HashMap::new();
        for prior in self.fonts.values() {
            identities
                .entry(prior.data.id())
                .or_insert_with(|| prior.data.clone().into_raw_parts().0);
        }
        let mut checked_backings = HashSet::new();
        let mut faces = HashMap::new();
        let mut outlines = HashMap::new();
        let mut runs = HashMap::new();
        let mut glyphs = 0usize;
        let mut frame_segments = 0usize;
        let mut prepared = 0u64;
        let mut culled = 0u64;
        for (op_index, op) in scene.ops.iter().enumerate() {
            let SceneOp::GlyphRun(run) = op else {
                continue;
            };
            let font_error = |reason| SparseSessionError::InvalidFont {
                op_index,
                font_id: run.font_id,
                reason,
            };
            let glyph_error = |glyph_id, reason| SparseSessionError::InvalidGlyph {
                op_index,
                glyph_id,
                reason,
            };
            if run.font_size > limits.max_font_size {
                return Err(SparseSessionError::InvalidScene {
                    op_index: Some(op_index),
                    reason: "font size exceeds text session limit",
                });
            }
            glyphs = glyphs
                .checked_add(run.glyphs.len())
                .ok_or_else(|| font_error("glyph count overflow"))?;
            budget("positioned glyphs", glyphs, limits.max_glyphs)?;
            let blob = scene
                .fonts
                .get(run.font_id as usize)
                .filter(|_| run.font_id != 0)
                .ok_or_else(|| font_error("missing font palette entry"))?;
            let key = FontKey {
                blob: blob.data.id(),
                index: blob.index,
            };
            let backing = blob.data.clone().into_raw_parts().0;
            let allocation = Arc::as_ptr(&backing) as *const () as usize;
            if checked_backings.insert((key.blob, allocation)) {
                if let Some(prior) = identities.get(&key.blob) {
                    if !Arc::ptr_eq(prior, &backing)
                        && prior.as_ref().as_ref() != backing.as_ref().as_ref()
                    {
                        return Err(font_error("font blob identity reused with different bytes"));
                    }
                } else {
                    identities.insert(key.blob, backing);
                }
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = fonts.entry(key) {
                entry.insert(blob.clone());
                budget("text font count", fonts.len(), limits.max_fonts)?;
                budget("text font bytes", font_bytes(&fonts), limits.max_font_bytes)?;
            }
            let face_key = (allocation, blob.index);
            if let std::collections::hash_map::Entry::Vacant(entry) = faces.entry(face_key) {
                entry.insert(admit_face(blob, limits, op_index, run.font_id)?);
            }
            let face = &faces[&face_key];
            let font = &face.font;
            let upem = face.upem;
            let glyph_count = face.glyph_count;
            let settings: Vec<(&str, f32)> = run
                .font_axis_values
                .iter()
                .map(|(tag, value)| {
                    (
                        std::str::from_utf8(tag)
                            .expect("axis tags validated before resource preflight"),
                        *value,
                    )
                })
                .collect();
            let axes = font.axes();
            let location = axes.location(settings);
            let coords: Vec<i16> = location.coords().iter().map(|v| v.to_bits()).collect();
            let collection = font.outline_glyphs();
            let m = &scene.transforms[run.transform_id as usize].m;
            let world = Affine::new([
                m[0] as f64,
                m[1] as f64,
                m[4] as f64,
                m[5] as f64,
                m[12] as f64,
                m[13] as f64,
            ]);
            if m[..2]
                .iter()
                .chain(&m[4..6])
                .any(|scale| !(run.font_size * *scale).is_finite())
            {
                return Err(font_error(
                    "transformed font size exceeds sparse precision/range",
                ));
            }
            let rect = cull_rect(scene, run);
            let mut visible: Option<Vec<u32>> = None;
            for (glyph_index, glyph) in run.glyphs.iter().enumerate() {
                if glyph.id >= glyph_count {
                    return Err(glyph_error(glyph.id, "glyph id is outside the font"));
                }
                let outline_key = OutlineKey {
                    font: key,
                    glyph: glyph.id,
                    coords: coords.clone(),
                };
                if !outlines.contains_key(&outline_key) {
                    let record = if let Some(record) = self.outlines.get(&outline_key) {
                        record.clone()
                    } else {
                        let outline = collection.get(GlyphId::new(glyph.id)).ok_or_else(|| {
                            glyph_error(glyph.id, "missing or malformed glyph outline")
                        })?;
                        let mut pen = CountingPen::default();
                        draw_outline(
                            &outline,
                            DrawSettings::unhinted(Size::new(upem as f32), location.coords()),
                            &mut pen,
                        )
                        .map_err(|_| glyph_error(glyph.id, "glyph outline failed validation"))?;
                        if !pen.finite {
                            return Err(glyph_error(glyph.id, "non-finite outline coordinates"));
                        }
                        prepared = prepared.saturating_add(1);
                        OutlineRecord {
                            segments: pen.segments,
                            bounds: pen.bounds,
                        }
                    };
                    outlines.insert(outline_key.clone(), record);
                    budget(
                        "text glyph variants",
                        outlines.len(),
                        limits.max_cached_glyphs,
                    )?;
                    budget(
                        "text cached outline segments",
                        segments(&outlines),
                        limits.max_cached_outline_segments,
                    )?;
                }
                frame_segments = frame_segments
                    .checked_add(outlines[&outline_key].segments)
                    .ok_or_else(|| glyph_error(glyph.id, "frame outline segment count overflow"))?;
                budget(
                    "text frame outline segments",
                    frame_segments,
                    limits.max_outline_segments,
                )?;
                let transform = world
                    * Affine::translate((glyph.x as f64, glyph.y as f64))
                    * Affine::scale_non_uniform(
                        run.font_size as f64 / upem as f64,
                        -(run.font_size as f64 / upem as f64),
                    );
                if !validate::safe_affine(transform)
                    || outlines[&outline_key].bounds.is_some_and(|bounds| {
                        [
                            (bounds[0], bounds[1]),
                            (bounds[0], bounds[3]),
                            (bounds[2], bounds[1]),
                            (bounds[2], bounds[3]),
                        ]
                        .into_iter()
                        .any(|(x, y)| {
                            let point = transform * Point::new(x as f64, y as f64);
                            !(point.x as f32).is_finite() || !(point.y as f32).is_finite()
                        })
                    })
                {
                    return Err(glyph_error(
                        glyph.id,
                        "derived glyph transform exceeds sparse precision/range",
                    ));
                }
                let touches = may_touch(transform, outlines[&outline_key].bounds, rect);
                #[cfg(test)]
                let touches = touches || CULL_DISABLED.with(|off| off.get());
                match (&mut visible, touches) {
                    (Some(kept), true) => kept.push(glyph_index as u32),
                    (None, false) => visible = Some((0..glyph_index as u32).collect()),
                    _ => {}
                }
            }
            culled = culled.saturating_add(
                visible
                    .as_ref()
                    .map_or(0, |kept| (run.glyphs.len() - kept.len()) as u64),
            );
            runs.insert(
                op_index,
                PreparedRun {
                    font: FontData {
                        data: blob.data.clone(),
                        index: blob.index,
                    },
                    coords,
                    visible,
                },
            );
        }
        let mut union_fonts = self.fonts.clone();
        union_fonts.extend(fonts.clone());
        let mut union_outlines = self.outlines.clone();
        union_outlines.extend(outlines.clone());
        let reset = self.frames >= limits.max_cache_frames
            || union_fonts.len() > limits.max_fonts
            || font_bytes(&union_fonts) > limits.max_font_bytes
            || union_outlines.len() > limits.max_cached_glyphs
            || segments(&union_outlines) > limits.max_cached_outline_segments;
        if !reset {
            fonts = union_fonts;
            outlines = union_outlines;
        }
        Ok(TextPlan {
            runs,
            fonts,
            outlines,
            reset,
            prepared,
            culled,
        })
    }
}

struct CountingPen {
    segments: usize,
    bounds: Option<[f32; 4]>,
    finite: bool,
}
impl Default for CountingPen {
    fn default() -> Self {
        Self {
            segments: 0,
            bounds: None,
            finite: true,
        }
    }
}
impl CountingPen {
    fn point(&mut self, x: f32, y: f32) {
        self.finite &= x.is_finite() && y.is_finite();
        let b = self.bounds.get_or_insert([x, y, x, y]);
        b[0] = b[0].min(x);
        b[1] = b[1].min(y);
        b[2] = b[2].max(x);
        b[3] = b[3].max(y);
    }
    fn segment(&mut self) {
        self.segments = self.segments.saturating_add(1);
    }
}
fn draw_outline(
    outline: &skrifa::outline::OutlineGlyph<'_>,
    settings: DrawSettings<'_>,
    pen: &mut impl OutlinePen,
) -> Result<skrifa::outline::AdjustedMetrics, skrifa::outline::DrawError> {
    use skrifa::outline::pen::PathElement;
    let mut elements = Vec::<PathElement>::new();
    let metrics = outline.draw(settings, &mut elements)?;
    for element in elements {
        match element {
            PathElement::MoveTo { x, y } => pen.move_to(x, y),
            PathElement::LineTo { x, y } => pen.line_to(x, y),
            PathElement::QuadTo { cx0, cy0, x, y } => pen.quad_to(cx0, cy0, x, y),
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => pen.curve_to(cx0, cy0, cx1, cy1, x, y),
            PathElement::Close => pen.close(),
        }
    }
    Ok(metrics)
}
impl OutlinePen for CountingPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.segment();
        self.point(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.segment();
        self.point(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.segment();
        self.point(cx, cy);
        self.point(x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.segment();
        self.point(a, b);
        self.point(c, d);
        self.point(x, y);
    }
    fn close(&mut self) {
        self.segment();
    }
}
