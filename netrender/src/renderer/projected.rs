// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

use super::{ColorLoad, Renderer, filters::scene_uses_image_key};
use crate::{
    Scene, SceneOp, SceneBlendMode, TileCache, VelloError,
    projection::{frame::Frame, gpu},
    vello_tile_rasterizer::VelloTileRasterizer,
};

fn invalid(reason: &'static str) -> VelloError {
    wgpu::Error::Validation {
        source: reason.into(),
        description: reason.into(),
    }
    .into()
}

impl Renderer {
    pub(super) fn render_projected(
        &self,
        rast: &mut VelloTileRasterizer,
        tc: &TileCache,
        scene: &Scene,
        target: &wgpu::TextureView,
        clear: ColorLoad,
        scale: f32,
    ) -> Result<(), VelloError> {
        let device = &self.wgpu_device.core.device;
        let queue = &self.wgpu_device.core.queue;
        let dim = device.limits().max_texture_dimension_2d;
        let Some(mut frame) =
            Frame::prepare(scene, dim, (dim as usize).saturating_pow(2)).map_err(invalid)?
        else {
            unreachable!()
        };
        let pipeline = self.projection_pipeline.get_or_init(|| gpu::pipeline(device));
        let mut keys = Vec::new();
        // The ordinary retained tiles must never remember a transient texture.
        // Release every registered image even when a later pass fails.
        let result = (|| {
            let mut key = 0x4000_0000_0000_0000u64;
            let mut plane = Scene {
                ops: Vec::new(),
                transforms: frame.local.transforms.clone(),
                fonts: scene.fonts.clone(),
                image_sources: scene.image_sources.clone(),
                root_alpha: 1.,
                root_blend_mode: SceneBlendMode::Normal,
                ..Scene::new(1, 1)
            };
            for run in &mut frame.runs {
                let Some(out) = &mut run.output else { continue };
                if out.size.iter().any(|&v| v > dim) {
                    return Err(invalid("projection exceeds texture limit"));
                }
                plane.viewport_width = run.size[0];
                plane.viewport_height = run.size[1];
                plane.ops.clear();
                plane
                    .ops
                    .extend_from_slice(&frame.local.ops[run.range.clone()]);
                let input = self.render_scene_to_texture(rast, tc, &plane)?;
                let mut encoder = device.create_command_encoder(&Default::default());
                let texture = out.project_gpu(device, pipeline, &mut encoder, &input);
                queue.submit([encoder.finish()]);
                while scene.image_sources.contains_key(&key)
                    || scene_uses_image_key(scene, key)
                    || rast.has_texture_override(key)
                {
                    key += 1;
                }
                let SceneOp::Image(image) = &mut out.image else {
                    unreachable!()
                };
                image.key = key;
                rast.register_or_refresh_texture_with_alpha(
                    key,
                    texture,
                    peniko::ImageAlphaType::AlphaPremultiplied,
                );
                keys.push(key);
                key += 1;
            }
            frame.local.ops = frame.outer_ops().map(|(_, op)| op.clone()).collect();
            self.render_vello_inner(
                rast,
                &mut TileCache::new(tc.tile_size()),
                &mut Default::default(),
                &frame.local,
                target,
                clear,
                scale,
            )
        })();
        for key in keys {
            rast.unregister_texture(key);
        }
        result
    }
}
