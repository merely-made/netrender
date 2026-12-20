use std::sync::Arc;

use crate::scene::{ImageKey, Scene};
use crate::tile_cache::TileCache;

use super::filters::{
    blur_kernel_plan_with_downscale, build_prefix_scene, has_backdrop_filter, has_element_filter,
    scene_uses_image_key, BACKDROP_FILTER_KEY_BASE,
};
use super::Renderer;

mod alpha;
mod backdrop;

impl Renderer {
    pub(crate) fn build_box_shadow_plan(
        &self,
        dim: u32,
        bounds: [f32; 4],
        corner_radius: f32,
        blur_radius_px: f32,
        invert: bool,
    ) -> (
        netrender_device::render_graph::ExecutionPlan,
        netrender_device::render_graph::ImageNode,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        use crate::filter::{blur_pass_callback, clip_rectangle_callback, make_bilinear_sampler};
        use netrender_device::render_graph::{ImageLoad, ImageUse, RenderGraph, TransientImageDesc};

        let device = self.wgpu_device.core.device.clone();
        let mask_format = wgpu::TextureFormat::Rgba8Unorm;
        let clip_pipe = self
            .wgpu_device
            .ensure_clip_rectangle(mask_format, true, invert);
        let blur_pipe = self.wgpu_device.ensure_brush_blur(mask_format);
        let sampler = make_bilinear_sampler(&device);

        let (level, passes, step_px) = blur_kernel_plan_with_downscale(blur_radius_px);
        let scaled_dim = (dim / level).max(1);
        let scaled_extent = wgpu::Extent3d {
            width: scaled_dim,
            height: scaled_dim,
            depth_or_array_layers: 1,
        };
        let full_extent = wgpu::Extent3d {
            width: dim,
            height: dim,
            depth_or_array_layers: 1,
        };
        let step_uv = step_px / scaled_dim as f32;

        let mut graph = RenderGraph::new();
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let mask = graph.transient_image(TransientImageDesc {
            size: full_extent,
            format: mask_format,
            usage,
            label: Some("box shadow mask".into()),
        });
        graph
            .add_plan_task(
                "box shadow mask",
                Vec::new(),
                ImageUse::color_attachment(mask, ImageLoad::Clear),
                clip_rectangle_callback(clip_pipe, bounds, corner_radius),
            )
            .expect("valid box-shadow mask task");

        let mut prev = mask;
        if level > 1 {
            let down = graph.transient_image(TransientImageDesc {
                size: scaled_extent,
                format: mask_format,
                usage,
                label: Some("box shadow downsample".into()),
            });
            graph
                .add_plan_task(
                    "box shadow downsample",
                    vec![ImageUse::sampled_read(prev)],
                    ImageUse::color_attachment(down, ImageLoad::Clear),
                    blur_pass_callback(blur_pipe.clone(), Arc::clone(&sampler), 0.0, 0.0),
                )
                .expect("valid box-shadow downsample task");
            prev = down;
        }

        for pass_index in 0..passes {
            let horizontal = graph.transient_image(TransientImageDesc {
                size: scaled_extent,
                format: mask_format,
                usage,
                label: Some(format!("box shadow horizontal {pass_index}")),
            });
            graph
                .add_plan_task(
                    format!("box shadow horizontal {pass_index}"),
                    vec![ImageUse::sampled_read(prev)],
                    ImageUse::color_attachment(horizontal, ImageLoad::Clear),
                    blur_pass_callback(blur_pipe.clone(), Arc::clone(&sampler), step_uv, 0.0),
                )
                .expect("valid box-shadow horizontal task");
            let vertical = graph.transient_image(TransientImageDesc {
                size: scaled_extent,
                format: mask_format,
                usage,
                label: Some(format!("box shadow vertical {pass_index}")),
            });
            graph
                .add_plan_task(
                    format!("box shadow vertical {pass_index}"),
                    vec![ImageUse::sampled_read(horizontal)],
                    ImageUse::color_attachment(vertical, ImageLoad::Clear),
                    blur_pass_callback(blur_pipe.clone(), Arc::clone(&sampler), 0.0, step_uv),
                )
                .expect("valid box-shadow vertical task");
            prev = vertical;
        }

        if level > 1 {
            let up = graph.transient_image(TransientImageDesc {
                size: full_extent,
                format: mask_format,
                usage,
                label: Some("box shadow upsample".into()),
            });
            graph
                .add_plan_task(
                    "box shadow upsample",
                    vec![ImageUse::sampled_read(prev)],
                    ImageUse::color_attachment(up, ImageLoad::Clear),
                    blur_pass_callback(blur_pipe, Arc::clone(&sampler), 0.0, 0.0),
                )
                .expect("valid box-shadow upsample task");
            prev = up;
        }

        let plan = graph.compile(&[prev]).expect("box-shadow plan is valid");
        (plan, prev)
    }

    pub(crate) fn execute_box_shadow_plan(
        &self,
        plan: netrender_device::render_graph::ExecutionPlan,
        output: netrender_device::render_graph::ImageNode,
    ) -> (
        wgpu::Texture,
        netrender_device::render_graph::ExecutionReport,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let device = self.wgpu_device.core.device.clone();
        let queue = self.wgpu_device.core.queue.clone();
        let (mut outputs, report) = plan
            .execute(&device, &queue, std::collections::HashMap::new())
            .expect("box-shadow graph is valid");
        (
            outputs.remove(&output).expect("final blur-pass output"),
            report,
        )
    }

    pub fn build_box_shadow_mask(
        &self,
        key: ImageKey,
        dim: u32,
        bounds: [f32; 4],
        corner_radius: f32,
        blur_radius_px: f32,
        invert: bool,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let (plan, output) =
            self.build_box_shadow_plan(dim, bounds, corner_radius, blur_radius_px, invert);
        let (blurred, _report) = self.execute_box_shadow_plan(plan, output);
        self.insert_image_vello(key, Arc::new(blurred));
    }
    pub(super) fn preprocess_filters(
        &self,
        scene: &Scene,
        rast: &mut crate::vello_tile_rasterizer::VelloTileRasterizer,
        tc: &mut TileCache,
    ) -> Result<Option<Scene>, crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        if !has_backdrop_filter(scene) && !has_element_filter(scene) {
            self.retire_unused_filter_slots(rast, &[]);
            return Ok(None);
        }
        let mut used: Vec<ImageKey> = Vec::new();
        let mut pre = if has_backdrop_filter(scene) {
            self.preprocess_backdrop_filters(scene, rast, tc, &mut used)?
        } else {
            scene.clone()
        };
        if has_element_filter(&pre) {
            let backdrop_keys = used.clone();
            pre = self.preprocess_element_filters(&pre, rast, tc, &backdrop_keys, &mut used)?;
        }
        self.retire_unused_filter_slots(rast, &used);
        Ok(Some(pre))
    }

    pub(super) fn publish_filter_texture(
        &self,
        rast: &mut crate::vello_tile_rasterizer::VelloTileRasterizer,
        tc: &mut TileCache,
        key: ImageKey,
        texture: wgpu::Texture,
        used: &mut Vec<ImageKey>,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        used.push(key);
        let mut slots = self
            .filter_image_slots
            .lock()
            .expect("filter_image_slots lock");
        let known = slots.contains(&key);
        let identity_changed = rast.register_or_refresh_texture_with_alpha(
            key,
            texture,
            peniko::ImageAlphaType::AlphaPremultiplied,
        );
        if known && identity_changed {
            tc.clear();
        }
        slots.insert(key);
    }

    pub(super) fn retire_unused_filter_slots(
        &self,
        rast: &mut crate::vello_tile_rasterizer::VelloTileRasterizer,
        used: &[ImageKey],
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let mut slots = self
            .filter_image_slots
            .lock()
            .expect("filter_image_slots lock");
        if slots.is_empty() {
            return;
        }
        let stale: Vec<ImageKey> = slots
            .iter()
            .copied()
            .filter(|k| !used.contains(k))
            .collect();
        for key in stale {
            rast.unregister_texture(key);
            slots.remove(&key);
        }
    }
    fn preprocess_backdrop_filters(
        &self,
        scene: &Scene,
        rast: &mut crate::vello_tile_rasterizer::VelloTileRasterizer,
        tc: &mut TileCache,
        used: &mut Vec<ImageKey>,
    ) -> Result<Scene, crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        use crate::scene::{SceneClip, SceneFilter, SceneImage, SceneOp, NO_CLIP, SHARP_CLIP};

        let mut processed = scene.clone();

        let backdrops: Vec<(usize, SceneFilter, [f32; 4])> = scene
            .ops
            .iter()
            .enumerate()
            .filter_map(|(i, op)| match op {
                SceneOp::PushLayer(l) => l.backdrop_filter.map(|f| {
                    let bounds = match &l.clip {
                        SceneClip::None => [
                            0.0,
                            0.0,
                            scene.viewport_width as f32,
                            scene.viewport_height as f32,
                        ],
                        SceneClip::Rect { rect, .. } => *rect,
                        SceneClip::Path(path) => path.local_aabb().unwrap_or([
                            0.0,
                            0.0,
                            scene.viewport_width as f32,
                            scene.viewport_height as f32,
                        ]),
                    };
                    (i, f, bounds)
                }),
                _ => None,
            })
            .collect();

        let mut next_key: ImageKey = BACKDROP_FILTER_KEY_BASE;

        let mut offset = 0_usize;

        for (orig_idx, filter, bounds) in backdrops {
            let prefix = build_prefix_scene(scene, orig_idx);

            let prefix_tex = self.render_scene_to_texture(rast, tc, &prefix)?;

            let (input, radius, mirrored) = match filter {
                SceneFilter::Blur(radius) => (prefix_tex, radius, false),
                SceneFilter::BackdropBlurMirrored(radius) => {
                    let valid_rect = matches!(&scene.ops[orig_idx], SceneOp::PushLayer(layer)
                        if layer.transform_id == 0 && matches!(&layer.clip, SceneClip::Rect { radii, .. } if radii.iter().all(|r| *r == 0.0)));
                    if !valid_rect
                        || !radius.is_finite()
                        || radius < 0.0
                        || !bounds.iter().all(|v| v.is_finite() && v.fract() == 0.0)
                        || bounds[0] < 0.0
                        || bounds[1] < 0.0
                        || bounds[2] > scene.viewport_width as f32
                        || bounds[3] > scene.viewport_height as f32
                        || bounds[0] >= bounds[2]
                        || bounds[1] >= bounds[3]
                    {
                        continue;
                    }
                    let cropped = self.crop_backdrop(&prefix_tex, bounds);
                    (cropped, radius, true)
                }
                _ => continue,
            };
            let blurred = self.build_blurred_image(input, radius, mirrored);

            while scene_uses_image_key(scene, next_key) {
                next_key = next_key.wrapping_sub(1);
            }
            self.publish_filter_texture(rast, tc, next_key, blurred, used);

            let vw = scene.viewport_width as f32;
            let vh = scene.viewport_height as f32;
            let uv = if mirrored {
                [0.0, 0.0, 1.0, 1.0]
            } else {
                [
                    bounds[0] / vw,
                    bounds[1] / vh,
                    bounds[2] / vw,
                    bounds[3] / vh,
                ]
            };

            let inject_idx = orig_idx + offset + 1;
            processed.ops.insert(
                inject_idx,
                SceneOp::Image(SceneImage {
                    x0: bounds[0],
                    y0: bounds[1],
                    x1: bounds[2],
                    y1: bounds[3],
                    uv,
                    color: [1.0, 1.0, 1.0, 1.0],
                    key: next_key,
                    transform_id: 0,
                    clip_rect: NO_CLIP,
                    clip_corner_radii: SHARP_CLIP,
                    clamp_to_uv: false,
                    nearest: false,
                }),
            );

            if let SceneOp::PushLayer(l) = &mut processed.ops[orig_idx + offset] {
                l.backdrop_filter = None;
            }

            offset += 1;
            next_key = next_key.wrapping_sub(1);
        }

        Ok(processed)
    }
    pub(super) fn render_scene_to_texture(
        &self,
        rast: &mut crate::vello_tile_rasterizer::VelloTileRasterizer,
        tc: &TileCache,
        scene: &Scene,
    ) -> Result<wgpu::Texture, crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let device = &self.wgpu_device.core.device;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("netrender D1 backdrop prefix"),
            size: wgpu::Extent3d {
                width: scene.viewport_width,
                height: scene.viewport_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let transparent = peniko::Color::new([0.0, 0.0, 0.0, 0.0]);
        let mut scratch_cache = TileCache::new(tc.tile_size());
        let mut scratch_scenes = std::collections::HashMap::new();
        rast.render_scaled_with(
            scene,
            &mut scratch_cache,
            &mut scratch_scenes,
            &view,
            transparent,
            1.0,
        )?;
        Ok(self.premultiply_filter_input(&texture))
    }
}
