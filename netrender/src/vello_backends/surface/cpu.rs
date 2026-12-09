// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The CPU surface: a persistent premultiplied pixmap, the reference output.

use super::{
    SurfaceBatch, SurfaceDraw, SurfaceError, SurfaceFilter, SurfaceItem, SurfaceLayer,
    SurfacePaint, SurfacePixmap, SurfaceReport, SurfaceShape, batch_reads_backdrop, check_balanced,
    check_region, reads_backdrop, splits_batch, surface_size,
};
use std::sync::Arc;
use vello_cpu::{RasterizerSettings, RenderContext, RenderMode, RenderSettings, Resources, TargetInit};
use vello_sparse_common::{
    filter_effects::{EdgeMode, Filter, FilterPrimitive},
    kurbo::{Affine, Rect},
    paint::{Image, ImageSource, PaintType},
    peniko::{BlendMode, Color, Compose, Extend, ImageAlphaType, ImageQuality, ImageSampler, Mix},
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
    /// copy cannot be allocated, `Unflattenable` when the batch still fails
    /// after refusals. Nothing is drawn on error.
    pub fn apply(&mut self, batch: &SurfaceBatch) -> Result<SurfaceReport, SurfaceError> {
        check_balanced(batch)?;
        let splits = split_points(batch);
        if splits.is_empty() {
            return self.apply_segment(batch);
        }
        // Earlier segments stay drawn if a later one fails.
        let mut bounds = vec![0];
        bounds.extend(splits);
        bounds.push(batch.items.len());
        let mut report = SurfaceReport::default();
        for window in bounds.windows(2) {
            let (start, end) = (window[0], window[1]);
            if start == end {
                continue;
            }
            let part = SurfaceBatch {
                items: batch.items[start..end].to_vec(),
            };
            let segment = self.apply_segment(&part)?;
            report.backdrop |= segment.backdrop;
            report
                .refused
                .extend(segment.refused.into_iter().map(|index| index + start));
        }
        Ok(report)
    }

    fn apply_segment(&mut self, batch: &SurfaceBatch) -> Result<SurfaceReport, SurfaceError> {
        if batch.items.is_empty() {
            return Ok(SurfaceReport::default());
        }
        let backdrop = if batch_reads_backdrop(batch) {
            Some(Arc::new(self.backdrop_copy()?))
        } else {
            None
        };
        let mut skip = vec![false; batch.items.len()];
        let mut refused = Vec::new();
        self.record(batch, &skip, backdrop.as_ref());
        if self.context.flattening_error().is_some() {
            refused = self.probe(batch, &mut skip);
            self.record(batch, &skip, backdrop.as_ref());
            if self.context.flattening_error().is_some() {
                self.context.reset();
                return Err(SurfaceError::Unflattenable);
            }
        }
        let target_init = if backdrop.is_some() {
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
            backdrop: backdrop.is_some(),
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

    /// Record and flush everything not skipped.
    fn record(
        &mut self,
        batch: &SurfaceBatch,
        skip: &[bool],
        backdrop: Option<&Arc<SurfacePixmap>>,
    ) {
        self.context.reset();
        if let Some(backdrop) = backdrop {
            draw_backdrop(&mut self.context, backdrop);
        }
        // Context layers each surface layer pushed, so its pop matches.
        let mut pops: Vec<usize> = Vec::new();
        for (item, _) in batch.items.iter().zip(skip).filter(|(_, skip)| !**skip) {
            match item {
                SurfaceItem::Draw(draw) => draw_item(&mut self.context, draw),
                SurfaceItem::PushLayer(layer) => {
                    let root_backdrop = if pops.is_empty() { backdrop } else { None };
                    pops.push(push_layer(&mut self.context, layer, root_backdrop));
                }
                SurfaceItem::PopLayer => pop_layers(&mut self.context, pops.pop().unwrap_or(1)),
            }
        }
        self.context.flush();
    }

    /// Find each draw or layer that cannot be flattened, replaying it inside
    /// its enclosing layers (a filter layer flattens in a padded viewport).
    /// A refused layer takes its contents with it. One pass, in order.
    fn probe(&mut self, batch: &SurfaceBatch, skip: &mut [bool]) -> Vec<usize> {
        let mut refused = Vec::new();
        let mut stack: Vec<&SurfaceLayer> = Vec::new();
        let mut index = 0;
        while index < batch.items.len() {
            let item = &batch.items[index];
            if matches!(item, SurfaceItem::PopLayer) {
                stack.pop();
            } else if self.refuses(&stack, item) {
                refused.push(index);
                let end = subtree_end(batch, index);
                skip[index..=end].fill(true);
                index = end;
            } else if let SurfaceItem::PushLayer(layer) = item {
                stack.push(layer);
            }
            index += 1;
        }
        refused
    }

    fn refuses(&mut self, stack: &[&SurfaceLayer], item: &SurfaceItem) -> bool {
        self.context.reset();
        let mut pops = 0;
        for layer in stack {
            pops += push_layer(&mut self.context, layer, None);
        }
        match item {
            SurfaceItem::Draw(draw) => draw_item(&mut self.context, draw),
            SurfaceItem::PushLayer(layer) => {
                let count = push_layer(&mut self.context, layer, None);
                pop_layers(&mut self.context, count);
            }
            SurfaceItem::PopLayer => {}
        }
        pop_layers(&mut self.context, pops);
        self.context.flush();
        self.context.flattening_error().is_some()
    }
}

/// The index of the item that closes `index`: itself for a draw, the
/// matching pop for a layer.
fn subtree_end(batch: &SurfaceBatch, index: usize) -> usize {
    if !matches!(batch.items[index], SurfaceItem::PushLayer(_)) {
        return index;
    }
    let mut depth = 0usize;
    for (offset, item) in batch.items[index..].iter().enumerate() {
        match item {
            SurfaceItem::PushLayer(_) => depth += 1,
            SurfaceItem::PopLayer => {
                depth -= 1;
                if depth == 0 {
                    return index + offset;
                }
            }
            SurfaceItem::Draw(_) => {}
        }
    }
    unreachable!("check_balanced ran first")
}

fn draw_backdrop(context: &mut RenderContext, backdrop: &Arc<SurfacePixmap>) {
    let (w, h) = (f64::from(backdrop.width()), f64::from(backdrop.height()));
    context.set_transform(Affine::IDENTITY);
    context.set_paint_transform(Affine::IDENTITY);
    context.set_paint(PaintType::Image(image(
        backdrop.clone(),
        Extend::Pad,
        Extend::Pad,
        ImageQuality::Low,
        1.0,
    )));
    context.fill_rect(&Rect::new(0.0, 0.0, w, h));
}

fn draw_item(context: &mut RenderContext, draw: &SurfaceDraw) {
    context.set_transform(draw.transform);
    context.set_paint_transform(draw.paint_transform);
    context.set_paint(match &draw.paint {
        SurfacePaint::Solid(color) => PaintType::Solid(*color),
        SurfacePaint::Gradient(gradient) => PaintType::Gradient(gradient.clone()),
        SurfacePaint::Image(img) => PaintType::Image(image(
            img.pixels.clone(),
            img.extend_x,
            img.extend_y,
            img.quality,
            img.alpha,
        )),
    });
    match &draw.shape {
        SurfaceShape::Fill { path, rule } => {
            context.set_fill_rule(*rule);
            context.fill_path(path);
        }
        SurfaceShape::Stroke { path, stroke } => {
            context.set_stroke(stroke.clone());
            context.stroke_path(path);
        }
        SurfaceShape::Rect(rect) => context.fill_rect(rect),
    }
}

/// Push one surface layer and return how many context layers that took.
/// `backdrop` is the retained pixels when the layer is at the root.
fn push_layer(
    context: &mut RenderContext,
    layer: &SurfaceLayer,
    backdrop: Option<&Arc<SurfacePixmap>>,
) -> usize {
    let (inner, outer) = match layer.clips.split_last() {
        Some((inner, outer)) => (Some(inner), outer),
        None => (None, &[][..]),
    };
    let nested = backdrop.filter(|_| reads_backdrop(layer.blend));
    for clip in outer {
        context.set_transform(layer.transform);
        context.set_fill_rule(clip.rule);
        match nested {
            // Start from the retained pixels and replace within this clip,
            // so the inner mode composites against them.
            Some(backdrop) => {
                let copy = BlendMode::new(Mix::Normal, Compose::Copy);
                context.push_layer(Some(&clip.path), Some(copy), None, None, None);
                draw_backdrop(context, backdrop);
            }
            None => context.push_layer(Some(&clip.path), None, None, None, None),
        }
    }
    context.set_transform(layer.transform);
    if let Some(clip) = inner {
        context.set_fill_rule(clip.rule);
    }
    let filter = layer.filter.map(|filter| {
        Filter::from_primitive(match filter {
            SurfaceFilter::Blur {
                std_dev_x,
                std_dev_y,
            } => FilterPrimitive::GaussianBlur {
                std_deviation_x: std_dev_x,
                std_deviation_y: std_dev_y,
                edge_mode: EdgeMode::None,
            },
            SurfaceFilter::DropShadowOnly {
                dx,
                dy,
                std_dev,
                color,
            } => FilterPrimitive::DropShadowOnly {
                dx,
                dy,
                std_deviation: std_dev,
                color,
                edge_mode: EdgeMode::None,
            },
        })
    });
    context.push_layer(
        inner.map(|clip| &clip.path),
        Some(layer.blend),
        Some(layer.opacity),
        None,
        filter,
    );
    outer.len() + 1
}

fn pop_layers(context: &mut RenderContext, count: usize) {
    for _ in 0..count {
        context.pop_layer();
    }
}

/// Root-level layers that need the retained pixels as they stand, after
/// every earlier item; the batch is applied in segments starting at each.
fn split_points(batch: &SurfaceBatch) -> Vec<usize> {
    let mut depth = 0usize;
    let mut points = Vec::new();
    for (index, item) in batch.items.iter().enumerate() {
        match item {
            SurfaceItem::PushLayer(layer) => {
                if depth == 0 && index > 0 && splits_batch(layer) {
                    points.push(index);
                }
                depth += 1;
            }
            SurfaceItem::PopLayer => depth = depth.saturating_sub(1),
            SurfaceItem::Draw(_) => {}
        }
    }
    points
}

pub(super) fn image(
    pixels: Arc<SurfacePixmap>,
    extend_x: Extend,
    extend_y: Extend,
    quality: ImageQuality,
    alpha: f32,
) -> Image {
    Image {
        image: ImageSource::Pixmap(pixels),
        sampler: ImageSampler {
            x_extend: extend_x,
            y_extend: extend_y,
            quality,
            alpha,
        },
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
