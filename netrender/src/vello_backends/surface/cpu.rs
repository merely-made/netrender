// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The CPU surface: a persistent premultiplied pixmap, the reference output.

use super::{
    SurfaceBatch, SurfaceError, SurfaceItem, SurfacePixmap, SurfaceReport, check_balanced,
    check_region,
    record::{self, Recorder},
    reads_backdrop_at_root, surface_size,
};
use std::sync::Arc;
use vello_cpu::{RasterizerSettings, RenderContext, RenderMode, RenderSettings, Resources, TargetInit};
use vello_sparse_common::{
    filter_effects::Filter,
    kurbo::{Affine, BezPath, Rect, Stroke},
    paint::{ImageSource, PaintType},
    peniko::{BlendMode, Color, Fill, ImageAlphaType},
    pixmap::PixelMetadata,
};

/// A persistent CPU raster target. Single-threaded, because the sparse CPU
/// renderer implements filter layers only on its single-threaded dispatcher.
pub struct CpuSurface {
    pixmap: SurfacePixmap,
    context: RenderContext,
    resources: Resources,
    generation: u64,
}

impl std::fmt::Debug for CpuSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CpuSurface")
            .field("width", &self.pixmap.width())
            .field("height", &self.pixmap.height())
            .field("generation", &self.generation)
            .finish()
    }
}

impl CpuSurface {
    /// A transparent-black surface.
    ///
    /// # Errors
    /// `Size` when a side is zero or above `u16::MAX`, or the pixels cannot be allocated.
    pub fn new(width: u32, height: u32) -> Result<Self, SurfaceError> {
        let (w, h) = surface_size(width, height)?;
        let bytes = usize::from(w) * usize::from(h) * 4;
        let mut probe = Vec::<u8>::new();
        probe
            .try_reserve_exact(bytes)
            .map_err(|_| SurfaceError::Size { width, height })?;
        drop(probe);
        Ok(Self {
            pixmap: SurfacePixmap::new(w, h),
            // num_threads 0 keeps the single-threaded dispatcher even when
            // feature unification turns multithreading on.
            context: RenderContext::new_with(
                w,
                h,
                RenderSettings {
                    num_threads: 0,
                    ..Default::default()
                },
            ),
            resources: Resources::new(),
            generation: 0,
        })
    }

    pub fn width(&self) -> u16 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u16 {
        self.pixmap.height()
    }

    /// Bumped by every change to the pixels.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn pixmap(&self) -> &SurfacePixmap {
        &self.pixmap
    }

    /// Draw a batch onto the existing pixels. A draw, or a layer with its
    /// contents, whose geometry cannot be flattened is refused alone and
    /// reported; the rest draw.
    ///
    /// # Errors
    /// `UnbalancedLayers` when layers do not nest, `Size` when the backdrop
    /// copy cannot be allocated, `Unflattenable` when a segment still fails
    /// after refusals. Nothing of that segment is drawn; earlier segments stay.
    pub fn apply(&mut self, batch: &SurfaceBatch) -> Result<SurfaceReport, SurfaceError> {
        self.apply_at(batch, 0)
    }
    pub(super) fn apply_at(
        &mut self,
        batch: &SurfaceBatch,
        depth: u32,
    ) -> Result<SurfaceReport, SurfaceError> {
        check_balanced(batch)?;
        let mut report = SurfaceReport::default();
        for range in record::segments(batch) {
            let start = range.start;
            let segment = self.apply_segment(&batch.items[range], depth)?;
            report.backdrop |= segment.backdrop;
            report
                .refused
                .extend(segment.refused.into_iter().map(|index| index + start));
        }
        Ok(report)
    }

    fn apply_segment(
        &mut self,
        items: &[SurfaceItem],
        depth: u32,
    ) -> Result<SurfaceReport, SurfaceError> {
        let ready = record::prepare(items, |source, _| {
            source.render_cpu(self.width(), self.height(), depth)
        })?;
        let backdrop = if reads_backdrop_at_root(items) {
            Some(Arc::new(self.backdrop_copy()?))
        } else {
            None
        };
        let reads = backdrop.is_some();
        let mut rec = CpuRecorder {
            ready: &ready,
            context: &mut self.context,
            backdrop,
        };
        let mut skip = vec![false; items.len()];
        let mut refused = Vec::new();
        record::record(&mut rec, items, &skip, reads);
        if rec.failed() {
            refused = record::probe(&mut rec, items, &mut skip);
            record::record(&mut rec, items, &skip, reads);
            if rec.failed() {
                rec.context.reset();
                return Err(SurfaceError::Unflattenable);
            }
        }
        let target_init = if reads {
            TargetInit::Clear(Color::TRANSPARENT)
        } else {
            TargetInit::SrcOver
        };
        let settings = RasterizerSettings {
            render_mode: RenderMode::OptimizeSpeed,
            target_init,
            ..Default::default()
        };
        self.context
            .render_with(&mut self.pixmap, &mut self.resources, settings);
        // Drop the recording's references to the backdrop and image paints.
        self.context.reset();
        self.generation = self.generation.wrapping_add(1);
        Ok(SurfaceReport {
            backdrop: reads,
            refused,
        })
    }

    /// Copy premultiplied RGBA8 pixels out of `[x, y, width, height]`.
    ///
    /// # Errors
    /// `Region` when the rectangle leaves the surface or `out` has the wrong length.
    pub fn read(&self, region: [u32; 4], out: &mut [u8]) -> Result<(), SurfaceError> {
        let size = (self.width(), self.height());
        check_region(size, region, out.len())?;
        copy_rows(self.pixmap.data_as_u8_slice(), size.0, region, out);
        Ok(())
    }

    /// Replace pixels in `[x, y, width, height]` with premultiplied RGBA8,
    /// without compositing.
    ///
    /// # Errors
    /// `Region` when the rectangle leaves the surface or `pixels` has the
    /// wrong length, `NotPremultiplied` when a colour channel exceeds its
    /// alpha. Nothing is written on error.
    pub fn write(&mut self, region: [u32; 4], pixels: &[u8]) -> Result<(), SurfaceError> {
        let size = (self.width(), self.height());
        check_region(size, region, pixels.len())?;
        let mut translucent = false;
        for px in pixels.as_chunks::<4>().0 {
            if px[0] > px[3] || px[1] > px[3] || px[2] > px[3] {
                return Err(SurfaceError::NotPremultiplied);
            }
            translucent |= px[3] != 255;
        }
        copy_rows_into(self.pixmap.data_as_u8_slice_mut(), size.0, region, pixels);
        if translucent {
            self.pixmap.set_may_have_transparency(true);
        }
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// Clear to transparent black.
    pub fn clear(&mut self) {
        self.pixmap.data_as_u8_slice_mut().fill(0);
        self.pixmap.set_may_have_transparency(true);
        self.generation = self.generation.wrapping_add(1);
    }

    fn backdrop_copy(&self) -> Result<SurfacePixmap, SurfaceError> {
        let source = self.pixmap.data_as_u8_slice();
        let mut data = Vec::new();
        data.try_reserve_exact(source.len())
            .map_err(|_| SurfaceError::Size {
                width: u32::from(self.width()),
                height: u32::from(self.height()),
            })?;
        data.extend_from_slice(source);
        Ok(SurfacePixmap::from_parts(
            data,
            self.width(),
            self.height(),
            PixelMetadata {
                may_have_transparency: self.pixmap.may_have_transparency(),
                alpha_type: ImageAlphaType::AlphaPremultiplied,
            },
        ))
    }
}

/// The CPU context as a recorder: images sample their pixmaps directly.
struct CpuRecorder<'a> {
    ready: &'a std::collections::HashMap<usize, Arc<SurfacePixmap>>,
    context: &'a mut RenderContext,
    backdrop: Option<Arc<SurfacePixmap>>,
}

impl Recorder for CpuRecorder<'_> {
    fn reset(&mut self) {
        self.context.reset();
    }
    fn set_transform(&mut self, transform: Affine) {
        self.context.set_transform(transform);
    }
    fn set_paint_transform(&mut self, transform: Affine) {
        self.context.set_paint_transform(transform);
    }
    fn set_paint(&mut self, paint: PaintType) {
        self.context.set_paint(paint);
    }
    fn set_fill_rule(&mut self, rule: Fill) {
        self.context.set_fill_rule(rule);
    }
    fn set_stroke(&mut self, stroke: Stroke) {
        self.context.set_stroke(stroke);
    }
    fn fill_path(&mut self, path: &BezPath) {
        self.context.fill_path(path);
    }
    fn stroke_path(&mut self, path: &BezPath) {
        self.context.stroke_path(path);
    }
    fn fill_rect(&mut self, rect: &Rect) {
        self.context.fill_rect(rect);
    }
    fn push_layer(
        &mut self,
        clip: Option<&BezPath>,
        blend: Option<BlendMode>,
        opacity: Option<f32>,
        filter: Option<Filter>,
    ) {
        self.context.push_layer(clip, blend, opacity, None, filter);
    }
    fn pop_layer(&mut self) {
        self.context.pop_layer();
    }
    fn flush(&mut self) {
        self.context.flush();
    }
    fn failed(&self) -> bool {
        self.context.flattening_error().is_some()
    }
    fn size(&self) -> (u16, u16) {
        (self.context.width(), self.context.height())
    }
    fn filtered(&self, source: &Arc<super::graph::FilteredSource>) -> ImageSource {
        let held = &self.ready[&(Arc::as_ptr(source) as usize)];
        ImageSource::Pixmap(held.clone())
    }
    fn image_source(&mut self, pixels: &Arc<SurfacePixmap>) -> ImageSource {
        ImageSource::Pixmap(pixels.clone())
    }
    fn backdrop(&mut self) -> Option<ImageSource> {
        self.backdrop.clone().map(ImageSource::Pixmap)
    }
}

/// Copy a region out of a row-major RGBA8 buffer of width `stride`.
fn copy_rows(source: &[u8], stride: u16, [x, y, w, h]: [u32; 4], out: &mut [u8]) {
    let row_bytes = w as usize * 4;
    for row in 0..h as usize {
        let start = ((y as usize + row) * usize::from(stride) + x as usize) * 4;
        out[row * row_bytes..(row + 1) * row_bytes]
            .copy_from_slice(&source[start..start + row_bytes]);
    }
}

fn copy_rows_into(target: &mut [u8], stride: u16, [x, y, w, h]: [u32; 4], pixels: &[u8]) {
    let row_bytes = w as usize * 4;
    for row in 0..h as usize {
        let start = ((y as usize + row) * usize::from(stride) + x as usize) * 4;
        target[start..start + row_bytes]
            .copy_from_slice(&pixels[row * row_bytes..(row + 1) * row_bytes]);
    }
}
