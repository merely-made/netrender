use super::*;
use super::debug::dump_op;

impl Scene {
    pub fn new(viewport_width: u32, viewport_height: u32) -> Self {
        Self {
            viewport_width,
            viewport_height,
            ops: Vec::new(),
            fonts: vec![FontBlob {
                data: sentinel_blob(),
                index: 0,
            }],
            root_alpha: 1.0,
            root_blend_mode: SceneBlendMode::Normal,
            transforms: vec![Transform::IDENTITY],
            image_sources: HashMap::new(),
            compositor_surfaces: Vec::new(),
        }
    }

    pub fn push_transform(&mut self, t: Transform) -> u32 {
        let id = self.transforms.len() as u32;
        self.transforms.push(t);
        id
    }

    pub fn place_fragment(&mut self, id: crate::scene::FragmentId, transform: Transform) {
        let transform_id = if transform.m == Transform::IDENTITY.m {
            0
        } else {
            self.push_transform(transform)
        };
        self.ops
            .push(SceneOp::Fragment(ScenePlacedFragment { id, transform_id }));
    }

    pub fn push_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
        self.ops.push(SceneOp::Rect(SceneRect {
            x0,
            y0,
            x1,
            y1,
            color,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
        }));
    }

    pub fn push_rect_transformed(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        transform_id: u32,
    ) {
        self.ops.push(SceneOp::Rect(SceneRect {
            x0,
            y0,
            x1,
            y1,
            color,
            transform_id,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
        }));
    }

    pub fn push_rect_clipped(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
    ) {
        self.ops.push(SceneOp::Rect(SceneRect {
            x0,
            y0,
            x1,
            y1,
            color,
            transform_id,
            clip_rect,
            clip_corner_radii: SHARP_CLIP,
        }));
    }

    pub fn push_rect_clipped_rounded(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
        clip_corner_radii: [f32; 4],
    ) {
        self.ops.push(SceneOp::Rect(SceneRect {
            x0,
            y0,
            x1,
            y1,
            color,
            transform_id,
            clip_rect,
            clip_corner_radii,
        }));
    }

    pub fn set_image_source(&mut self, key: ImageKey, data: ImageData) {
        self.image_sources.entry(key).or_insert(data);
    }

    pub fn push_image(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        key: ImageKey,
        data: ImageData,
    ) {
        self.image_sources.entry(key).or_insert(data);
        self.ops.push(SceneOp::Image(SceneImage {
            x0,
            y0,
            x1,
            y1,
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0, 1.0, 1.0, 1.0],
            key,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            clamp_to_uv: false,
            nearest: false,
        }));
    }

    pub fn push_pattern(&mut self, tile: ImageKey, extent: [f32; 4], scale: [f32; 2]) {
        self.ops.push(SceneOp::Pattern(ScenePattern {
            tile,
            extent,
            scale,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            nearest: false,
        }));
    }

    pub fn push_image_full(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv: [f32; 4],
        color: [f32; 4],
        key: ImageKey,
        transform_id: u32,
        clip_rect: [f32; 4],
    ) {
        self.ops.push(SceneOp::Image(SceneImage {
            x0,
            y0,
            x1,
            y1,
            uv,
            color,
            key,
            transform_id,
            clip_rect,
            clip_corner_radii: SHARP_CLIP,
            clamp_to_uv: false,
            nearest: false,
        }));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_image_clamped(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv: [f32; 4],
        color: [f32; 4],
        key: ImageKey,
        transform_id: u32,
        clip_rect: [f32; 4],
    ) {
        self.ops.push(SceneOp::Image(SceneImage {
            x0,
            y0,
            x1,
            y1,
            uv,
            color,
            key,
            transform_id,
            clip_rect,
            clip_corner_radii: SHARP_CLIP,
            clamp_to_uv: true,
            nearest: false,
        }));
    }

    pub fn push_font(&mut self, blob: FontBlob) -> FontId {
        let id = self.fonts.len() as u32;
        self.fonts.push(blob);
        id
    }

    pub fn push_glyph_run(
        &mut self,
        font_id: FontId,
        font_size: f32,
        glyphs: Vec<Glyph>,
        color: [f32; 4],
    ) {
        self.ops.push(SceneOp::GlyphRun(SceneGlyphRun {
            font_id,
            font_size,
            glyphs,
            color,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            font_axis_values: Vec::new(),
        }));
    }

    pub fn push_glyph_run_variable(
        &mut self,
        font_id: FontId,
        font_size: f32,
        glyphs: Vec<Glyph>,
        color: [f32; 4],
        font_axis_values: Vec<(SceneFontAxisTag, f32)>,
    ) {
        self.ops.push(SceneOp::GlyphRun(SceneGlyphRun {
            font_id,
            font_size,
            glyphs,
            color,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            font_axis_values,
        }));
    }

    pub fn push_glyph_run_full(
        &mut self,
        font_id: FontId,
        font_size: f32,
        glyphs: Vec<Glyph>,
        color: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
        clip_corner_radii: [f32; 4],
    ) {
        self.ops.push(SceneOp::GlyphRun(SceneGlyphRun {
            font_id,
            font_size,
            glyphs,
            color,
            transform_id,
            clip_rect,
            clip_corner_radii,
            font_axis_values: Vec::new(),
        }));
    }

    pub fn push_shape(&mut self, shape: SceneShape) {
        self.ops.push(SceneOp::Shape(shape));
    }

    pub fn push_layer(&mut self, layer: SceneLayer) {
        self.ops.push(SceneOp::PushLayer(layer));
    }

    pub fn pop_layer(&mut self) {
        self.ops.push(SceneOp::PopLayer);
    }

    pub fn push_layer_alpha(&mut self, alpha: f32) {
        self.push_layer(SceneLayer::alpha(alpha));
    }

    pub fn push_layer_clip(&mut self, clip: SceneClip) {
        self.push_layer(SceneLayer::clip(clip));
    }

    pub fn push_alpha_mask_layer(&mut self) {
        self.push_layer(SceneLayer::alpha_mask());
    }

    pub fn push_scroll_frame(&mut self, clip_rect: [f32; 4], scroll_offset: [f32; 2]) -> u32 {
        let xf_id = self.push_transform(Transform::translate_2d(
            -scroll_offset[0],
            -scroll_offset[1],
        ));
        self.push_layer(SceneLayer {
            clip: SceneClip::Rect {
                rect: clip_rect,
                radii: SHARP_CLIP,
            },
            alpha: 1.0,
            blend_mode: SceneBlendMode::Normal,
            compose: SceneCompose::SrcOver,
            transform_id: 0,
            backdrop_filter: None,
            filters: Vec::new(),
        });
        xf_id
    }

    pub fn pop_scroll_frame(&mut self) {
        self.pop_layer();
    }

    pub fn clear_ops(&mut self) {
        self.ops.clear();
    }

    pub fn push_image_full_rounded(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv: [f32; 4],
        color: [f32; 4],
        key: ImageKey,
        transform_id: u32,
        clip_rect: [f32; 4],
        clip_corner_radii: [f32; 4],
    ) {
        self.ops.push(SceneOp::Image(SceneImage {
            x0,
            y0,
            x1,
            y1,
            uv,
            color,
            key,
            transform_id,
            clip_rect,
            clip_corner_radii,
            clamp_to_uv: false,
            nearest: false,
        }));
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

fn two_stop_gradient(
    kind: GradientKind,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    params: [f32; 4],
    color0: [f32; 4],
    color1: [f32; 4],
    transform_id: u32,
    clip_rect: [f32; 4],
) -> SceneGradient {
    SceneGradient {
        x0,
        y0,
        x1,
        y1,
        kind,
        repeat: false,
        params,
        stops: vec![
            GradientStop {
                offset: 0.0,
                color: color0,
            },
            GradientStop {
                offset: 1.0,
                color: color1,
            },
        ],
        transform_id,
        clip_rect,
        clip_corner_radii: SHARP_CLIP,
    }
}

mod gradients;

mod strokes;

mod inspect;

mod surfaces;
