mod admission;
#[cfg(test)]
mod admission_tests;

use crate::scene::{FontBlob, Scene, SceneGlyphRun};
use std::{collections::HashMap, ops::RangeInclusive};
use vello_sparse_common::{kurbo::Affine, peniko::FontData};
use vello_sparse_text::{
    AtlasCacher, GlyphPrepCache, GlyphRenderError, GlyphRenderer, GlyphRun, GlyphRunBackend,
    GlyphRunBuilder,
};

#[derive(Debug, Clone, Copy)]
pub struct SparseTextLimits {
    pub max_fonts: usize,
    pub max_font_bytes: usize,
    pub max_glyphs: usize,
    pub max_cached_glyphs: usize,
    pub max_outline_segments: usize,
    pub max_cached_outline_segments: usize,
    pub max_variation_axes: usize,
    pub max_font_size: f32,
    pub max_cache_frames: u32,
}
impl Default for SparseTextLimits {
    fn default() -> Self {
        Self {
            max_fonts: 32,
            max_font_bytes: 64 * 1024 * 1024,
            max_glyphs: 16_384,
            max_cached_glyphs: 4096,
            max_outline_segments: 1_000_000,
            max_cached_outline_segments: 2_000_000,
            max_variation_axes: 64,
            max_font_size: 1024.0,
            max_cache_frames: 4096,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SparseTextStats {
    pub font_count: usize,
    pub font_bytes: usize,
    pub cached_glyphs: usize,
    pub cached_outline_segments: usize,
    pub prepared_glyphs: u64,
    pub culled_glyphs: u64,
    pub cache_resets: u64,
    pub cache_frames: u32,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
struct FontKey {
    blob: u64,
    index: u32,
}
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct OutlineKey {
    font: FontKey,
    glyph: u32,
    coords: Vec<i16>,
}
#[derive(Debug, Clone)]
struct OutlineRecord {
    segments: usize,
    bounds: Option<[f32; 4]>,
}

#[cfg(test)]
thread_local! { static ADMISSION_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
thread_local! { static CULL_DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

pub(super) struct PreparedRun {
    pub font: FontData,
    pub coords: Vec<i16>,
    pub visible: Option<Vec<u32>>,
}

pub(super) struct TextPlan {
    pub runs: HashMap<usize, PreparedRun>,
    fonts: HashMap<FontKey, FontBlob>,
    outlines: HashMap<OutlineKey, OutlineRecord>,
    reset: bool,
    prepared: u64,
    culled: u64,
}

pub(super) struct TextState {
    limits: SparseTextLimits,
    fonts: HashMap<FontKey, FontBlob>,
    outlines: HashMap<OutlineKey, OutlineRecord>,
    cache: GlyphPrepCache,
    frames: u32,
    prepared: u64,
    culled: u64,
    resets: u64,
}
impl TextState {
    pub fn new(limits: SparseTextLimits) -> Self {
        Self {
            limits,
            fonts: HashMap::new(),
            outlines: HashMap::new(),
            cache: GlyphPrepCache::default(),
            frames: 0,
            prepared: 0,
            culled: 0,
            resets: 0,
        }
    }
    pub fn stats(&self) -> SparseTextStats {
        SparseTextStats {
            font_count: self.fonts.len(),
            font_bytes: font_bytes(&self.fonts),
            cached_glyphs: self.outlines.len(),
            cached_outline_segments: segments(&self.outlines),
            prepared_glyphs: self.prepared,
            culled_glyphs: self.culled,
            cache_resets: self.resets,
            cache_frames: self.frames,
        }
    }
    pub fn clear(&mut self) {
        self.cache = GlyphPrepCache::default();
        self.fonts = HashMap::new();
        self.outlines = HashMap::new();
        self.frames = 0;
        self.resets = self.resets.saturating_add(1);
    }

    pub fn commit(&mut self, plan: &TextPlan) {
        if plan.reset {
            self.clear();
        }
        self.fonts = plan.fonts.clone();
        self.outlines = plan.outlines.clone();
        self.prepared = self.prepared.saturating_add(plan.prepared);
        self.culled = self.culled.saturating_add(plan.culled);
        self.frames += 1;
    }
    pub fn maintain(&mut self) {
        self.cache.maintain();
    }
    pub fn draw<R: GlyphRenderer>(
        &mut self,
        renderer: &mut R,
        scene: &Scene,
        run: &SceneGlyphRun,
        prepared: &PreparedRun,
    ) -> Result<(), GlyphRenderError> {
        let m = &scene.transforms[run.transform_id as usize].m;
        let world = Affine::new([
            m[0] as f64,
            m[1] as f64,
            m[4] as f64,
            m[5] as f64,
            m[12] as f64,
            m[13] as f64,
        ]);
        let builder = GlyphRunBuilder::new(
            prepared.font.clone(),
            world,
            Affine::IDENTITY,
            OutlineBackend {
                renderer,
                cache: &mut self.cache,
            },
        )
        .font_size(run.font_size)
        .hint(false)
        .atlas_cache(false)
        .normalized_coords(&prepared.coords);
        let glyph = |g: &crate::scene::Glyph| vello_sparse_text::Glyph {
            id: g.id,
            x: g.x,
            y: g.y,
        };
        match &prepared.visible {
            None => builder.fill_glyphs(run.glyphs.iter().map(glyph)),
            Some(kept) => {
                builder.fill_glyphs(kept.iter().map(|&index| glyph(&run.glyphs[index as usize])))
            }
        }
    }
}

fn font_bytes(fonts: &HashMap<FontKey, FontBlob>) -> usize {
    fonts.values().fold(0usize, |sum, font| {
        sum.saturating_add(font.data.as_ref().len())
    })
}
fn segments(outlines: &HashMap<OutlineKey, OutlineRecord>) -> usize {
    outlines
        .values()
        .fold(0usize, |sum, record| sum.saturating_add(record.segments))
}

struct OutlineBackend<'a, R> {
    renderer: &'a mut R,
    cache: &'a mut GlyphPrepCache,
}
impl<'a, R: GlyphRenderer> GlyphRunBackend<'a> for OutlineBackend<'a, R> {
    fn atlas_cache(self, _enabled: bool) -> Self {
        self
    }
    fn fill_glyphs<G: Iterator<Item = vello_sparse_text::Glyph> + Clone>(
        self,
        run: GlyphRun<'a>,
        glyphs: G,
    ) -> Result<(), GlyphRenderError> {
        run.build(glyphs, self.cache.as_mut(), AtlasCacher::Disabled)
            .fill_glyphs(self.renderer)
    }
    fn stroke_glyphs<G: Iterator<Item = vello_sparse_text::Glyph> + Clone>(
        self,
        run: GlyphRun<'a>,
        glyphs: G,
    ) -> Result<(), GlyphRenderError> {
        run.build(glyphs, self.cache.as_mut(), AtlasCacher::Disabled)
            .stroke_glyphs(self.renderer)
    }
    fn render_decoration<G: Iterator<Item = vello_sparse_text::Glyph> + Clone>(
        self,
        run: GlyphRun<'a>,
        glyphs: G,
        x_range: RangeInclusive<f32>,
        baseline_y: f32,
        offset: f32,
        size: f32,
        buffer: f32,
    ) {
        run.build(glyphs, self.cache.as_mut(), AtlasCacher::Disabled)
            .render_decoration(x_range, baseline_y, offset, size, buffer, self.renderer);
    }
}
