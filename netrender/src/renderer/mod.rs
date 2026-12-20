pub(crate) mod init;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use netrender_device::compositor::{Compositor, PresentedFrame};
use netrender_device::WgpuDevice;

use crate::external_texture::{
    ExternalImageStagingPipeline, ExternalTextureComposite, ExternalTexturePipeline,
    ExternalTexturePlacement, SourceAlpha, external_texture_commands, stage_external_image,
};
use netrender_device::render_graph::{ImageLoad, ImageUse, RenderGraph};
use crate::scene::{ImageKey, Scene};
use crate::tile_cache::TileCache;

mod filter_chain;
mod projected;
mod filter_passes;
mod filters;
mod output_reuse;
mod diagnostics;
pub use diagnostics::{ClassicQualityObservation, GpuReport, GpuStatus, WorkSpan as DiagnosticWorkSpan};
mod rg2b;
#[allow(dead_code)]
pub(crate) mod rg2c;

pub(crate) use rg2b::RasterExecution;

use filters::{make_external_tail_target, scene_segment_fragment, scene_tail_fragment};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedFragmentError {
    Unavailable,
    NestedFragment,
    MissingFragment { id: crate::scene::FragmentId },
}

impl std::fmt::Display for RetainedFragmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => write!(f, "Classic retained fragments are unavailable"),
            Self::NestedFragment => write!(f, "nested retained fragments are not supported"),
            Self::MissingFragment { id } => write!(f, "retained fragment {id} is not registered"),
        }
    }
}

impl std::error::Error for RetainedFragmentError {}

pub struct Renderer {
    pub wgpu_device: WgpuDevice,
    #[cfg(not(feature = "classic-vello"))]
    pub(crate) unavailable: std::convert::Infallible,
    pub(crate) tile_cache: Option<Mutex<TileCache>>,
    pub(crate) tile_cache_tile_size: Option<u32>,
    pub(crate) surface_tiles: Mutex<SurfaceTiles>,
    pub(crate) vello_rasterizer: Option<Mutex<crate::vello_tile_rasterizer::VelloTileRasterizer>>,
    projection_pipeline: std::sync::OnceLock<wgpu::ComputePipeline>,
    pub(crate) external_texture_pipelines:
        Mutex<HashMap<wgpu::TextureFormat, ExternalTexturePipeline>>,
    external_images: Mutex<HashMap<ImageKey, ExternalImageState>>,
    external_image_staging_pipeline: Mutex<Option<ExternalImageStagingPipeline>>,
    pub(crate) filter_image_slots: Mutex<HashSet<ImageKey>>,
}

#[derive(Clone, Copy)]
struct ExternalImageState {
    size: [u32; 2],
    generation: u64,
}

#[derive(Default)]
pub(crate) struct SurfaceTiles {
    pub(crate) clock: u64,
    pub(crate) map: HashMap<u64, SurfaceTileState>,
}

impl SurfaceTiles {
    fn invalidate(&mut self, surface: u64) -> bool {
        self.map.remove(&surface).is_some()
    }
}

pub(crate) struct SurfaceTileState {
    pub(crate) tile_cache: TileCache,
    pub(crate) tile_scenes: HashMap<crate::tile_cache::TileCoord, vello::Scene>,
    pub(crate) last_used: u64,
}

const MAX_SURFACE_TILE_STATES: usize = 64;

pub enum ColorLoad {
    Clear(wgpu::Color),
    Load,
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct OpaqueTenantMetadata {
    pub tenant_name: String,
    pub producer_path: String,
    pub fallback_count: u64,
    pub scene_op_boundary: usize,
    pub placement: ExternalTexturePlacement,
    pub caller_reported_physical_submission_count: Option<u64>,
}

impl OpaqueTenantMetadata {
    pub fn new(
        tenant_name: impl Into<String>,
        producer_path: impl Into<String>,
        fallback_count: u64,
        scene_op_boundary: usize,
        placement: ExternalTexturePlacement,
    ) -> Self {
        Self {
            tenant_name: tenant_name.into(),
            producer_path: producer_path.into(),
            fallback_count,
            scene_op_boundary,
            placement,
            caller_reported_physical_submission_count: None,
        }
    }

    pub fn with_reported_physical_submission_count(mut self, count: u64) -> Self {
        self.caller_reported_physical_submission_count = Some(count);
        self
    }
}

#[non_exhaustive]
pub struct OpaqueTenantInput<'a> {
    pub texture: &'a wgpu::Texture,
    pub metadata: OpaqueTenantMetadata,
}

impl<'a> OpaqueTenantInput<'a> {
    pub fn new(texture: &'a wgpu::Texture, metadata: OpaqueTenantMetadata) -> Self {
        Self { texture, metadata }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpaqueTenantReceipt {
    pub tenant_name: String,
    pub producer_path: String,
    pub fallback_count: u64,
    pub scene_op_boundary: usize,
    pub caller_reported_physical_submission_count: Option<u64>,
    pub logical_opaque_producer_boundaries: usize,
    pub graph_encoder_batches: usize,
    pub graph_submission_boundaries: usize,
    pub logical_plan_dump: String,
}

impl Default for ColorLoad {
    fn default() -> Self {
        Self::Clear(wgpu::Color::TRANSPARENT)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ExternalImagePromotion {
    pub temporary: ImageKey,
    pub stable: ImageKey,
    pub size: [u32; 2],
    pub generation: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalImagePromotionError {
    AliasedKeys,
    Unavailable,
    MissingPrivateImage(ImageKey),
    StalePrivateImage(ImageKey),
    ForeignStableImage(ImageKey),
}

impl Renderer {
    pub fn promote_external_images(
        &self,
        moves: &[ExternalImagePromotion],
    ) -> Result<(), ExternalImagePromotionError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let mut sources = std::collections::HashSet::new();
        let mut destinations = std::collections::HashSet::new();
        for item in moves {
            if item.temporary == item.stable
                || !sources.insert(item.temporary)
                || !destinations.insert(item.stable)
            {
                return Err(ExternalImagePromotionError::AliasedKeys);
            }
        }
        if sources.iter().any(|key| destinations.contains(key)) {
            return Err(ExternalImagePromotionError::AliasedKeys);
        }
        let Some(rasterizer) = &self.vello_rasterizer else {
            return Err(ExternalImagePromotionError::Unavailable);
        };
        let mut images = self.external_images.lock().expect("external_images lock");
        let mut rasterizer = rasterizer.lock().expect("vello_rasterizer lock");
        for item in moves {
            let Some(actual) = images.get(&item.temporary) else {
                return Err(ExternalImagePromotionError::MissingPrivateImage(
                    item.temporary,
                ));
            };
            if actual.size != item.size || actual.generation != item.generation {
                return Err(ExternalImagePromotionError::StalePrivateImage(
                    item.temporary,
                ));
            }
            if !rasterizer.has_texture_override(item.temporary) {
                return Err(ExternalImagePromotionError::MissingPrivateImage(
                    item.temporary,
                ));
            }
            if images.contains_key(&item.stable) != rasterizer.has_texture_override(item.stable) {
                return Err(ExternalImagePromotionError::ForeignStableImage(item.stable));
            }
        }
        for item in moves {
            rasterizer.promote_texture_override(item.temporary, item.stable);
            let state = images
                .remove(&item.temporary)
                .expect("preflighted private image");
            images.insert(item.stable, state);
        }
        drop(rasterizer);
        drop(images);
        if !moves.is_empty() {
            self.invalidate_external_image_tile_caches();
        }
        Ok(())
    }

    pub fn stage_external_image(
        &self,
        key: ImageKey,
        source_view: &wgpu::TextureView,
        source_size: [u32; 2],
        alpha: SourceAlpha,
        generation: u64,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let size = [source_size[0].max(1), source_size[1].max(1)];
        let previous = self
            .external_images
            .lock()
            .expect("external_images lock")
            .get(&key)
            .copied();
        if previous.is_some_and(|state| state.size == size && state.generation == generation) {
            return;
        }
        let mut staging_pipeline = self
            .external_image_staging_pipeline
            .lock()
            .expect("external_image_staging_pipeline lock");
        let pipeline = staging_pipeline.get_or_insert_with(|| {
            ExternalImageStagingPipeline::new(&self.wgpu_device.core.device)
        });
        let staged = stage_external_image(
            &self.wgpu_device.core.device,
            &self.wgpu_device.core.queue,
            pipeline,
            source_view,
            size,
            alpha,
        );
        drop(staging_pipeline);
        let rast_mutex = self.vello_rasterizer.as_ref().expect(
            "Renderer::stage_external_image requires NetrenderOptions::enable_vello = true",
        );
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let new_image_identity =
            previous.is_none() || previous.is_some_and(|state| state.size != size);
        if new_image_identity && previous.is_some() {
            rast.unregister_texture(key);
            rast.register_texture(key, staged);
        } else if !rast.refresh_texture(key, staged.clone()) {
            rast.register_texture(key, staged);
        }
        drop(rast);
        if new_image_identity {
            self.invalidate_external_image_tile_caches();
        }
        self.external_images
            .lock()
            .expect("external_images lock")
            .insert(key, ExternalImageState { size, generation });
    }

    pub fn unregister_external_image(&self, key: ImageKey) -> bool {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let removed = self
            .external_images
            .lock()
            .expect("external_images lock")
            .remove(&key)
            .is_some();
        if removed {
            if let Some(rast_mutex) = &self.vello_rasterizer {
                let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
                rast.unregister_texture(key);
            }
            self.invalidate_external_image_tile_caches();
        }
        removed
    }

    fn invalidate_external_image_tile_caches(&self) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        if let Some(tc) = &self.tile_cache {
            tc.lock().expect("tile_cache lock").clear();
        }
        self.surface_tiles
            .lock()
            .expect("surface_tiles lock")
            .map
            .clear();
    }

    pub fn tile_cache(&self) -> Option<&Mutex<TileCache>> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.tile_cache.as_ref()
    }

    pub fn invalidate_surface_tiles(&self, surface: u64) -> bool {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.surface_tiles
            .lock()
            .expect("surface_tiles lock")
            .invalidate(surface)
    }
    pub fn insert_image_vello(&self, key: ImageKey, texture: Arc<wgpu::Texture>) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self
            .vello_rasterizer
            .as_ref()
            .expect("Renderer::insert_image_vello requires enable_vello = true");
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let identity_changed = rast.register_or_refresh_texture(key, (*texture).clone());
        drop(rast);
        if identity_changed {
            self.invalidate_external_image_tile_caches();
        }
    }

    pub fn unregister_image_vello(&self, key: ImageKey) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let Some(rast_mutex) = self.vello_rasterizer.as_ref() else {
            return;
        };
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let removed = rast.remove_registered_texture(key);
        drop(rast);
        if removed {
            self.invalidate_external_image_tile_caches();
        }
    }

    pub fn poll_vello_curve_quality(&self) -> Result<Option<(usize, u64)>, vello::Error> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let Some(rast_mutex) = &self.vello_rasterizer else {
            return Ok(None);
        };
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        rast.poll_curve_quality().map(Some)
    }

    pub fn vello_curve_quality_status(&self) -> Option<(usize, u64)> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.curve_quality_status())
    }

    pub fn vello_last_dirty_count(&self) -> Option<usize> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.last_dirty_count())
    }

    pub fn vello_cached_tile_count(&self) -> Option<usize> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.cached_tile_count())
    }

    pub fn vello_live_texture_registrations(&self) -> Option<usize> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.live_texture_registrations())
    }

    pub fn register_fragment(&self, fragment: crate::scene::SceneFragment) -> Option<u64> {
        self.try_register_fragment(fragment).ok()
    }

    pub fn try_register_fragment(
        &self,
        fragment: crate::scene::SceneFragment,
    ) -> Result<u64, RetainedFragmentError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self
            .vello_rasterizer
            .as_ref()
            .ok_or(RetainedFragmentError::Unavailable)?;
        if fragment.has_nested_retained_placement() {
            return Err(RetainedFragmentError::NestedFragment);
        }
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Ok(rast.retained.register(fragment))
    }

    pub fn update_fragment(&self, id: u64, fragment: crate::scene::SceneFragment) -> Option<bool> {
        match self.try_update_fragment(id, fragment) {
            Ok(()) => Some(true),
            Err(RetainedFragmentError::Unavailable) => None,
            Err(_) => Some(false),
        }
    }

    pub fn try_update_fragment(
        &self,
        id: u64,
        fragment: crate::scene::SceneFragment,
    ) -> Result<(), RetainedFragmentError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self
            .vello_rasterizer
            .as_ref()
            .ok_or(RetainedFragmentError::Unavailable)?;
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        if !rast.retained.contains(id) {
            return Err(RetainedFragmentError::MissingFragment { id });
        }
        if fragment.has_nested_retained_placement() {
            return Err(RetainedFragmentError::NestedFragment);
        }
        let updated = rast.retained.update(id, fragment);
        debug_assert!(updated);
        Ok(())
    }

    pub fn remove_fragment(&self, id: u64) -> Option<bool> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.retained.remove(id))
    }

    pub fn fragment_lower_count(&self) -> Option<u64> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.retained.lower_count())
    }

    pub fn fragment_master_hits(&self) -> Option<u64> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.retained.master_hits())
    }
    pub fn render_vello(&self, scene: &Scene, target_view: &wgpu::TextureView, clear: ColorLoad) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.render_vello_checked(scene, target_view, clear)
            .unwrap_or_else(|error| panic!("vello render_to_texture failed: {error:?}"));
    }

    pub fn render_vello_checked(
        &self,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        clear: ColorLoad,
    ) -> Result<(), crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.render_vello_scaled_checked(scene, target_view, clear, 1.0)
    }

    pub fn render_vello_scaled(
        &self,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        clear: ColorLoad,
        scale: f32,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.render_vello_scaled_checked(scene, target_view, clear, scale)
            .unwrap_or_else(|error| panic!("vello render_to_texture failed: {error:?}"));
    }

    pub fn render_vello_scaled_checked(
        &self,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        clear: ColorLoad,
        scale: f32,
    ) -> Result<(), crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self
            .vello_rasterizer
            .as_ref()
            .expect("Renderer::render_vello requires NetrenderOptions::enable_vello = true");
        let tc_mutex = self
            .tile_cache
            .as_ref()
            .expect("Renderer::render_vello requires NetrenderOptions::tile_cache_size = Some(_)");

        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let mut tc = tc_mutex.lock().expect("tile_cache lock");
        let mut tile_scenes = std::mem::take(rast.tile_scenes_mut());
        let result = self.render_vello_inner(
            &mut rast,
            &mut tc,
            &mut tile_scenes,
            scene,
            target_view,
            clear,
            scale,
        );
        *rast.tile_scenes_mut() = tile_scenes;
        result
    }

    pub fn render_vello_scaled_for(
        &self,
        surface: u64,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        clear: ColorLoad,
        scale: f32,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.render_vello_scaled_for_checked(surface, scene, target_view, clear, scale)
            .unwrap_or_else(|error| panic!("vello render_to_texture failed: {error:?}"));
    }

    pub fn render_vello_scaled_for_checked(
        &self,
        surface: u64,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        clear: ColorLoad,
        scale: f32,
    ) -> Result<(), crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self
            .vello_rasterizer
            .as_ref()
            .expect("Renderer::render_vello_scaled_for requires NetrenderOptions::enable_vello");
        let tile_size = self.tile_cache_tile_size.expect(
            "Renderer::render_vello_scaled_for requires NetrenderOptions::tile_cache_size = Some(_)",
        );
        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let mut surfaces = self.surface_tiles.lock().expect("surface_tiles lock");
        surfaces.clock += 1;
        let clock = surfaces.clock;
        if !surfaces.map.contains_key(&surface) && surfaces.map.len() >= MAX_SURFACE_TILE_STATES {
            if let Some((&evict, _)) = surfaces.map.iter().min_by_key(|(_, s)| s.last_used) {
                surfaces.map.remove(&evict);
            }
        }
        let entry = surfaces
            .map
            .entry(surface)
            .or_insert_with(|| SurfaceTileState {
                tile_cache: TileCache::new(tile_size),
                tile_scenes: HashMap::new(),
                last_used: 0,
            });
        entry.last_used = clock;
        let SurfaceTileState {
            tile_cache,
            tile_scenes,
            ..
        } = entry;
        self.render_vello_inner(
            &mut rast,
            tile_cache,
            tile_scenes,
            scene,
            target_view,
            clear,
            scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_vello_inner(
        &self,
        rast: &mut crate::vello_tile_rasterizer::VelloTileRasterizer,
        tc: &mut TileCache,
        tile_scenes: &mut HashMap<crate::tile_cache::TileCoord, vello::Scene>,
        scene: &Scene,
        target_view: &wgpu::TextureView,
        clear: ColorLoad,
        scale: f32,
    ) -> Result<(), crate::VelloError> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let base = match clear {
            ColorLoad::Clear(c) => {
                peniko::Color::new([c.r as f32, c.g as f32, c.b as f32, c.a as f32])
            }
            ColorLoad::Load => peniko::Color::new([0.0, 0.0, 0.0, 0.0]),
        };

        if scene.transforms.iter().any(|t| t.plane().needs_projection()) {
            return self.render_projected(rast, tc, scene, target_view, clear, scale);
        }
        let processed = self.preprocess_filters(scene, rast, tc)?;
        let scene_to_render = processed.as_ref().unwrap_or(scene);

        #[cfg(not(target_arch = "wasm32"))]
        use std::time::Instant;
        #[cfg(target_arch = "wasm32")]
        use web_time::Instant;
        let render_start = Instant::now();
        let result =
            rast.render_scaled_with(scene_to_render, tc, tile_scenes, target_view, base, scale);
        let elapsed_us = render_start.elapsed().as_micros();
        match result {
            Ok(()) => {
                tracing::debug!(
                    target: "netrender",
                    elapsed_us,
                    op_count = scene_to_render.ops.len(),
                    viewport_w = scene_to_render.viewport_width,
                    viewport_h = scene_to_render.viewport_height,
                    scale,
                    "frame rendered"
                );
            }
            Err(e) => {
                tracing::warn!(
                    target: "netrender",
                    elapsed_us,
                    op_count = scene_to_render.ops.len(),
                    viewport_w = scene_to_render.viewport_width,
                    viewport_h = scene_to_render.viewport_height,
                    error = ?e,
                    "frame render failed"
                );
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn compose_external_texture(
        &self,
        source_view: &wgpu::TextureView,
        target_view: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_width: u32,
        viewport_height: u32,
        placement: ExternalTexturePlacement,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let pipe = self.external_texture_pipeline(target_format);

        crate::external_texture::compose_external_texture(
            &self.wgpu_device.core.device,
            &self.wgpu_device.core.queue,
            &pipe,
            source_view,
            target_view,
            viewport_width,
            viewport_height,
            placement,
        );
    }

    fn external_texture_pipeline(
        &self,
        target_format: wgpu::TextureFormat,
    ) -> ExternalTexturePipeline {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let mut pipelines = self
            .external_texture_pipelines
            .lock()
            .expect("external_texture_pipelines lock");
        pipelines
            .entry(target_format)
            .or_insert_with(|| {
                crate::external_texture::build_external_texture_pipeline(
                    &self.wgpu_device.core.device,
                    target_format,
                )
            })
            .clone()
    }

    pub(crate) fn encode_external_texture(
        &self,
        source_view: &wgpu::TextureView,
        target_view: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_width: u32,
        viewport_height: u32,
        placement: ExternalTexturePlacement,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let pipe = self.external_texture_pipeline(target_format);
        crate::external_texture::encode_external_texture(
            &self.wgpu_device.core.device,
            &pipe,
            source_view,
            target_view,
            viewport_width,
            viewport_height,
            placement,
            encoder,
        )
    }

    fn submit_external_texture(
        &self,
        source_view: &wgpu::TextureView,
        target_view: &wgpu::TextureView,
        target_format: wgpu::TextureFormat,
        viewport_width: u32,
        viewport_height: u32,
        placement: ExternalTexturePlacement,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let mut encoder =
            self.wgpu_device
                .core
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("netrender external texture encoder"),
                });
        self.encode_external_texture(
            source_view,
            target_view,
            target_format,
            viewport_width,
            viewport_height,
            placement,
            &mut encoder,
        );
        self.wgpu_device.core.queue.submit([encoder.finish()]);
    }

    pub fn render_with_opaque_tenant(
        &self,
        scene: &Scene,
        master_format: wgpu::TextureFormat,
        compositor: &mut dyn Compositor,
        base_color: peniko::Color,
        tenant: &OpaqueTenantInput<'_>,
    ) -> OpaqueTenantReceipt {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref().expect(
            "Renderer::render_with_opaque_tenant requires NetrenderOptions::enable_vello = true",
        );
        let tc_mutex = self.tile_cache.as_ref().expect(
            "Renderer::render_with_opaque_tenant requires NetrenderOptions::tile_cache_size = Some(_) ",
        );

        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let mut tc = tc_mutex.lock().expect("tile_cache lock");
        let processed = self
            .preprocess_filters(scene, &mut rast, &mut tc)
            .unwrap_or_else(|error| panic!("vello filter prefix render failed: {error:?}"));
        let render_scene = processed.as_ref().unwrap_or(scene);

        let head;
        let boundary = tenant.metadata.scene_op_boundary.min(scene.ops.len());
        let segmented = processed.is_none() && boundary < scene.ops.len();
        let master_scene = if segmented {
            head = scene_segment_fragment(scene, 0, boundary, true);
            &head
        } else {
            render_scene
        };
        rast.render_to_internal_master(master_scene, &mut tc, master_format, base_color)
            .unwrap_or_else(|e| panic!("vello render_to_texture failed: {:?}", e));

        let master_texture = rast
            .master_texture()
            .expect("master pool guaranteed by render_to_internal_master above")
            .clone();
        let size = wgpu::Extent3d {
            width: scene.viewport_width,
            height: scene.viewport_height,
            depth_or_array_layers: 1,
        };
        let mut graph = RenderGraph::new();
        let tenant_image = graph.import_image(
            tenant.metadata.tenant_name.clone(),
            tenant.texture.size(),
            tenant.texture.format(),
        );
        let master_image = graph.import_image("netrender initialized master", size, master_format);
        let pipe = self.external_texture_pipeline(master_format);
        let placement = tenant.metadata.placement;
        graph
            .add_plan_task(
                "opaque tenant composite",
                vec![ImageUse::sampled_read(tenant_image)],
                ImageUse::color_attachment(master_image, ImageLoad::Load),
                Box::new(move |device, inputs| {
                    assert_eq!(inputs.len(), 1);
                    external_texture_commands(
                        device,
                        &pipe,
                        &inputs[0],
                        size.width,
                        size.height,
                        placement,
                    )
                    .expect("nonempty opaque tenant placement")
                }),
            )
            .expect("opaque tenant graph task admission");
        let plan = graph
            .compile(&[master_image])
            .expect("opaque tenant graph compilation")
            .with_diagnostic_header(crate::renderer::RasterExecution::classic().dump());
        let graph_dump = plan.dump();
        let mut imported = HashMap::new();
        imported.insert(tenant_image, tenant.texture.clone());
        imported.insert(master_image, master_texture.clone());
        plan.execute(
            &self.wgpu_device.core.device,
            &self.wgpu_device.core.queue,
            imported,
        )
        .expect("opaque tenant graph execution");

        if boundary < scene.ops.len() {
            let tail_scene = scene_tail_fragment(scene, boundary);
            if !tail_scene.ops.is_empty() {
                let (_, tail_view) = make_external_tail_target(
                    &self.wgpu_device.core.device,
                    scene.viewport_width,
                    scene.viewport_height,
                    master_format,
                );
                let painted = rast
                    .render_interleaved_segment(&tail_scene, &tail_view, segmented)
                    .unwrap_or_else(|e| panic!("vello overlay tail render failed: {e:?}"));
                if painted {
                    let master_view =
                        master_texture.create_view(&wgpu::TextureViewDescriptor::default());
                    self.submit_external_texture(
                        &tail_view,
                        &master_view,
                        master_format,
                        scene.viewport_width,
                        scene.viewport_height,
                        ExternalTexturePlacement::new([
                            0.0,
                            0.0,
                            scene.viewport_width as f32,
                            scene.viewport_height as f32,
                        ]),
                    );
                }
            }
        }

        let (declares, destroys) = rast.diff_compositor_surfaces(scene);
        for key in &destroys {
            compositor.destroy_surface(*key);
        }
        for (key, bounds) in &declares {
            compositor.declare_surface(*key, *bounds);
        }
        let layers = rast.build_layer_presents_for_frame(scene, &tc, segmented);
        let handles = rast.handles_ref();
        compositor.present_frame(PresentedFrame {
            master: &master_texture,
            handles,
            layers: &layers,
        });
        rast.commit_compositor_frame(scene, segmented);

        let metadata = &tenant.metadata;
        OpaqueTenantReceipt {
            tenant_name: metadata.tenant_name.clone(),
            producer_path: metadata.producer_path.clone(),
            fallback_count: metadata.fallback_count,
            scene_op_boundary: boundary,
            caller_reported_physical_submission_count: metadata
                .caller_reported_physical_submission_count,
            logical_opaque_producer_boundaries: 1,
            graph_encoder_batches: 1,
            graph_submission_boundaries: 1,
            logical_plan_dump: format!(
                "opaque_tenant tenant_name={:?} producer_path={:?} fallback_count={} scene_op_boundary={} caller_reported_physical_submission_count={:?}\n{}",
                metadata.tenant_name,
                metadata.producer_path,
                metadata.fallback_count,
                boundary,
                metadata.caller_reported_physical_submission_count,
                graph_dump,
            ),
        }
    }
    pub fn vello_master_allocations(&self) -> Option<usize> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        Some(rast.master_allocations())
    }

    pub fn last_frame_timings(&self) -> Option<crate::profiling::FrameTimings> {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref()?;
        let rast = rast_mutex.lock().expect("vello_rasterizer lock");
        rast.last_timings().cloned()
    }

    pub fn render_with_compositor(
        &self,
        scene: &Scene,
        master_format: wgpu::TextureFormat,
        compositor: &mut dyn Compositor,
        base_color: peniko::Color,
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        self.render_with_compositor_and_external_textures(
            scene,
            master_format,
            compositor,
            base_color,
            &[],
        );
    }

    pub fn render_with_compositor_and_external_textures(
        &self,
        scene: &Scene,
        master_format: wgpu::TextureFormat,
        compositor: &mut dyn Compositor,
        base_color: peniko::Color,
        external_textures: &[ExternalTextureComposite<'_>],
    ) {
        #[cfg(not(feature = "classic-vello"))]
        let () = match self.unavailable {};
        let rast_mutex = self.vello_rasterizer.as_ref().expect(
            "Renderer::render_with_compositor requires NetrenderOptions::enable_vello = true",
        );
        let tc_mutex = self.tile_cache.as_ref().expect(
            "Renderer::render_with_compositor requires NetrenderOptions::tile_cache_size = Some(_)",
        );

        let mut rast = rast_mutex.lock().expect("vello_rasterizer lock");
        let mut tc = tc_mutex.lock().expect("tile_cache lock");

        let processed = self
            .preprocess_filters(scene, &mut rast, &mut tc)
            .unwrap_or_else(|error| panic!("vello filter prefix render failed: {error:?}"));
        let render_scene = processed.as_ref().unwrap_or(scene);

        let first_boundary = external_textures
            .first()
            .map_or(scene.ops.len(), |first| first.scene_op_boundary);
        let segmented = processed.is_none() && first_boundary < scene.ops.len();
        let head;
        let master_scene = if segmented {
            head = scene_segment_fragment(scene, 0, first_boundary, true);
            &head
        } else {
            render_scene
        };
        rast.render_to_internal_master(master_scene, &mut tc, master_format, base_color)
            .unwrap_or_else(|e| panic!("vello render_to_texture failed: {:?}", e));

        if !external_textures.is_empty() {
            let master_texture = rast
                .master_texture()
                .expect("master_pool guaranteed by render_to_internal_master above");
            let master_view = master_texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mut tail_target: Option<(wgpu::Texture, wgpu::TextureView)> = None;
            let mut previous_boundary = 0usize;
            for (index, external) in external_textures.iter().enumerate() {
                let boundary = external.scene_op_boundary.min(scene.ops.len());
                debug_assert!(
                    boundary >= previous_boundary,
                    "external textures must be supplied in nondecreasing scene-op order",
                );
                previous_boundary = boundary;

                self.submit_external_texture(
                    external.source_view,
                    &master_view,
                    master_format,
                    scene.viewport_width,
                    scene.viewport_height,
                    external.placement,
                );

                if boundary >= scene.ops.len() {
                    continue;
                }

                let tail_scene = if segmented {
                    let end = external_textures
                        .get(index + 1)
                        .map_or(scene.ops.len(), |next| next.scene_op_boundary);
                    scene_segment_fragment(scene, boundary, end, false)
                } else {
                    scene_tail_fragment(scene, boundary)
                };
                if tail_scene.ops.is_empty() {
                    continue;
                }

                let (_, tail_view) = tail_target.get_or_insert_with(|| {
                    make_external_tail_target(
                        &self.wgpu_device.core.device,
                        scene.viewport_width,
                        scene.viewport_height,
                        master_format,
                    )
                });
                let painted = rast
                    .render_interleaved_segment(&tail_scene, tail_view, segmented)
                    .unwrap_or_else(|e| panic!("vello overlay tail render failed: {e:?}"));
                if !painted {
                    continue;
                }
                self.submit_external_texture(
                    tail_view,
                    &master_view,
                    master_format,
                    scene.viewport_width,
                    scene.viewport_height,
                    ExternalTexturePlacement::new([
                        0.0,
                        0.0,
                        scene.viewport_width as f32,
                        scene.viewport_height as f32,
                    ]),
                );
            }
        }

        let (declares, destroys) = rast.diff_compositor_surfaces(scene);

        for key in &destroys {
            compositor.destroy_surface(*key);
        }
        for (key, bounds) in &declares {
            compositor.declare_surface(*key, *bounds);
        }

        let layers = rast.build_layer_presents_for_frame(scene, &tc, segmented);

        let master_texture = rast
            .master_texture()
            .expect("master_pool guaranteed by render_to_internal_master above");
        let handles = rast.handles_ref();
        compositor.present_frame(PresentedFrame {
            master: master_texture,
            handles,
            layers: &layers,
        });

        rast.commit_compositor_frame(scene, segmented);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NetrenderOptions, Scene, SourceAlpha, boot, create_netrender_instance};

    fn target(
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("external image test target"),
            size: wgpu::Extent3d {
                width,
                height,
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
        (texture, view)
    }

    fn producer(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        pixel: [u8; 4],
    ) -> wgpu::Texture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("external image test producer without COPY_SRC"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes = pixel.repeat((width * height) as usize);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        texture
    }

    #[test]
    fn staged_external_first_in_element_filter_includes_updates_and_sibling() {
        let handles = boot().expect("wgpu adapter required");
        let renderer = create_netrender_instance(
            handles.clone(),
            NetrenderOptions {
                tile_cache_size: Some(16),
                enable_vello: true,
                ..Default::default()
            },
        )
        .expect("vello renderer");
        let key = crate::external_image_key(17);
        let source = producer(&handles.device, &handles.queue, 4, 4, [255, 0, 0, 255]);
        let view = source.create_view(&Default::default());
        let mut scene = Scene::new(64, 48);
        scene.push_rect(0.0, 0.0, 64.0, 48.0, [1.0; 4]);
        let mut layer = crate::SceneLayer::alpha(0.5);
        layer.filters = vec![
            crate::SceneFilter::Invert(1.0),
            crate::SceneFilter::Blur(1.0),
        ];
        scene.push_layer(layer);
        scene.push_image_full(
            8.0,
            8.0,
            40.0,
            40.0,
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
            key,
            0,
            crate::NO_CLIP,
        );
        scene.push_rect(28.0, 16.0, 48.0, 32.0, [0.0, 0.0, 1.0, 1.0]);
        scene.pop_layer();
        let render = || {
            let (texture, target_view) = target(&handles.device, 64, 48);
            renderer.render_vello_scaled(
                &scene,
                &target_view,
                ColorLoad::Clear(wgpu::Color::TRANSPARENT),
                1.0,
            );
            renderer.wgpu_device.read_rgba8_texture(&texture, 64, 48)
        };
        let sample = |pixels: &[u8], x: usize, y: usize| {
            let i = (y * 64 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        renderer.stage_external_image(key, &view, [4, 4], SourceAlpha::Premultiplied, 1);
        let pixels = render();
        let cyan = sample(&pixels, 16, 24);
        let yellow = sample(&pixels, 34, 24);
        assert!(
            cyan[0] < 150 && cyan[1] > 235 && cyan[2] > 235,
            "filtered red source: {cyan:?}"
        );
        assert!(
            yellow[0] > 235 && yellow[1] > 235 && yellow[2] < 150,
            "filtered blue sibling: {yellow:?}"
        );
        let fringe = sample(&pixels, 7, 24);
        assert!(
            fringe[0] < 245 && fringe[1] >= 250 && fringe[2] >= 250,
            "blur fringe: {fringe:?}"
        );
        handles.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0, 255, 0, 255].repeat(16),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16),
                rows_per_image: Some(4),
            },
            wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
        );
        renderer.stage_external_image(key, &view, [4, 4], SourceAlpha::Premultiplied, 2);
        let updated = render();
        let magenta = sample(&updated, 16, 24);
        assert!(
            magenta[0] > 235 && magenta[1] < 150 && magenta[2] > 235,
            "updated green source: {magenta:?}"
        );
    }

    #[test]
    fn element_color_matrix_preserves_semitransparent_source_alpha() {
        let handles = boot().expect("wgpu adapter required");
        let renderer = create_netrender_instance(
            handles.clone(),
            NetrenderOptions {
                tile_cache_size: Some(16),
                enable_vello: true,
                ..Default::default()
            },
        )
        .expect("vello renderer");
        let key = crate::external_image_key(19);
        let source = producer(&handles.device, &handles.queue, 4, 4, [128, 0, 0, 128]);
        let source_view = source.create_view(&Default::default());
        renderer.stage_external_image(key, &source_view, [4, 4], SourceAlpha::Premultiplied, 1);
        let mut scene = Scene::new(16, 16);
        scene.push_rect(0.0, 0.0, 16.0, 16.0, [1.0; 4]);
        let mut layer = crate::SceneLayer::alpha(1.0);
        layer.filters.push(crate::SceneFilter::Invert(1.0));
        scene.push_layer(layer);
        scene.push_image_full(
            2.0,
            2.0,
            14.0,
            14.0,
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
            key,
            0,
            crate::NO_CLIP,
        );
        scene.pop_layer();
        let (output, view) = target(&handles.device, 16, 16);
        renderer.render_vello_scaled(
            &scene,
            &view,
            ColorLoad::Clear(wgpu::Color::TRANSPARENT),
            1.0,
        );
        let pixels = renderer.wgpu_device.read_rgba8_texture(&output, 16, 16);
        let sample = &pixels[(8 * 16 + 8) * 4..(8 * 16 + 8) * 4 + 4];
        assert!(
            sample
                .iter()
                .copied()
                .zip([127u8, 255, 255, 255])
                .all(|(a, b)| a.abs_diff(b) <= 3),
            "semitransparent inverted red over white: {sample:?}"
        );
    }

    #[test]
    fn external_image_stages_premultiplied_pixels_inside_scene_layers_at_fractional_dpr() {
        let handles = boot().expect("wgpu adapter required for external image GPU receipt");
        let renderer = create_netrender_instance(
            handles.clone(),
            NetrenderOptions {
                tile_cache_size: Some(16),
                enable_vello: true,
                ..Default::default()
            },
        )
        .expect("vello renderer");
        let key = crate::external_image_key(17);
        let source = producer(&handles.device, &handles.queue, 4, 4, [0, 128, 0, 128]);
        let source_view = source.create_view(&Default::default());

        let mut scene = Scene::new(16, 16);
        scene.push_rect(0.0, 0.0, 16.0, 16.0, [1.0, 0.0, 0.0, 1.0]);
        scene.push_layer_clip(crate::SceneClip::Rect {
            rect: [4.0, 4.0, 12.0, 12.0],
            radii: [0.0; 4],
        });
        scene.push_layer_alpha(0.5);
        scene.push_image_full(
            0.0,
            0.0,
            16.0,
            16.0,
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
            key,
            0,
            crate::NO_CLIP,
        );
        scene.pop_layer();
        scene.pop_layer();

        let (unresolved_output, unresolved_view) = target(&handles.device, 16, 16);
        renderer.render_vello_scaled(
            &scene,
            &unresolved_view,
            ColorLoad::Clear(wgpu::Color::TRANSPARENT),
            1.0,
        );
        let unresolved = renderer
            .wgpu_device
            .read_rgba8_texture(&unresolved_output, 16, 16);
        assert_eq!(
            &unresolved[((8 * 16 + 8) * 4) as usize..((8 * 16 + 8) * 4 + 4) as usize],
            &[255, 0, 0, 255],
            "unregistered image must not paint before the producer is staged"
        );
        renderer.stage_external_image(key, &source_view, [4, 4], SourceAlpha::Premultiplied, 1);

        for scale in [1.0_f32, 1.5, 2.0] {
            let width = (16.0 * scale) as u32;
            let (output, output_view) = target(&handles.device, width, width);
            renderer.render_vello_scaled(
                &scene,
                &output_view,
                ColorLoad::Clear(wgpu::Color::TRANSPARENT),
                scale,
            );
            let pixels = renderer
                .wgpu_device
                .read_rgba8_texture(&output, width, width);
            let sample = |x: u32, y: u32| {
                let i = ((y * width + x) * 4) as usize;
                [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
            };
            let inside = sample((8.0 * scale) as u32, (8.0 * scale) as u32);
            let outside = sample((2.0 * scale) as u32, (2.0 * scale) as u32);
            let edge_before = sample((4.0 * scale) as u32 - 1, (8.0 * scale) as u32);
            let edge_inside = sample((4.0 * scale) as u32, (8.0 * scale) as u32);
            let near = |actual: [u8; 4], expected: [u8; 4]| {
                actual
                    .into_iter()
                    .zip(expected)
                    .all(|(a, e)| a.abs_diff(e) <= 2)
            };
            assert!(
                near(inside, [191, 64, 0, 255]),
                "scale {scale}: expected group alpha applied after premultiplied source conversion, got {inside:?}"
            );
            assert!(
                near(outside, [255, 0, 0, 255]),
                "scale {scale}: clip leaked image outside layer, got {outside:?}"
            );
            assert!(
                near(edge_before, [255, 0, 0, 255]) && near(edge_inside, [191, 64, 0, 255]),
                "scale {scale}: physical clip edge was not sharp: {edge_before:?} -> {edge_inside:?}"
            );
        }

        handles.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0, 0, 255, 255].repeat(16),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16),
                rows_per_image: Some(4),
            },
            wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
        );
        renderer.stage_external_image(key, &source_view, [4, 4], SourceAlpha::Premultiplied, 2);
        let (refresh_output, refresh_view) = target(&handles.device, 16, 16);
        renderer.render_vello_scaled(
            &scene,
            &refresh_view,
            ColorLoad::Clear(wgpu::Color::TRANSPARENT),
            1.0,
        );
        let refreshed = renderer
            .wgpu_device
            .read_rgba8_texture(&refresh_output, 16, 16);
        let refreshed_center =
            &refreshed[((8 * 16 + 8) * 4) as usize..((8 * 16 + 8) * 4 + 4) as usize];
        assert!(
            refreshed_center
                .iter()
                .copied()
                .zip([128, 0, 128, 255])
                .all(|(a, e)| a.abs_diff(e) <= 2),
            "same-size generation refresh must not retain the prior atlas pixels: {refreshed_center:?}"
        );

        let resized = producer(&handles.device, &handles.queue, 8, 4, [0, 0, 255, 255]);
        let resized_view = resized.create_view(&Default::default());
        renderer.stage_external_image(key, &resized_view, [8, 4], SourceAlpha::Premultiplied, 3);
        let (resize_output, resize_view) = target(&handles.device, 16, 16);
        renderer.render_vello_scaled(
            &scene,
            &resize_view,
            ColorLoad::Clear(wgpu::Color::TRANSPARENT),
            1.0,
        );
        let resized_pixels = renderer
            .wgpu_device
            .read_rgba8_texture(&resize_output, 16, 16);
        let resized_center =
            &resized_pixels[((8 * 16 + 8) * 4) as usize..((8 * 16 + 8) * 4 + 4) as usize];
        assert!(
            resized_center
                .iter()
                .copied()
                .zip([128, 0, 128, 255])
                .all(|(a, e)| a.abs_diff(e) <= 2),
            "resize must replace the ImageData and invalidate lowered scene caches: {resized_center:?}"
        );
        renderer.unregister_external_image(key);
        let (removed_output, removed_view) = target(&handles.device, 16, 16);
        renderer.render_vello_scaled(
            &scene,
            &removed_view,
            ColorLoad::Clear(wgpu::Color::TRANSPARENT),
            1.0,
        );
        let removed = renderer
            .wgpu_device
            .read_rgba8_texture(&removed_output, 16, 16);
        assert_eq!(
            &removed[((8 * 16 + 8) * 4) as usize..((8 * 16 + 8) * 4 + 4) as usize],
            &[255, 0, 0, 255],
            "retired image must not leave a stale Vello override"
        );
        assert!(!renderer.unregister_external_image(key));
    }

    #[test]
    fn invalidating_a_surface_drops_only_its_retained_tile_state() {
        let state = || SurfaceTileState {
            tile_cache: TileCache::new(64),
            tile_scenes: HashMap::new(),
            last_used: 1,
        };
        let mut surfaces = SurfaceTiles::default();
        surfaces.map.insert(7, state());
        surfaces.map.insert(9, state());

        assert!(surfaces.invalidate(7));
        assert!(!surfaces.map.contains_key(&7));
        assert!(surfaces.map.contains_key(&9));
        assert!(!surfaces.invalidate(7));
    }
}

#[derive(Debug)]
pub enum RendererError {
    WgpuFeaturesMissing(wgpu::Features),
    VelloRequiresTileCache,
    VelloInit(String),
}
