// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Isolated draws and bitmap imports use the same renderer. Pixel passes bind
//! their parents directly, with a single submission per graph and no mapping.
use super::{FilteredSource, Op, SurfaceError};
use super::super::{GpuSurface, GpuSurfaceRenderer};
use wgpu::util::DeviceExt;

fn pipeline(device: &wgpu::Device) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("surface filter graph"),
        source: wgpu::ShaderSource::Wgsl(include_str!("kernel.wgsl").into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("surface filter graph"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn scratch(device: &wgpu::Device, size: wgpu::Extent3d) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("filter intermediate"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

impl FilteredSource {
    pub(in super::super) fn render_gpu(
        &self,
        r: &mut GpuSurfaceRenderer,
        w: u16,
        h: u16,
        depth: u32,
    ) -> Result<wgpu::Texture, SurfaceError> {
        self.check(w, h, depth)?;
        let mut raster = |batch: &super::SurfaceBatch| {
            let mut surface = GpuSurface::new(r, w.into(), h.into())?;
            let report = surface.apply_at(r, batch, depth + 1)?;
            if !report.refused.is_empty() {
                return Err(SurfaceError::Unflattenable);
            }
            Ok(surface.texture().clone())
        };
        let source = raster(&self.source)?;
        if self.graph.output() == 0 {
            return Ok(source);
        }
        let device = r.device().clone();
        let mut encoder = device.create_command_encoder(&Default::default());
        let result = self.graph.execute(source, |op, a, b, reuse| {
            let params = match op {
                Op::Pixel(params) => params,
                Op::Bitmap(image, rect, bounds) => {
                    let mut target = GpuSurface::new(r, w.into(), h.into())?;
                    let report =
                        target.apply_at(r, &Op::bitmap_batch(image, *rect, *bounds), depth + 1)?;
                    if !report.refused.is_empty() {
                        return Err(SurfaceError::Unflattenable);
                    }
                    return Ok(target.texture().clone());
                }
            };
            if params.len() * 4 > device.limits().max_storage_buffer_binding_size as usize {
                return Err(SurfaceError::Unsupported {
                    item: 0,
                    reason: "filter parameter buffer too large",
                });
            }
            let pipeline = r.filters.get_or_insert_with(|| pipeline(&device));
            let out = reuse
                .filter(|t| t.usage().contains(wgpu::TextureUsages::STORAGE_BINDING))
                .unwrap_or_else(|| scratch(&device, a.size()));
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("filter parameters"),
                contents: &params
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>(),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let views = [a, b, &out].map(|t| t.create_view(&Default::default()));
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("filter edges"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&views[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&views[1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&views[2]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: params.as_entire_binding(),
                    },
                ],
            });
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &group, &[]);
            compute.dispatch_workgroups(u32::from(w).div_ceil(8), u32::from(h).div_ceil(8), 1);
            Ok(out)
        })?;
        r.queue.submit([encoder.finish()]);
        Ok(result)
    }
}
