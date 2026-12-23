use std::collections::{HashMap, HashSet};
use vello::{
    AaConfig, AaSupport, RenderParams, Renderer, RendererOptions,
    peniko::{Color, ImageData},
};

use netrender_device::compositor::{LayerPresent, SurfaceKey};
use netrender_device::WgpuHandles;

use crate::scene::{ImageKey, Scene};
use crate::tile_cache::{TileCache, TileCoord, aabb_intersects};
use crate::vello_rasterizer::{
    ensure_classic_draw_stream, scene_to_vello_with_image_sources, CpuImageCache,
};

mod master;
mod motion;
mod retained;
mod diagnostics;

#[derive(Default)]
struct CompositorState {
    seen_last_frame: HashSet<SurfaceKey>,
    prev_bounds: HashMap<SurfaceKey, [f32; 4]>,
    was_segmented: bool,
}

pub struct VelloTileRasterizer {
    handles: WgpuHandles,
    vello_renderer: Renderer,
    tile_scenes: HashMap<TileCoord, vello::Scene>,
    image_data: CpuImageCache,
    image_overrides: HashMap<ImageKey, ImageData>,
    live_texture_registrations: usize,
    last_dirty_count: usize,
    last_dirty_tiles: Vec<TileCoord>,
    motion: motion::Motion,
    drew_whole: bool,
    master_pool: Option<MasterEntry>,
    master_allocations: usize,
    compositor_state: CompositorState,
    dirty_overlay_enabled: bool,
    dirty_overlay_window_frames: u32,
    last_timings: Option<crate::profiling::FrameTimings>,
    pub(crate) retained: retained::RetainedState,
}

struct MasterEntry {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
}

impl VelloTileRasterizer {
    pub fn new(handles: WgpuHandles) -> Result<Self, vello::Error> {
        let vello_renderer = Renderer::new(
            &handles.device,
            RendererOptions {
                use_cpu: false,
                antialiasing_support: AaSupport::area_only(),
                num_init_threads: None,
                pipeline_cache: None,
            },
        )?;
        Ok(Self {
            handles,
            vello_renderer,
            tile_scenes: HashMap::new(),
            image_data: CpuImageCache::default(),
            image_overrides: HashMap::new(),
            live_texture_registrations: 0,
            last_dirty_count: 0,
            last_dirty_tiles: Vec::new(),
            motion: motion::Motion::default(),
            drew_whole: false,
            master_pool: None,
            master_allocations: 0,
            compositor_state: CompositorState::default(),
            dirty_overlay_enabled: false,
            dirty_overlay_window_frames: 30,
            last_timings: None,
            retained: retained::RetainedState::default(),
        })
    }

    pub(crate) fn tile_scenes_mut(&mut self) -> &mut HashMap<TileCoord, vello::Scene> {
        &mut self.tile_scenes
    }

    pub fn last_timings(&self) -> Option<&crate::profiling::FrameTimings> {
        self.last_timings.as_ref()
    }

    pub fn set_dirty_overlay(&mut self, enabled: bool, window_frames: u32) {
        self.dirty_overlay_enabled = enabled;
        self.dirty_overlay_window_frames = window_frames.max(1);
    }

    pub fn dirty_overlay_enabled(&self) -> bool {
        self.dirty_overlay_enabled
    }

    pub fn dirty_overlay_window_frames(&self) -> u32 {
        self.dirty_overlay_window_frames
    }

    pub fn master_allocations(&self) -> usize {
        self.master_allocations
    }

    pub fn master_texture(&self) -> Option<&wgpu::Texture> {
        self.master_pool.as_ref().map(|e| &e.texture)
    }

    pub fn handles_ref(&self) -> &WgpuHandles {
        &self.handles
    }

    pub fn diff_compositor_surfaces(
        &self,
        scene: &Scene,
    ) -> (Vec<(SurfaceKey, [f32; 4])>, Vec<SurfaceKey>) {
        let mut declares = Vec::new();
        let mut destroys = Vec::new();

        let current_keys: HashSet<SurfaceKey> =
            scene.compositor_surfaces.iter().map(|s| s.key).collect();

        for s in &scene.compositor_surfaces {
            let prev = self.compositor_state.prev_bounds.get(&s.key).copied();
            if prev != Some(s.bounds) {
                declares.push((s.key, s.bounds));
            }
        }
        for key in &self.compositor_state.seen_last_frame {
            if !current_keys.contains(key) {
                destroys.push(*key);
            }
        }

        (declares, destroys)
    }

    pub fn build_layer_presents(&self, scene: &Scene, tile_cache: &TileCache) -> Vec<LayerPresent> {
        self.build_layer_presents_for_frame(scene, tile_cache, false)
    }

    pub(crate) fn build_layer_presents_for_frame(
        &self,
        scene: &Scene,
        tile_cache: &TileCache,
        segmented: bool,
    ) -> Vec<LayerPresent> {
        let mw = scene.viewport_width as f32;
        let mh = scene.viewport_height as f32;
        let all_dirty = segmented || self.compositor_state.was_segmented || self.drew_whole;
        scene
            .compositor_surfaces
            .iter()
            .map(|s| {
                let absent = !self.compositor_state.seen_last_frame.contains(&s.key);
                let bounds_changed =
                    self.compositor_state.prev_bounds.get(&s.key).copied() != Some(s.bounds);
                let dirty = all_dirty
                    || absent
                    || bounds_changed
                    || self.last_dirty_tiles.iter().any(|c| {
                        tile_cache
                            .tile_world_rect(*c)
                            .is_some_and(|tr| aabb_intersects(tr, s.bounds))
                    });

                let clamp = |v: f32, lo: f32, hi: f32| v.max(lo).min(hi);
                let mut x0 = clamp(s.bounds[0], 0.0, mw) as u32;
                let mut y0 = clamp(s.bounds[1], 0.0, mh) as u32;
                let mut x1 = clamp(s.bounds[2], 0.0, mw) as u32;
                let mut y1 = clamp(s.bounds[3], 0.0, mh) as u32;
                if x1 < x0 {
                    std::mem::swap(&mut x0, &mut x1);
                }
                if y1 < y0 {
                    std::mem::swap(&mut y0, &mut y1);
                }

                let origin_x = s.bounds[0];
                let origin_y = s.bounds[1];
                let world_transform = [
                    s.transform[0],
                    s.transform[1],
                    s.transform[2],
                    s.transform[3],
                    s.transform[4] + origin_x,
                    s.transform[5] + origin_y,
                ];
                LayerPresent {
                    key: s.key,
                    source_rect_in_master: [x0, y0, x1, y1],
                    world_transform,
                    clip: s.clip,
                    opacity: s.opacity,
                    dirty,
                }
            })
            .collect()
    }

    pub fn commit_compositor_state(&mut self, scene: &Scene) {
        self.commit_compositor_frame(scene, false);
    }

    pub(crate) fn commit_compositor_frame(&mut self, scene: &Scene, segmented: bool) {
        self.compositor_state.was_segmented = segmented;
        self.compositor_state.seen_last_frame =
            scene.compositor_surfaces.iter().map(|s| s.key).collect();
        self.compositor_state.prev_bounds = scene
            .compositor_surfaces
            .iter()
            .map(|s| (s.key, s.bounds))
            .collect();
    }

    pub fn register_texture(&mut self, key: ImageKey, texture: wgpu::Texture) {
        self.register_or_refresh_texture(key, texture);
    }

    pub(crate) fn register_or_refresh_texture(
        &mut self,
        key: ImageKey,
        texture: wgpu::Texture,
    ) -> bool {
        self.register_or_refresh_texture_with_alpha(
            key,
            texture,
            peniko::ImageAlphaType::Alpha,
        )
    }

    pub(crate) fn register_or_refresh_texture_with_alpha(
        &mut self,
        key: ImageKey,
        texture: wgpu::Texture,
        alpha_type: peniko::ImageAlphaType,
    ) -> bool {
        if self
            .image_overrides
            .get(&key)
            .is_some_and(|image| image.alpha_type == alpha_type)
            && self.refresh_texture(key, texture.clone())
        {
            return false;
        }
        self.remove_registered_texture(key);
        let mut image = self.vello_renderer.register_texture(texture);
        image.alpha_type = alpha_type;
        self.image_overrides.insert(key, image);
        self.live_texture_registrations += 1;
        self.invalidate_image_override_caches(&[key]);
        true
    }

    pub fn unregister_texture(&mut self, key: ImageKey) {
        self.remove_registered_texture(key);
    }

    pub(crate) fn remove_registered_texture(&mut self, key: ImageKey) -> bool {
        if let Some(image) = self.image_overrides.remove(&key) {
            self.vello_renderer.unregister_texture(image);
            self.live_texture_registrations = self.live_texture_registrations.saturating_sub(1);
            self.invalidate_image_override_caches(&[key]);
            true
        } else {
            false
        }
    }

    pub(crate) fn has_texture_override(&self, key: ImageKey) -> bool {
        self.image_overrides.contains_key(&key)
    }

    pub(crate) fn promote_texture_override(&mut self, temporary: ImageKey, stable: ImageKey) {
        let image = self
            .image_overrides
            .remove(&temporary)
            .expect("preflighted private image");
        if let Some(previous) = self.image_overrides.insert(stable, image) {
            self.vello_renderer.unregister_texture(previous);
            self.live_texture_registrations = self.live_texture_registrations.saturating_sub(1);
        }
        self.invalidate_image_override_caches(&[temporary, stable]);
    }

    pub fn refresh_texture(&mut self, key: ImageKey, texture: wgpu::Texture) -> bool {
        let Some(image) = self.image_overrides.get(&key) else {
            return false;
        };
        if [image.width, image.height] != [texture.width(), texture.height()] {
            return false;
        }
        self.vello_renderer.override_image(
            image,
            Some(wgpu::TexelCopyTextureInfoBase {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            }),
        );
        self.vello_renderer.mark_override_image_dirty(image);
        true
    }

    pub(crate) fn invalidate_image_override_caches(&mut self, keys: &[ImageKey]) {
        self.tile_scenes.clear();
        self.retained.invalidate_image_override_cache(keys);
    }

    pub fn last_dirty_count(&self) -> usize {
        self.last_dirty_count
    }

    pub fn live_texture_registrations(&self) -> usize {
        self.live_texture_registrations
    }

    pub fn cached_tile_count(&self) -> usize {
        self.tile_scenes.len()
    }

    pub fn render(
        &mut self,
        scene: &Scene,
        tile_cache: &mut TileCache,
        target_view: &wgpu::TextureView,
        base_color: Color,
    ) -> Result<(), vello::Error> {
        self.render_scaled(scene, tile_cache, target_view, base_color, 1.0)
    }

    pub fn render_scaled(
        &mut self,
        scene: &Scene,
        tile_cache: &mut TileCache,
        target_view: &wgpu::TextureView,
        base_color: Color,
        scale: f32,
    ) -> Result<(), vello::Error> {
        let mut tile_scenes = std::mem::take(&mut self.tile_scenes);
        let result = self.render_scaled_with(
            scene,
            tile_cache,
            &mut tile_scenes,
            target_view,
            base_color,
            scale,
        );
        self.tile_scenes = tile_scenes;
        result
    }

    pub fn render_scaled_with(
        &mut self,
        scene: &Scene,
        tile_cache: &mut TileCache,
        tile_scenes: &mut HashMap<TileCoord, vello::Scene>,
        target_view: &wgpu::TextureView,
        base_color: Color,
        scale: f32,
    ) -> Result<(), vello::Error> {
        use crate::profiling::{FrameTimings, Span};
        let total_span = Span::start("total");
        let mut timings = FrameTimings::empty();

        let mut master = self.build_master_scene_timed(
            scene,
            tile_cache,
            tile_scenes,
            &mut timings,
            if scale.is_finite() && scale > 0.0 {
                Some(if (scale - 1.0).abs() < 1e-3 {
                    1.0
                } else {
                    scale
                })
            } else {
                None
            },
        );

        let mut scaled_master = if (scale - 1.0).abs() >= 1e-3 {
            let mut s = vello::Scene::new();
            s.append(&master, Some(peniko::kurbo::Affine::scale(scale as f64)));
            Some(s)
        } else {
            None
        };
        let to_render = scaled_master.as_mut().unwrap_or(&mut master);
        ensure_classic_draw_stream(to_render);
        let target = target_view.texture();
        let render_w = target.width();
        let render_h = target.height();

        let vello_span = Span::start("vello_render");
        let result = self.vello_renderer.render_to_texture(
            &self.handles.device,
            &self.handles.queue,
            to_render,
            target_view,
            &RenderParams {
                base_color,
                width: render_w,
                height: render_h,
                antialiasing_method: AaConfig::Area,
            },
        );
        vello_span.stop_recording(&mut timings);

        timings.total = total_span.stop();
        self.last_timings = Some(timings);
        result
    }

    pub fn poll_curve_quality(&mut self) -> Result<(usize, u64), vello::Error> {
        self.vello_renderer
            .poll_curve_quality(&self.handles.device)?;
        Ok(self.vello_renderer.pending_curve_quality())
    }

    pub fn curve_quality_status(&self) -> (usize, u64) {
        self.vello_renderer.pending_curve_quality()
    }

    pub fn render_overlay_fragment(
        &mut self,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        base_color: Color,
    ) -> Result<(), vello::Error> {
        let mut overlay_scene = scene_to_vello_with_image_sources(
            scene,
            self.image_data.entries(),
            &self.image_overrides,
        );
        self.render_lowered_overlay(scene, &mut overlay_scene, target_view, base_color)
    }

    pub(crate) fn render_interleaved_segment(
        &mut self,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        include_retained: bool,
    ) -> Result<bool, vello::Error> {
        let mut overlay_scene = if include_retained && retained::has_fragments(scene) {
            self.lower_scene_with_fragments(scene).0
        } else {
            scene_to_vello_with_image_sources(
                scene,
                self.image_data.entries(),
                &self.image_overrides,
            )
        };
        if overlay_scene.encoding().draw_tags.is_empty() {
            return Ok(false);
        }
        self.render_lowered_overlay(scene, &mut overlay_scene, target_view, Color::TRANSPARENT)?;
        Ok(true)
    }

    fn render_lowered_overlay(
        &mut self,
        scene: &Scene,
        overlay_scene: &mut vello::Scene,
        target_view: &wgpu::TextureView,
        base_color: Color,
    ) -> Result<(), vello::Error> {
        ensure_classic_draw_stream(overlay_scene);
        self.vello_renderer.render_to_texture(
            &self.handles.device,
            &self.handles.queue,
            overlay_scene,
            target_view,
            &RenderParams {
                base_color,
                width: scene.viewport_width,
                height: scene.viewport_height,
                antialiasing_method: AaConfig::Area,
            },
        )
    }

    pub fn render_to_internal_master(
        &mut self,
        scene: &Scene,
        tile_cache: &mut TileCache,
        master_format: wgpu::TextureFormat,
        base_color: Color,
    ) -> Result<(&wgpu::Texture, &WgpuHandles), vello::Error> {
        use crate::profiling::{FrameTimings, Span};
        let total_span = Span::start("total");
        let mut timings = FrameTimings::empty();

        self.ensure_master_texture(scene.viewport_width, scene.viewport_height, master_format);

        let mut tile_scenes = std::mem::take(&mut self.tile_scenes);
        let mut master_scene = self.build_master_scene_timed(
            scene,
            tile_cache,
            &mut tile_scenes,
            &mut timings,
            Some(1.0),
        );
        self.tile_scenes = tile_scenes;
        ensure_classic_draw_stream(&mut master_scene);

        let entry = self
            .master_pool
            .as_ref()
            .expect("master_pool guaranteed by ensure_master_texture");
        let view = entry
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let vello_span = Span::start("vello_render");
        let result = self.vello_renderer.render_to_texture(
            &self.handles.device,
            &self.handles.queue,
            &master_scene,
            &view,
            &RenderParams {
                base_color,
                width: scene.viewport_width,
                height: scene.viewport_height,
                antialiasing_method: AaConfig::Area,
            },
        );
        vello_span.stop_recording(&mut timings);
        result?;

        timings.total = total_span.stop();
        self.last_timings = Some(timings);

        Ok((&self.master_pool.as_ref().unwrap().texture, &self.handles))
    }
}
