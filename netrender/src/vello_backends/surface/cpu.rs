// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The CPU surface: a persistent premultiplied pixmap, the reference output.

use super::{
    SurfaceBatch, SurfaceDraw, SurfaceError, SurfaceFilter, SurfaceItem, SurfaceLayer,
    SurfacePaint, SurfacePixmap, SurfaceReport, SurfaceShape, batch_reads_backdrop, check_balanced,
    check_region, surface_size,
};
use std::sync::Arc;
use vello_cpu::{RasterizerSettings, RenderContext, RenderMode, RenderSettings, Resources, TargetInit};
use vello_sparse_common::{
    filter_effects::{EdgeMode, Filter, FilterPrimitive},
    kurbo::{Affine, Rect},
    paint::{Image, ImageSource, PaintType},
    peniko::{Color, Extend, ImageAlphaType, ImageQuality, ImageSampler},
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
        for (item, _) in batch.items.iter().zip(skip).filter(|(_, skip)| !**skip) {
            match item {
                SurfaceItem::Draw(draw) => draw_item(&mut self.context, draw),
                SurfaceItem::PushLayer(layer) => push_layer(&mut self.context, layer),
                SurfaceItem::PopLayer => self.context.pop_layer(),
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
        for layer in stack {
            push_layer(&mut self.context, layer);
        }
        match item {
            SurfaceItem::Draw(draw) => draw_item(&mut self.context, draw),
            SurfaceItem::PushLayer(layer) => {
                push_layer(&mut self.context, layer);
                self.context.pop_layer();
            }
            SurfaceItem::PopLayer => {}
        }
        for _ in stack {
            self.context.pop_layer();
        }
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

fn push_layer(context: &mut RenderContext, layer: &SurfaceLayer) {
    context.set_transform(layer.transform);
    if let Some((_, rule)) = &layer.clip {
        context.set_fill_rule(*rule);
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
        layer.clip.as_ref().map(|(path, _)| path),
        Some(layer.blend),
        Some(layer.opacity),
        None,
        filter,
    );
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
