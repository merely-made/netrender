// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The GPU surface: two textures on the host's device, drawn by the sparse
//! GPU renderer. Source-over batches draw onto the front texture; a batch
//! that reads the retained pixels draws the front as its backdrop into the
//! back texture, and the two swap. One renderer serves every surface.

use super::{
    CpuSurface, SurfaceBatch, SurfaceError, SurfaceItem, SurfacePixmap, SurfaceReport,
    check_balanced, check_region,
    record::{self, Recorder},
    reads_backdrop_at_root, surface_size,
};
use std::{collections::HashMap, sync::Arc};
use vello_hybrid::{
    ClearSettings, RenderOptions, RenderTarget, RenderTargetConfig, Renderer, Resources,
    TargetInit, TextureBindings,
};
use vello_sparse_common::{
    TextureId,
    filter_effects::Filter,
    kurbo::{Affine, BezPath, Rect, Stroke},
    paint::{ImageSource, PaintType, TextureRegion},
    peniko::{BlendMode, Fill},
};

/// The texture id the retained pixels bind to in a backdrop recording.
const BACKDROP: TextureId = TextureId(u64::MAX);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The sparse GPU renderer and its scene, shared by every GPU surface on
/// one device.
pub struct GpuSurfaceRenderer {
    device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) filters: Option<wgpu::ComputePipeline>,
    renderer: Renderer,
    resources: Resources,
    scene: vello_hybrid::Scene,
}

impl std::fmt::Debug for GpuSurfaceRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuSurfaceRenderer").finish_non_exhaustive()
    }
}

impl GpuSurfaceRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (renderer, resources) = Renderer::new(
            device,
            queue,
            &RenderTargetConfig {
                format: FORMAT,
                width: 1,
                height: 1,
            },
        );
        Self {
            device: device.clone(),
            queue: queue.clone(),
            filters: None,
            renderer,
            resources,
            scene: vello_hybrid::Scene::new(1, 1),
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }
}

/// A persistent GPU raster target. Its front texture is what compositing
/// samples; it changes identity when a backdrop batch swaps.
pub struct GpuSurface {
    front: wgpu::Texture,
    back: Option<wgpu::Texture>,
    width: u16,
    height: u16,
    /// Image paints uploaded by the last batch, by pixmap identity.
    images: HashMap<usize, (Arc<SurfacePixmap>, wgpu::Texture)>,
    generation: u64,
}

impl std::fmt::Debug for GpuSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuSurface")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("generation", &self.generation)
            .finish()
    }
}

impl GpuSurface {
    /// A transparent-black surface on the renderer's device.
    ///
    /// # Errors
    /// `Size` when a side is zero, above `u16::MAX`, or above the device's
    /// texture limit.
    pub fn new(r: &GpuSurfaceRenderer, width: u32, height: u32) -> Result<Self, SurfaceError> {
        let (w, h) = surface_size(width, height)?;
        let limit = r.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(SurfaceError::Size { width, height });
        }
        // New textures start zeroed: transparent black.
        let front = target(&r.device, w, h);
        Ok(Self {
            front,
            back: None,
            width: w,
            height: h,
            images: HashMap::new(),
            generation: 0,
        })
    }

    /// A GPU copy of a CPU surface's pixels.
    ///
    /// # Errors
    /// As [`GpuSurface::new`].
    pub fn upload(r: &GpuSurfaceRenderer, cpu: &CpuSurface) -> Result<Self, SurfaceError> {
        let mut surface = Self::new(r, u32::from(cpu.width()), u32::from(cpu.height()))?;
        write_region(
            r,
            &surface.front,
            [0, 0, u32::from(cpu.width()), u32::from(cpu.height())],
            cpu.pixmap().data_as_u8_slice(),
        );
        surface.generation = cpu.generation();
        Ok(surface)
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    /// Bumped by every change to the pixels.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The texture holding the current pixels, premultiplied RGBA8.
    pub fn texture(&self) -> &wgpu::Texture {
        &self.front
    }

    /// Draw a batch onto the existing pixels and submit it. Refusals and
    /// errors are as [`CpuSurface::apply`].
    ///
    /// # Errors
    /// `Device` when the renderer rejects the recording.
    pub fn apply(
        &mut self,
        r: &mut GpuSurfaceRenderer,
        batch: &SurfaceBatch,
    ) -> Result<SurfaceReport, SurfaceError> {
        self.apply_at(r, batch, 0)
    }
    pub(super) fn apply_at(
        &mut self,
        r: &mut GpuSurfaceRenderer,
        batch: &SurfaceBatch,
        depth: u32,
    ) -> Result<SurfaceReport, SurfaceError> {
        check_balanced(batch)?;
        let mut report = SurfaceReport::default();
        for range in record::segments(batch) {
            let start = range.start;
            let segment = self.apply_segment(r, &batch.items[range], depth)?;
            report.backdrop |= segment.backdrop;
            report
                .refused
                .extend(segment.refused.into_iter().map(|index| index + start));
        }
        Ok(report)
    }

    fn apply_segment(
        &mut self,
        r: &mut GpuSurfaceRenderer,
        items: &[SurfaceItem],
        depth: u32,
    ) -> Result<SurfaceReport, SurfaceError> {
        let ready = record::prepare(items, |source, index| {
            let id = TextureId(u64::MAX - 1 - index as u64);
            Ok((id, source.render_gpu(r, self.width, self.height, depth)?))
        })?;
        let reads = reads_backdrop_at_root(items);
        r.scene.reset_and_resize(self.width, self.height);
        let mut rec = GpuRecorder {
            ready: &ready,
            scene: &mut r.scene,
            images: Vec::new(),
            reads,
        };
        let mut skip = vec![false; items.len()];
        let mut refused = Vec::new();
        record::record(&mut rec, items, &skip, reads);
        if rec.failed() {
            refused = record::probe(&mut rec, items, &mut skip);
            rec.images.clear();
            record::record(&mut rec, items, &skip, reads);
            if rec.failed() {
                r.scene.reset();
                return Err(SurfaceError::Unflattenable);
            }
        }
        let images = std::mem::take(&mut rec.images);
        let mut bindings = TextureBindings::new();
        let mut kept = HashMap::new();
        for (index, pixels) in images.iter().enumerate() {
            let key = Arc::as_ptr(pixels) as usize;
            let texture = match self.images.remove(&key) {
                Some((held, texture)) if Arc::ptr_eq(&held, pixels) => texture,
                _ => image_texture(r, pixels),
            };
            bindings.insert(
                TextureId(index as u64),
                texture.create_view(&Default::default()),
            );
            kept.insert(key, (pixels.clone(), texture));
        }
        self.images = kept;
        for (id, texture) in ready.values() {
            bindings.insert(*id, texture.create_view(&Default::default()));
        }
        if reads {
            bindings.insert(BACKDROP, self.front.create_view(&Default::default()));
        }
        let target_texture = if reads {
            self.back
                .take()
                .unwrap_or_else(|| target(&r.device, self.width, self.height))
        } else {
            self.front.clone()
        };
        let mut options = RenderOptions::default();
        options.target_init = if reads {
            TargetInit::Clear(ClearSettings::default())
        } else {
            TargetInit::SrcOver
        };
        let mut encoder = r.device.create_command_encoder(&Default::default());
        let view = target_texture.create_view(&Default::default());
        let result = r.renderer.render(
            &r.scene,
            &mut r.resources,
            &mut encoder,
            RenderTarget {
                view: &view,
                depth_view: None,
            },
            &bindings,
            options,
        );
        r.scene.reset();
        if let Err(error) = result {
            if reads {
                self.back = Some(target_texture);
            }
            return Err(SurfaceError::Device(error.to_string()));
        }
        r.queue.submit([encoder.finish()]);
        if reads {
            self.back = Some(std::mem::replace(&mut self.front, target_texture));
        }
        self.generation = self.generation.wrapping_add(1);
        Ok(SurfaceReport {
            backdrop: reads,
            refused,
        })
    }

    /// Copy premultiplied RGBA8 pixels out of `[x, y, width, height]`.
    /// This waits for the GPU.
    ///
    /// # Errors
    /// `Region` as [`CpuSurface::read`], `Device` when the readback fails.
    pub fn read(
        &self,
        r: &GpuSurfaceRenderer,
        region: [u32; 4],
        out: &mut [u8],
    ) -> Result<(), SurfaceError> {
        check_region((self.width, self.height), region, out.len())?;
        super::readback::read(&r.device, &r.queue, &self.front, region, out)
    }

    /// A CPU surface holding these pixels. This waits for the GPU.
    ///
    /// # Errors
    /// As [`CpuSurface::new`] and [`GpuSurface::read`].
    pub fn download(&self, r: &GpuSurfaceRenderer) -> Result<CpuSurface, SurfaceError> {
        let (w, h) = (u32::from(self.width), u32::from(self.height));
        let mut pixels = vec![0; w as usize * h as usize * 4];
        self.read(r, [0, 0, w, h], &mut pixels)?;
        let mut cpu = CpuSurface::new(w, h)?;
        cpu.write([0, 0, w, h], &pixels)?;
        Ok(cpu)
    }

    /// Replace pixels in `[x, y, width, height]` with premultiplied RGBA8,
    /// without compositing.
    ///
    /// # Errors
    /// As [`CpuSurface::write`].
    pub fn write(
        &mut self,
        r: &GpuSurfaceRenderer,
        region: [u32; 4],
        pixels: &[u8],
    ) -> Result<(), SurfaceError> {
        check_region((self.width, self.height), region, pixels.len())?;
        if pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] > px[3] || px[1] > px[3] || px[2] > px[3])
        {
            return Err(SurfaceError::NotPremultiplied);
        }
        write_region(r, &self.front, region, pixels);
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// Clear to transparent black.
    pub fn clear(&mut self, r: &GpuSurfaceRenderer) {
        let mut encoder = r.device.create_command_encoder(&Default::default());
        let view = self.front.create_view(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("NetRender GPU surface clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        r.queue.submit([encoder.finish()]);
        self.generation = self.generation.wrapping_add(1);
    }
}

/// The GPU scene as a recorder: images bind as external textures in the
/// order the recording first meets them.
struct GpuRecorder<'a> {
    ready: &'a std::collections::HashMap<usize, (TextureId, wgpu::Texture)>,
    scene: &'a mut vello_hybrid::Scene,
    images: Vec<Arc<SurfacePixmap>>,
    reads: bool,
}

impl Recorder for GpuRecorder<'_> {
    fn reset(&mut self) {
        self.scene.reset();
    }
    fn set_transform(&mut self, transform: Affine) {
        self.scene.set_transform(transform);
    }
    fn set_paint_transform(&mut self, transform: Affine) {
        self.scene.set_paint_transform(transform);
    }
    fn set_paint(&mut self, paint: PaintType) {
        self.scene.set_paint(paint);
    }
    fn set_fill_rule(&mut self, rule: Fill) {
        self.scene.set_fill_rule(rule);
    }
    fn set_stroke(&mut self, stroke: Stroke) {
        self.scene.set_stroke(stroke);
    }
    fn fill_path(&mut self, path: &BezPath) {
        self.scene.fill_path(path);
    }
    fn stroke_path(&mut self, path: &BezPath) {
        self.scene.stroke_path(path);
    }
    fn fill_rect(&mut self, rect: &Rect) {
        self.scene.fill_rect(rect);
    }
    fn push_layer(
        &mut self,
        clip: Option<&BezPath>,
        blend: Option<BlendMode>,
        opacity: Option<f32>,
        filter: Option<Filter>,
    ) {
        self.scene.push_layer(clip, blend, opacity, None, filter);
    }
    fn pop_layer(&mut self) {
        self.scene.pop_layer();
    }
    fn flush(&mut self) {}
    fn failed(&self) -> bool {
        self.scene.flattening_error().is_some()
    }
    fn size(&self) -> (u16, u16) {
        (self.scene.width(), self.scene.height())
    }
    fn filtered(&self, source: &Arc<super::graph::FilteredSource>) -> ImageSource {
        let held = &self.ready[&(Arc::as_ptr(source) as usize)];
        ImageSource::external_texture(held.0, TextureRegion::Full, true)
    }
    fn image_source(&mut self, pixels: &Arc<SurfacePixmap>) -> ImageSource {
        let index = match self.images.iter().position(|p| Arc::ptr_eq(p, pixels)) {
            Some(index) => index,
            None => {
                self.images.push(pixels.clone());
                self.images.len() - 1
            }
        };
        ImageSource::external_texture(
            TextureId(index as u64),
            TextureRegion::Full,
            pixels.may_have_transparency(),
        )
    }
    fn backdrop(&mut self) -> Option<ImageSource> {
        self.reads
            .then(|| ImageSource::external_texture(BACKDROP, TextureRegion::Full, true))
    }
}

fn target(device: &wgpu::Device, width: u16, height: u16) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("NetRender GPU surface"),
        size: extent(u32::from(width), u32::from(height)),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn image_texture(r: &GpuSurfaceRenderer, pixels: &SurfacePixmap) -> wgpu::Texture {
    let texture = r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("NetRender GPU surface image"),
        size: extent(u32::from(pixels.width()), u32::from(pixels.height())),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let region = [0, 0, u32::from(pixels.width()), u32::from(pixels.height())];
    write_region(r, &texture, region, pixels.data_as_u8_slice());
    texture
}

fn write_region(
    r: &GpuSurfaceRenderer,
    texture: &wgpu::Texture,
    [x, y, w, h]: [u32; 4],
    pixels: &[u8],
) {
    r.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        extent(w, h),
    );
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}
