// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Projected runs share the original frame's resource and text plans. The
//! generated image is a transient paint, never a replacement user source.
use super::*;
use crate::projection::frame::{Frame, Surface};

type Paints = HashMap<usize, sparse::ImagePaint>;
type Admission = (Option<Frame>, images::FramePlan, text::TextPlan);

pub(super) fn prepare(
    state: &ImageState,
    text: &text::TextState,
    scene: &Scene,
    backend: VelloBackend,
) -> Result<Admission, SparseSessionError> {
    let limits = state.limits;
    budget(
        "scene complexity",
        scene.ops.len().saturating_add(scene.transforms.len()),
        limits.max_ops,
    )?;
    if scene
        .transforms
        .iter()
        .any(|t| t.plane().needs_projection())
    {
        // Check the caller's original layer depth, curve budget, device clips,
        // glyphs and image parameters before any geometry is expanded.
        super::super::validate_scene_operations(backend, scene, true)?;
        validate::before_projection(scene, limits)?;
    }
    let Some(mut frame) = Frame::prepare(scene, state.max_dimension, limits.max_viewport_pixels)
        .map_err(|reason| SparseSessionError::InvalidScene {
            op_index: None,
            reason,
        })?
    else {
        return Ok((None, state.plan(scene, backend)?, text.plan(scene)?));
    };
    let plan = state.plan(&frame.local, backend)?;
    let mut bytes = 0usize;
    for run in &frame.runs {
        let Some(out) = &run.output else { continue };
        for size in [run.size, out.size] {
            let pixels = (size[0] as usize).saturating_mul(size[1] as usize);
            budget("plane pixels", pixels, limits.max_viewport_pixels)?;
            bytes = bytes.saturating_add(pixels.saturating_mul(4));
        }
        // The local glyph run can be larger than its projected viewport.
        frame.local.viewport_width = frame.local.viewport_width.max(run.size[0]);
        frame.local.viewport_height = frame.local.viewport_height.max(run.size[1]);
    }
    budget("projection scratch", bytes, limits.max_cached_bytes)?;
    let text_plan = text.plan(&frame.local)?;
    frame.local.viewport_width = scene.viewport_width;
    frame.local.viewport_height = scene.viewport_height;
    Ok((Some(frame), plan, text_plan))
}

fn projected_paint(out: &Surface, source: ImageSource) -> sparse::ImagePaint {
    let SceneOp::Image(image) = &out.image else {
        unreachable!()
    };
    sparse::ImagePaint {
        image: Image {
            image: source,
            sampler: Default::default(),
        }
        .with_extend(Extend::Pad)
        .with_quality(ImageQuality::Low),
        transform: Affine::translate((image.x0 as f64, image.y0 as f64)),
    }
}

struct Batch<'a> {
    scene: &'a Scene,
    frame: Option<&'a Frame>,
    text_plan: &'a text::TextPlan,
}

impl Batch<'_> {
    fn runs(&self) -> impl Iterator<Item = (&crate::projection::frame::Run, &Surface)> {
        self.frame
            .into_iter()
            .flat_map(|f| &f.runs)
            .filter_map(|r| Some((r, r.output.as_ref()?)))
    }
    fn items(&self) -> impl Iterator<Item = (usize, &SceneOp)> {
        let outer = self.frame.into_iter().flat_map(|f| f.outer_ops());
        outer.chain(
            (self.frame.is_none())
                .then_some(self.scene)
                .into_iter()
                .flat_map(|s| s.ops.iter().enumerate()),
        )
    }

    fn record<'a, C: sparse::SparseContext + vello_sparse_text::GlyphRenderer>(
        &self,
        ctx: &mut C,
        text: &mut text::TextState,
        paints: &Paints,
        ops: impl Iterator<Item = (usize, &'a SceneOp)>,
        root: bool,
    ) -> Result<(), SparseSessionError> {
        let mut glyph_error = None;
        sparse::lower_indexed(ctx, self.scene, paints, ops, root, |context, index, run| {
            if glyph_error.is_none() {
                if let Err(error) =
                    text.draw(context, self.scene, run, &self.text_plan.runs[&index])
                {
                    glyph_error = Some(SparseSessionError::GlyphRender {
                        op_index: index,
                        reason: error.to_string(),
                    })
                }
            }
        });
        if let Some(e) = glyph_error {
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(feature = "vello-cpu")]
impl Surface {
    fn sample(&self, src: &Pixmap) -> Pixmap {
        let [w, h] = self.size;
        let mut dst = Pixmap::new(w as u16, h as u16);
        let data = src.data_as_u8_slice();
        let (width, height) = (i32::from(src.width()), i32::from(src.height()));
        for (i, rgba) in dst.data_as_u8_slice_mut().chunks_exact_mut(4).enumerate() {
            let Some([x, y]) = self
                .inverse
                .project_point([(i % w as usize) as f32 + 0.5, (i / w as usize) as f32 + 0.5])
            else {
                continue;
            };
            let (x, y) = (x - 0.5, y - 0.5);
            if x <= -1. || y <= -1. || x >= width as f32 || y >= height as f32 {
                continue;
            }
            let (a, b) = (x.floor() as i32, y.floor() as i32);
            let (u, v) = (x - a as f32, y - b as f32);
            let mut sum = [0.; 4];
            for (row, ry) in [(b, 1. - v), (b + 1, v)] {
                for (col, rx) in [(a, 1. - u), (a + 1, u)] {
                    if row < 0 || col < 0 || row >= height || col >= width {
                        continue;
                    }
                    let start = (row as usize * width as usize + col as usize) * 4;
                    for channel in 0..4 {
                        sum[channel] += rx * ry * data[start + channel] as f32;
                    }
                }
            }
            rgba.copy_from_slice(&sum.map(|v| v.round() as u8));
        }
        dst
    }
}

#[cfg(feature = "vello-cpu")]
impl CpuSession {
    pub(super) fn paint_planes(
        &mut self,
        scene: &Scene,
        frame: Option<&Frame>,
        text_plan: &text::TextPlan,
        mut paints: Paints,
    ) -> Result<Pixmap, SparseSessionError> {
        let batch = Batch {
            scene,
            frame,
            text_plan,
        };
        let mut raster = |mut context: vello_cpu::RenderContext, [w, h]: [u32; 2]| {
            context.flush();
            if let Some(error) = context.flattening_error() {
                return Err(SparseSessionError::CurveFlattening {
                    reason: error.to_string(),
                });
            }
            let mut target = Pixmap::new(w as u16, h as u16);
            context
                .render_checked(&mut target, &mut self.resources)
                .map_err(|error| SparseSessionError::CurveFlattening {
                    reason: error.to_string(),
                })?;
            Ok(target)
        };
        for (run, out) in batch.runs() {
            let mut context = vello_cpu::RenderContext::new(run.size[0] as u16, run.size[1] as u16);
            batch.record(
                &mut context,
                &mut self.text,
                &paints,
                run.range.clone().map(|i| (i, &scene.ops[i])),
                false,
            )?;
            let pixels = out.sample(&raster(context, run.size)?);
            paints.insert(
                run.range.start,
                projected_paint(out, ImageSource::Pixmap(Arc::new(pixels))),
            );
        }
        let mut context = vello_cpu::RenderContext::new(
            scene.viewport_width as u16,
            scene.viewport_height as u16,
        );
        batch.record(&mut context, &mut self.text, &paints, batch.items(), true)?;
        let result = raster(context, [scene.viewport_width, scene.viewport_height]);
        self.text.maintain();
        result
    }
}

#[cfg(feature = "vello-hybrid")]
impl HybridSession {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_planes(
        &mut self,
        scene: &Scene,
        frame: Option<&Frame>,
        text_plan: &text::TextPlan,
        mut paints: Paints,
        mut bindings: vello_hybrid::TextureBindings,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
    ) -> Result<(), SparseSessionError> {
        use crate::projection::gpu;
        let batch = Batch {
            scene,
            frame,
            text_plan,
        };
        let device = &self.device;
        let mut packets = Vec::new();
        let valid = |p: &vello_hybrid::Scene| {
            if let Some(error) = p.flattening_error() {
                return Err(SparseSessionError::CurveFlattening {
                    reason: error.to_string(),
                });
            }
            Ok(())
        };
        for (n, (run, out)) in batch.runs().enumerate() {
            let mut packet = vello_hybrid::Scene::new(run.size[0] as u16, run.size[1] as u16);
            batch.record(
                &mut packet,
                &mut self.text,
                &paints,
                run.range.clone().map(|i| (i, &scene.ops[i])),
                false,
            )?;
            valid(&packet)?;
            let id = vello_sparse_common::TextureId((self.state.cache.len() + n) as u64);
            let source = ImageSource::external_texture(
                id,
                vello_sparse_common::paint::TextureRegion::Full,
                true,
            );
            paints.insert(run.range.start, projected_paint(out, source));
            packets.push((id, run.size, out, packet));
        }
        let mut packet =
            vello_hybrid::Scene::new(scene.viewport_width as u16, scene.viewport_height as u16);
        batch.record(&mut packet, &mut self.text, &paints, batch.items(), true)?;
        valid(&packet)?;
        let mut draw = |packet: &vello_hybrid::Scene,
                        encoder: &mut wgpu::CommandEncoder,
                        target: &wgpu::Texture,
                        bindings: &vello_hybrid::TextureBindings| {
            self.renderer
                .render(
                    packet,
                    &mut self.resources,
                    encoder,
                    vello_hybrid::RenderTarget {
                        view: &target.create_view(&Default::default()),
                        depth_view: None,
                    },
                    bindings,
                    vello_hybrid::RenderOptions::default(),
                )
                .map_err(|e| SparseSessionError::HybridRender(e.to_string()))
        };
        if !packets.is_empty() {
            let pipeline = self.projection_pipeline.get_or_init(|| gpu::pipeline(device));
            for (id, size, out, local) in packets {
                // Sparse uploads shared buffers via queue writes: submit
                // this isolated packet before recording another into them.
                let input = gpu::texture(device, size, wgpu::TextureUsages::RENDER_ATTACHMENT);
                let mut commands = device.create_command_encoder(&Default::default());
                draw(&local, &mut commands, &input, &bindings)?;
                let projected = out.project_gpu(device, pipeline, &mut commands, &input);
                self.queue.submit([commands.finish()]);
                bindings.insert(id, projected.create_view(&Default::default()));
            }
        }
        let result = draw(&packet, encoder, target, &bindings);
        self.text.maintain();
        result
    }
}
