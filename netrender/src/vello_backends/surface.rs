// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Persistent sparse surfaces: drawing that accumulates into a retained
//! target across batches, as a 2D canvas does. A `Scene` describes a whole
//! frame; a `SurfaceBatch` describes what to add to pixels already there.
//!
//! Batches are device-space and backend-neutral. Every layer may use any
//! Porter-Duff or blend mode; a batch that composites anything other than
//! source-over against existing content renders over a backdrop copy of the
//! previous pixels, once per batch.

use std::sync::Arc;
use vello_sparse_common::{
    kurbo::{Affine, BezPath, Rect, Stroke},
    peniko::{BlendMode, Color, Compose, Extend, Fill, Gradient, ImageQuality, Mix},
    pixmap::Pixmap,
};

/// Premultiplied RGBA8 pixels shared by surfaces and image paints.
pub type SurfacePixmap = Pixmap;

/// One ordered list of additions to a surface.
#[derive(Debug, Clone, Default)]
pub struct SurfaceBatch {
    pub items: Vec<SurfaceItem>,
}

// Draws dominate a batch, so they stay inline rather than boxed.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum SurfaceItem {
    Draw(SurfaceDraw),
    /// Everything until the matching `PopLayer` renders in isolation, then
    /// composites with the layer's blend mode, opacity, clip and filter.
    PushLayer(SurfaceLayer),
    PopLayer,
}

#[derive(Debug, Clone)]
pub struct SurfaceDraw {
    pub shape: SurfaceShape,
    pub paint: SurfacePaint,
    /// Geometry transform.
    pub transform: Affine,
    /// Paint transform, separate from geometry so gradients and patterns
    /// follow the user transform while paths are already in device space.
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
pub struct SurfaceLayer {
    /// Clip path in the layer transform's space, with its fill rule.
    pub clip: Option<(BezPath, Fill)>,
    /// Transform for the clip path and the filter.
    pub transform: Affine,
    pub blend: BlendMode,
    pub opacity: f32,
    pub filter: Option<SurfaceFilter>,
}

impl SurfaceLayer {
    pub fn new(blend: BlendMode) -> Self {
        Self {
            clip: None,
            transform: Affine::IDENTITY,
            blend,
            opacity: 1.0,
            filter: None,
        }
    }
}

/// The single-primitive filters the sparse renderers implement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SurfaceFilter {
    Blur {
        std_dev_x: f32,
        std_dev_y: f32,
    },
    /// The shadow of the layer's content without the content itself.
    DropShadowOnly {
        dx: f32,
        dy: f32,
        std_dev: f32,
        color: Color,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceError {
    /// Width or height is zero or above `u16::MAX`, or the pixel buffer
    /// could not be allocated.
    Size { width: u32, height: u32 },
    /// `PushLayer` and `PopLayer` do not balance.
    UnbalancedLayers,
    /// A read or write rectangle is empty or its pixel slice has the wrong length.
    Region,
    /// This backend cannot draw the item; the caller may move the surface to
    /// a backend that can.
    Unsupported { item: usize, reason: &'static str },
}

/// What one `apply` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurfaceReport {
    /// Whether the previous pixels were copied in as a backdrop.
    pub backdrop: bool,
    /// Items refused alone because their geometry exceeded the flattening
    /// budget. Their neighbours drew.
    pub refused: Vec<usize>,
}

/// Whether compositing this mode over existing pixels differs from
/// compositing it over transparent black and then source-over.
pub(crate) fn reads_backdrop(blend: BlendMode) -> bool {
    blend.compose != Compose::SrcOver || blend.mix != Mix::Normal
}

pub(crate) fn batch_reads_backdrop(batch: &SurfaceBatch) -> bool {
    batch
        .items
        .iter()
        .any(|item| matches!(item, SurfaceItem::PushLayer(layer) if reads_backdrop(layer.blend)))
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
        (Ok(w), Ok(h)) if w > 0 && h > 0 => Ok((w, h)),
        _ => Err(SurfaceError::Size { width, height }),
    }
}

/// Validate a region against a surface and a premultiplied RGBA8 slice.
pub(crate) fn check_region(
    (width, height): (u16, u16),
    [x, y, w, h]: [u32; 4],
    len: usize,
) -> Result<(), SurfaceError> {
    let fits = w > 0
        && h > 0
        && x.checked_add(w).is_some_and(|r| r <= u32::from(width))
        && y.checked_add(h).is_some_and(|b| b <= u32::from(height));
    if fits && len == w as usize * h as usize * 4 {
        Ok(())
    } else {
        Err(SurfaceError::Region)
    }
}

#[cfg(feature = "vello-cpu")]
mod cpu;
#[cfg(feature = "vello-cpu")]
pub use cpu::CpuSurface;
#[cfg(all(test, feature = "vello-cpu"))]
mod tests;
