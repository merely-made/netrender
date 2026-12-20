use super::*;

#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Transform {
    pub m: [f32; 16],
}

impl Transform {
    pub const IDENTITY: Self = Self {
        m: [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
    };

    pub fn translate_2d(tx: f32, ty: f32) -> Self {
        Self {
            m: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx, ty, 0.0, 1.0,
            ],
        }
    }

    pub fn rotate_2d(angle_radians: f32) -> Self {
        let (s, c) = angle_radians.sin_cos();
        Self {
            m: [
                c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    pub fn scale_2d(sx: f32, sy: f32) -> Self {
        Self {
            m: [
                sx, 0.0, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    pub fn then(&self, other: &Transform) -> Transform {
        let a = &other.m;
        let b = &self.m;
        let mut c = [0.0f32; 16];
        for col in 0..4usize {
            for row in 0..4usize {
                let mut s = 0.0f32;
                for k in 0..4usize {
                    s += a[k * 4 + row] * b[col * 4 + k];
                }
                c[col * 4 + row] = s;
            }
        }
        Transform { m: c }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub color: [f32; 4],
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
}

pub const NO_CLIP: [f32; 4] = [
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
    f32::INFINITY,
    f32::INFINITY,
];

pub const SHARP_CLIP: [f32; 4] = [0.0, 0.0, 0.0, 0.0];

pub type ImageKey = u64;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::blob_serde"))]
    pub data: peniko::Blob<u8>,
}

impl ImageData {
    pub fn from_bytes(width: u32, height: u32, bytes: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data: peniko::Blob::new(std::sync::Arc::new(bytes)),
        }
    }

    pub fn from_blob(width: u32, height: u32, data: peniko::Blob<u8>) -> Self {
        Self {
            width,
            height,
            data,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GradientStop {
    pub offset: f32,
    pub color: [f32; 4],
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneGradient {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub kind: GradientKind,
    pub repeat: bool,
    pub params: [f32; 4],
    pub stops: Vec<GradientStop>,
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScenePattern {
    pub tile: ImageKey,
    pub extent: [f32; 4],
    pub scale: [f32; 2],
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
    #[cfg_attr(feature = "serde", serde(default))]
    pub nearest: bool,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneImage {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub uv: [f32; 4],
    pub color: [f32; 4],
    pub key: ImageKey,
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
    #[cfg_attr(feature = "serde", serde(default))]
    pub clamp_to_uv: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub nearest: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SceneStrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SceneStrokeJoin {
    Bevel,
    #[default]
    Miter,
    Round,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneStroke {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub color: [f32; 4],
    pub stroke_width: f32,
    pub stroke_corner_radii: [f32; 4],
    pub transform_id: u32,
    #[cfg_attr(feature = "serde", serde(with = "super::clip_rect_serde"))]
    pub clip_rect: [f32; 4],
    pub clip_corner_radii: [f32; 4],
    pub cap: SceneStrokeCap,
    pub join: SceneStrokeJoin,
    pub dash_pattern: Vec<f32>,
    pub dash_offset: f32,
}
