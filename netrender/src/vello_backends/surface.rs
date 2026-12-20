#![cfg_attr(not(feature = "vello-cpu"), allow(dead_code))]

use std::sync::Arc;
use vello_sparse_common::{
    kurbo::{Affine, BezPath, Rect, Stroke},
    peniko::{BlendMode, Color, Compose, Extend, Fill, Gradient, ImageQuality, Mix},
    pixmap::Pixmap,
};

pub type SurfacePixmap = Pixmap;

pub mod graph;

#[derive(Debug, Clone, Default)]
pub struct SurfaceBatch {
    pub items: Vec<SurfaceItem>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum SurfaceItem {
    Draw(SurfaceDraw),
    PushLayer(SurfaceLayer),
    PopLayer,
}

#[derive(Debug, Clone)]
pub struct SurfaceDraw {
    pub shape: SurfaceShape,
    pub paint: SurfacePaint,
    pub transform: Affine,
    pub paint_transform: Affine,
}

#[derive(Debug, Clone)]
pub enum SurfaceShape {
    Fill { path: BezPath, rule: Fill },
    Stroke { path: BezPath, stroke: Stroke },
    Rect(Rect),
}

#[derive(Debug, Clone)]
pub enum SurfacePaint {
    Solid(Color),
    Gradient(Gradient),
    Image(SurfaceImage),
    Filtered(Arc<graph::FilteredSource>),
}

#[derive(Debug, Clone)]
pub struct SurfaceImage {
    pub pixels: Arc<SurfacePixmap>,
    pub extend_x: Extend,
    pub extend_y: Extend,
    pub quality: ImageQuality,
    pub alpha: f32,
}

#[derive(Debug, Clone)]
pub struct SurfaceClip {
    pub path: BezPath,
    pub rule: Fill,
}

#[derive(Debug, Clone)]
pub struct SurfaceLayer {
    pub clips: Vec<SurfaceClip>,
    pub transform: Affine,
    pub blend: BlendMode,
    pub opacity: f32,
    pub filter: Option<SurfaceFilter>,
}

impl SurfaceLayer {
    pub fn new(blend: BlendMode) -> Self {
        Self {
            clips: Vec::new(),
            transform: Affine::IDENTITY,
            blend,
            opacity: 1.0,
            filter: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SurfaceFilter {
    Blur {
        std_dev_x: f32,
        std_dev_y: f32,
    },
    DropShadowOnly {
        dx: f32,
        dy: f32,
        std_dev: f32,
        color: Color,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceError {
    Size { width: u32, height: u32 },
    UnbalancedLayers,
    Region,
    Unsupported { item: usize, reason: &'static str },
    Unflattenable,
    NotPremultiplied,
    Device(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurfaceReport {
    pub backdrop: bool,
    pub refused: Vec<usize>,
}

pub(crate) fn reads_backdrop(blend: BlendMode) -> bool {
    blend.compose != Compose::Dest
        && (blend.compose != Compose::SrcOver || blend.mix != Mix::Normal)
}

pub(crate) fn splits_batch(layer: &SurfaceLayer) -> bool {
    layer.clips.len() > 1 && reads_backdrop(layer.blend)
}

pub(crate) fn reads_backdrop_at_root(items: &[SurfaceItem]) -> bool {
    let mut depth = 0usize;
    for item in items {
        match item {
            SurfaceItem::PushLayer(layer) => {
                if depth == 0 && reads_backdrop(layer.blend) {
                    return true;
                }
                depth += 1;
            }
            SurfaceItem::PopLayer => depth = depth.saturating_sub(1),
            SurfaceItem::Draw(_) => {}
        }
    }
    false
}

pub(crate) fn check_balanced(batch: &SurfaceBatch) -> Result<(), SurfaceError> {
    let mut depth = 0usize;
    for item in &batch.items {
        match item {
            SurfaceItem::PushLayer(_) => depth += 1,
            SurfaceItem::PopLayer => {
                depth = depth.checked_sub(1).ok_or(SurfaceError::UnbalancedLayers)?;
            }
            SurfaceItem::Draw(_) => {}
        }
    }
    if depth == 0 {
        Ok(())
    } else {
        Err(SurfaceError::UnbalancedLayers)
    }
}

pub(crate) fn surface_size(width: u32, height: u32) -> Result<(u16, u16), SurfaceError> {
    match (u16::try_from(width), u16::try_from(height)) {
        (Ok(w), Ok(h))
            if w > 0
                && h > 0
                && usize::from(w)
                    .checked_mul(usize::from(h))
                    .and_then(|n| n.checked_mul(4))
                    .is_some() =>
        {
            Ok((w, h))
        }
        _ => Err(SurfaceError::Size { width, height }),
    }
}

pub fn premultiplied_pixmap(
    data: Vec<u8>,
    width: u16,
    height: u16,
) -> Result<SurfacePixmap, SurfaceError> {
    let expected = usize::from(width) * usize::from(height) * 4;
    if width == 0 || height == 0 || data.len() != expected {
        return Err(SurfaceError::Region);
    }
    let mut translucent = false;
    for px in data.as_chunks::<4>().0 {
        if px[0] > px[3] || px[1] > px[3] || px[2] > px[3] {
            return Err(SurfaceError::NotPremultiplied);
        }
        translucent |= px[3] != 255;
    }
    let data = data.into_boxed_slice().into_vec();
    Ok(Pixmap::from_parts(
        data,
        width,
        height,
        vello_sparse_common::pixmap::PixelMetadata {
            may_have_transparency: translucent,
            alpha_type: vello_sparse_common::peniko::ImageAlphaType::AlphaPremultiplied,
        },
    ))
}

pub(crate) fn check_region(
    (width, height): (u16, u16),
    [x, y, w, h]: [u32; 4],
    len: usize,
) -> Result<(), SurfaceError> {
    let fits = w > 0
        && h > 0
        && x.checked_add(w).is_some_and(|r| r <= u32::from(width))
        && y.checked_add(h).is_some_and(|b| b <= u32::from(height));
    let expected = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4));
    if fits && Some(len) == expected {
        Ok(())
    } else {
        Err(SurfaceError::Region)
    }
}

#[cfg(feature = "vello-cpu")]
mod cpu;
#[cfg(feature = "vello-cpu")]
mod record;
#[cfg(feature = "vello-cpu")]
pub use cpu::CpuSurface;
#[cfg(all(feature = "vello-cpu", feature = "vello-hybrid"))]
mod gpu;
#[cfg(all(feature = "vello-cpu", feature = "vello-hybrid"))]
mod readback;
#[cfg(all(test, feature = "vello-cpu"))]
mod tests;
#[cfg(all(feature = "vello-cpu", feature = "vello-hybrid"))]
pub use gpu::{GpuSurface, GpuSurfaceRenderer};
#[cfg(all(
    test,
    feature = "vello-cpu",
    feature = "vello-hybrid",
    not(target_arch = "wasm32")
))]
mod gpu_tests;
