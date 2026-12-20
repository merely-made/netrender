use std::collections::HashMap;
use std::sync::Mutex;

use crate::core::{self, REQUIRED_FEATURES, WgpuHandles};
use crate::pipeline::{
    BrushBlurPipeline, ClipRectanglePipeline, ColorMatrixPipeline, build_brush_blur,
    build_clip_rectangle, build_color_matrix,
};
use crate::readback;

pub struct WgpuDevice {
    pub core: WgpuHandles,
    brush_blur: Mutex<HashMap<wgpu::TextureFormat, BrushBlurPipeline>>,
    clip_rectangle: Mutex<HashMap<(wgpu::TextureFormat, bool, bool), ClipRectanglePipeline>>,
    color_matrix: Mutex<HashMap<wgpu::TextureFormat, ColorMatrixPipeline>>,
}

impl WgpuDevice {
    pub fn with_external(handles: WgpuHandles) -> Result<Self, wgpu::Features> {
        let missing = REQUIRED_FEATURES - handles.adapter.features();
        if !missing.is_empty() {
            return Err(missing);
        }
        Ok(Self {
            core: handles,
            brush_blur: Mutex::new(HashMap::new()),
            clip_rectangle: Mutex::new(HashMap::new()),
            color_matrix: Mutex::new(HashMap::new()),
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn boot() -> Result<Self, core::BootError> {
        Ok(Self {
            core: core::boot()?,
            brush_blur: Mutex::new(HashMap::new()),
            clip_rectangle: Mutex::new(HashMap::new()),
            color_matrix: Mutex::new(HashMap::new()),
        })
    }

    pub async fn boot_async() -> Result<Self, core::BootError> {
        Ok(Self {
            core: core::boot_async().await?,
            brush_blur: Mutex::new(HashMap::new()),
            clip_rectangle: Mutex::new(HashMap::new()),
            color_matrix: Mutex::new(HashMap::new()),
        })
    }

    pub fn ensure_clip_rectangle(
        &self,
        format: wgpu::TextureFormat,
        has_rounded_corners: bool,
        invert: bool,
    ) -> ClipRectanglePipeline {
        let mut cache = self.clip_rectangle.lock().expect("clip_rectangle lock");
        cache
            .entry((format, has_rounded_corners, invert))
            .or_insert_with(|| {
                build_clip_rectangle(&self.core.device, format, has_rounded_corners, invert)
            })
            .clone()
    }

    pub fn ensure_brush_blur(&self, format: wgpu::TextureFormat) -> BrushBlurPipeline {
        let mut cache = self.brush_blur.lock().expect("brush_blur lock");
        cache
            .entry(format)
            .or_insert_with(|| build_brush_blur(&self.core.device, format))
            .clone()
    }

    pub fn ensure_color_matrix(&self, format: wgpu::TextureFormat) -> ColorMatrixPipeline {
        let mut cache = self.color_matrix.lock().expect("color_matrix lock");
        cache
            .entry(format)
            .or_insert_with(|| build_color_matrix(&self.core.device, format))
            .clone()
    }

    pub fn read_rgba8_texture(&self, target: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
        readback::read_rgba8_texture(&self.core, target, width, height)
    }
}
