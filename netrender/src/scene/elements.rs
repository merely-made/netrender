use super::*;

pub type FontId = u32;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FontBlob {
    #[cfg_attr(feature = "serde", serde(with = "super::blob_serde"))]
    pub data: peniko::Blob<u8>,
    pub index: u32,
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

pub type SceneFontAxisTag = [u8; 4];

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneGlyphRun {
    pub font_id: FontId,
    pub font_size: f32,
    pub glyphs: Vec<Glyph>,
    pub color: [f32; 4],
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
    pub font_axis_values: Vec<(SceneFontAxisTag, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathOp {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScenePath {
    pub ops: Vec<PathOp>,
}

impl ScenePath {
    pub fn new() -> Self {
        Self { ops: Vec::new() }
    }

    pub fn with_capacity(n: usize) -> Self {
        Self {
            ops: Vec::with_capacity(n),
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.ops.push(PathOp::MoveTo(x, y));
        self
    }

    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.ops.push(PathOp::LineTo(x, y));
        self
    }

    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.ops.push(PathOp::QuadTo(cx, cy, x, y));
        self
    }

    pub fn cubic_to(
        &mut self,
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    ) -> &mut Self {
        self.ops.push(PathOp::CubicTo(c1x, c1y, c2x, c2y, x, y));
        self
    }

    pub fn close(&mut self) -> &mut Self {
        self.ops.push(PathOp::Close);
        self
    }

    pub fn local_aabb(&self) -> Option<[f32; 4]> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut got_any = false;
        for op in &self.ops {
            let mut update = |x: f32, y: f32| {
                got_any = true;
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            };
            match *op {
                PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => update(x, y),
                PathOp::QuadTo(cx, cy, x, y) => {
                    update(cx, cy);
                    update(x, y);
                }
                PathOp::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    update(c1x, c1y);
                    update(c2x, c2y);
                    update(x, y);
                }
                PathOp::Close => {}
            }
        }
        if got_any {
            Some([min_x, min_y, max_x, max_y])
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScenePathStroke {
    pub color: [f32; 4],
    pub width: f32,
    pub cap: SceneStrokeCap,
    pub join: SceneStrokeJoin,
    pub dash_pattern: Vec<f32>,
    pub dash_offset: f32,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneShape {
    pub path: ScenePath,
    pub fill_color: Option<[f32; 4]>,
    pub stroke: Option<ScenePathStroke>,
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[repr(u8)]
pub enum SceneCompose {
    #[default]
    SrcOver = 0,
    DestIn = 1,
    Plus = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[repr(u8)]
pub enum SceneBlendMode {
    Normal = 0,
    Multiply = 1,
    Screen = 2,
    Overlay = 3,
    Darken = 4,
    Lighten = 5,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SceneClip {
    None,
    Rect { rect: [f32; 4], radii: [f32; 4] },
    Path(ScenePath),
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SceneFilter {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    HueRotate(f32),
    Invert(f32),
    Saturate(f32),
    Sepia(f32),
    BackdropBlurMirrored(f32),
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneLayer {
    pub clip: SceneClip,
    pub alpha: f32,
    pub blend_mode: SceneBlendMode,
    pub compose: SceneCompose,
    pub transform_id: u32,
    pub backdrop_filter: Option<SceneFilter>,
    pub filters: Vec<SceneFilter>,
}

impl SceneLayer {
    pub fn alpha(alpha: f32) -> Self {
        Self {
            clip: SceneClip::None,
            alpha,
            blend_mode: SceneBlendMode::Normal,
            compose: SceneCompose::SrcOver,
            transform_id: 0,
            backdrop_filter: None,
            filters: Vec::new(),
        }
    }

    pub fn clip(clip: SceneClip) -> Self {
        Self {
            clip,
            alpha: 1.0,
            blend_mode: SceneBlendMode::Normal,
            compose: SceneCompose::SrcOver,
            transform_id: 0,
            backdrop_filter: None,
            filters: Vec::new(),
        }
    }

    pub fn alpha_mask() -> Self {
        Self {
            clip: SceneClip::None,
            alpha: 1.0,
            blend_mode: SceneBlendMode::Normal,
            compose: SceneCompose::DestIn,
            transform_id: 0,
            backdrop_filter: None,
            filters: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SceneOp {
    Rect(SceneRect),
    Stroke(SceneStroke),
    Gradient(SceneGradient),
    Image(SceneImage),
    Pattern(ScenePattern),
    Shape(SceneShape),
    GlyphRun(SceneGlyphRun),
    PushLayer(SceneLayer),
    PopLayer,
    Fragment(ScenePlacedFragment),
    BoxShadow(SceneBoxShadow),
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneBoxShadow {
    pub clip: ScenePath,
    pub blur_rect: [f32; 4],
    pub color: [f32; 4],
    pub radius: f32,
    pub std_dev: f32,
    pub invert: bool,
    pub transform_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScenePlacedFragment {
    pub id: u64,
    pub transform_id: u32,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CompositorSurface {
    pub key: SurfaceKey,
    pub bounds: [f32; 4],
    pub transform: [f32; 6],
    pub clip: Option<[f32; 4]>,
    pub opacity: f32,
}

impl CompositorSurface {
    pub const IDENTITY_TRANSFORM: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn new(key: SurfaceKey, bounds: [f32; 4]) -> Self {
        Self {
            key,
            bounds,
            transform: Self::IDENTITY_TRANSFORM,
            clip: None,
            opacity: 1.0,
        }
    }
}
