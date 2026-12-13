// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Persistent sparse surfaces: drawing that accumulates into a retained
//! target across batches, as a 2D canvas does. A `Scene` describes a whole
//! frame; a `SurfaceBatch` describes what to add to pixels already there.
//!
//! Batches are device-space and backend-neutral. A root-level layer may use
//! any Porter-Duff or blend mode against the retained pixels: a batch with
//! such a layer renders over a backdrop copy of the previous pixels, once
//! per batch. A nested layer composites against its parent layer's isolated
//! contents, as layers do, so a caller that wants a mode to reach the
//! surface puts it on the root-level layer that carries the clip.
//!
//! A layer's clips intersect. One clip bounds the layer's composite directly.
//! For more, a non-source-over root-level layer nests a replacing layer per
//! outer clip, each starting from the retained pixels, so the mode reaches
//! exactly the intersection; the batch is split before such a layer so the
//! retained pixels include every earlier item.

// The helpers below serve the renderers; a build without them keeps only the vocabulary.
#![cfg_attr(not(feature = "vello-cpu"), allow(dead_code))]

use std::sync::Arc;
use vello_sparse_common::{
    kurbo::{Affine, BezPath, Rect, Stroke},
    peniko::{BlendMode, Color, Compose, Extend, Fill, Gradient, ImageQuality, Mix},
    pixmap::Pixmap,
};

/// Premultiplied RGBA8 pixels shared by surfaces and image paints.
pub type SurfacePixmap = Pixmap;

pub mod graph;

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

/// A clip path in the layer transform's space, with its fill rule.
#[derive(Debug, Clone)]
pub struct SurfaceClip {
    pub path: BezPath,
    pub rule: Fill,
}

#[derive(Debug, Clone)]
pub struct SurfaceLayer {
    /// Clips, intersected, outermost first.
    pub clips: Vec<SurfaceClip>,
    /// Transform for the clip path and the filter.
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
    /// The batch could not be flattened even after refusing every item that
    /// fails alone.
    Unflattenable,
    /// A written pixel has a colour channel above its alpha.
    NotPremultiplied,
    /// The GPU renderer rejected a recording, or a readback failed.
    Device(String),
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
    blend.compose != Compose::Dest
        && (blend.compose != Compose::SrcOver || blend.mix != Mix::Normal)
}

/// Whether a root-level layer needs the retained pixels nested under its
/// outer clips, so the batch splits before it.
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

/// A pixmap from premultiplied RGBA8, for image paints.
///
/// # Errors
/// `Region` when `data` is not `width * height * 4` bytes, `NotPremultiplied`
/// when a colour channel exceeds its alpha.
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
    // Capacity must be a multiple of four for the pixmap.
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
