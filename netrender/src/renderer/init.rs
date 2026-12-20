use std::collections::HashMap;
use std::sync::Mutex;

use netrender_device::{WgpuDevice, WgpuHandles};

use crate::renderer::{Renderer, RendererError};
use crate::tile_cache::TileCache;
use crate::vello_tile_rasterizer::VelloTileRasterizer;

#[derive(Default)]
pub struct NetrenderOptions {
    pub apply_limit_buckets: bool,
    pub tile_cache_size: Option<u32>,
    pub enable_vello: bool,
    pub enable_tile_dirty_overlay: bool,
    pub tile_dirty_overlay_window_frames: u32,
    pub backends: Option<wgpu::Backends>,
    pub optional_features: wgpu::Features,
}

impl NetrenderOptions {
    #[must_use]
    pub fn for_untrusted_content() -> Self {
        Self {
            apply_limit_buckets: true,
            ..Self::default()
        }
    }
}

pub fn create_netrender_instance(
    handles: WgpuHandles,
    options: NetrenderOptions,
) -> Result<Renderer, RendererError> {
    #[cfg(not(feature = "classic-vello"))]
    {
        let _ = (handles, options);
        Err(RendererError::VelloInit(
            "classic Vello is not compiled into this build".into(),
        ))
    }
    #[cfg(feature = "classic-vello")]
    create_classic_instance(handles, options)
}

#[cfg(feature = "classic-vello")]
fn create_classic_instance(
    handles: WgpuHandles,
    options: NetrenderOptions,
) -> Result<Renderer, RendererError> {
    let wgpu_device =
        WgpuDevice::with_external(handles).map_err(RendererError::WgpuFeaturesMissing)?;

    let tile_cache = options
        .tile_cache_size
        .map(|size| Mutex::new(TileCache::new(size)));

    let vello_rasterizer = if options.enable_vello {
        if tile_cache.is_none() {
            return Err(RendererError::VelloRequiresTileCache);
        }
        let handles = wgpu_device.core.clone();
        let mut rast = VelloTileRasterizer::new(handles)
            .map_err(|e| RendererError::VelloInit(format!("{:?}", e)))?;
        if options.enable_tile_dirty_overlay {
            let window = if options.tile_dirty_overlay_window_frames == 0 {
                30
            } else {
                options.tile_dirty_overlay_window_frames
            };
            rast.set_dirty_overlay(true, window);
        }
        Some(Mutex::new(rast))
    } else {
        None
    };

    Ok(Renderer {
        wgpu_device,
        tile_cache,
        tile_cache_tile_size: options.tile_cache_size,
        surface_tiles: Mutex::new(Default::default()),
        vello_rasterizer,
        projection_pipeline: Default::default(),
        external_texture_pipelines: Mutex::new(HashMap::new()),
        external_images: Mutex::new(HashMap::new()),
        filter_image_slots: Mutex::new(Default::default()),
        external_image_staging_pipeline: Mutex::new(None),
    })
}
