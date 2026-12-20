use super::{BackendAdmissionError, VelloBackend, sparse};
use crate::scene::{ImageData, ImageKey, Scene, SceneImage, SceneOp, ScenePattern};
use std::{collections::HashMap, sync::Arc};
use vello_sparse_common::{
    kurbo::Affine,
    paint::{Image, ImageSource},
    peniko::{Extend, ImageQuality},
    pixmap::Pixmap,
};

#[derive(Debug, Clone, Copy)]
pub struct SparseResourceLimits {
    pub max_sources: usize,
    pub max_source_bytes: usize,
    pub max_cached_images: usize,
    pub max_cached_bytes: usize,
    pub max_viewport_pixels: usize,
    pub max_ops: usize,
    pub max_layers: usize,
}

impl Default for SparseResourceLimits {
    fn default() -> Self {
        Self {
            max_sources: 256,
            max_source_bytes: 64 * 1024 * 1024,
            max_cached_images: 256,
            max_cached_bytes: 64 * 1024 * 1024,
            max_viewport_pixels: 16 * 1024 * 1024,
            max_ops: 100_000,
            max_layers: 64,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SparseResourceStats {
    pub source_count: usize,
    pub source_bytes: usize,
    pub cached_images: usize,
    pub cached_bytes: usize,
    pub gpu_texture_bytes: usize,
    pub hydrated_images: u64,
    pub uploaded_images: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SparseSessionError {
    CurveFlattening {
        reason: String,
    },
    Admission(BackendAdmissionError),
    MissingFragment {
        id: crate::scene::FragmentId,
    },
    MissingImage {
        key: ImageKey,
    },
    InvalidImage {
        key: ImageKey,
        reason: &'static str,
    },
    InvalidFont {
        op_index: usize,
        font_id: u32,
        reason: &'static str,
    },
    InvalidGlyph {
        op_index: usize,
        glyph_id: u32,
        reason: &'static str,
    },
    InvalidScene {
        op_index: Option<usize>,
        reason: &'static str,
    },
    ResourceBudgetExceeded {
        resource: &'static str,
        limit: usize,
        requested: usize,
    },
    InvalidTarget {
        reason: &'static str,
    },
    HybridRender(String),
    GlyphRender {
        op_index: usize,
        reason: String,
    },
}

impl std::fmt::Display for SparseSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sparse session: {self:?}")
    }
}
impl std::error::Error for SparseSessionError {}
impl From<BackendAdmissionError> for SparseSessionError {
    fn from(value: BackendAdmissionError) -> Self {
        Self::Admission(value)
    }
}

fn budget(
    resource: &'static str,
    requested: usize,
    limit: usize,
) -> Result<(), SparseSessionError> {
    if requested > limit {
        return Err(SparseSessionError::ResourceBudgetExceeded {
            resource,
            limit,
            requested,
        });
    }
    Ok(())
}

fn image_bytes(
    key: ImageKey,
    source: &ImageData,
    max_dimension: u32,
) -> Result<usize, SparseSessionError> {
    let invalid = |reason| SparseSessionError::InvalidImage { key, reason };
    if source.width == 0
        || source.height == 0
        || source.width > max_dimension
        || source.height > max_dimension
    {
        return Err(invalid(
            "image dimensions must be nonzero and within the backend/device limit",
        ));
    }
    let bytes = (source.width as usize)
        .checked_mul(source.height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| invalid("image byte count overflow"))?;
    if bytes != source.data.as_ref().len() {
        return Err(invalid(
            "RGBA8 payload must contain exactly width * height * 4 bytes",
        ));
    }
    Ok(bytes)
}

fn paint_transform(image: &SceneImage, key: VariantKey) -> Affine {
    let uv = if image.clamp_to_uv {
        [0.0, 0.0, 1.0, 1.0]
    } else {
        image.uv
    };
    let sx =
        (image.x1 as f64 - image.x0 as f64) / ((uv[2] as f64 - uv[0] as f64) * key.width() as f64);
    let sy =
        (image.y1 as f64 - image.y0 as f64) / ((uv[3] as f64 - uv[1] as f64) * key.height() as f64);
    Affine::translate((
        image.x0 as f64 - uv[0] as f64 * key.width() as f64 * sx,
        image.y0 as f64 - uv[1] as f64 * key.height() as f64 * sy,
    )) * Affine::scale_non_uniform(sx, sy)
}

fn pattern_transform(pattern: &ScenePattern) -> Affine {
    let [sx, sy] = pattern
        .scale
        .map(|value| if value > 0.0 { value as f64 } else { 1.0 });
    Affine::translate((pattern.extent[0] as f64, pattern.extent[1] as f64))
        * Affine::scale_non_uniform(sx, sy)
}

fn paint(op: &SceneOp, key: VariantKey, source: ImageSource) -> sparse::ImagePaint {
    let (extend, nearest, transform) = match op {
        SceneOp::Image(image) => (Extend::Pad, image.nearest, paint_transform(image, key)),
        SceneOp::Pattern(pattern) => (Extend::Repeat, pattern.nearest, pattern_transform(pattern)),
        _ => unreachable!("only admitted image/pattern operations have resource paints"),
    };
    sparse::ImagePaint {
        image: Image {
            image: source,
            sampler: Default::default(),
        }
        .with_extend(extend)
        .with_quality(if nearest {
            ImageQuality::Low
        } else {
            ImageQuality::Medium
        }),
        transform,
    }
}

#[cfg(feature = "vello-cpu")]
pub struct CpuSession {
    state: ImageState,
    resources: vello_cpu::Resources,
    text: text::TextState,
}

macro_rules! image_api {
    () => {
        pub fn set_image_source(
            &mut self,
            key: ImageKey,
            data: ImageData,
        ) -> Result<(), SparseSessionError> {
            self.state.set_image_source(key, data)
        }
        pub fn remove_image_source(&mut self, key: ImageKey) -> bool {
            self.state.remove_image_source(key)
        }
        pub fn clear_images(&mut self) {
            self.state.clear_images();
        }
        pub fn stats(&self) -> SparseResourceStats {
            self.state.stats()
        }
        pub fn text_stats(&self) -> SparseTextStats {
            self.text.stats()
        }
        pub fn clear_text_cache(&mut self) {
            self.text.clear();
        }
    };
}

#[cfg(feature = "vello-cpu")]
impl CpuSession {
    pub fn new(limits: SparseResourceLimits) -> Self {
        Self::new_with_text_limits(limits, SparseTextLimits::default())
    }
    pub fn new_with_text_limits(
        limits: SparseResourceLimits,
        text_limits: SparseTextLimits,
    ) -> Self {
        Self {
            state: ImageState::new(limits, u16::MAX as u32),
            resources: vello_cpu::Resources::new(),
            text: text::TextState::new(text_limits),
        }
    }
    image_api!();

    pub fn render(&mut self, scene: &Scene) -> Result<Pixmap, SparseSessionError> {
        let (frame, plan, text_plan) =
            projected::prepare(&self.state, &self.text, scene, VelloBackend::Cpu)?;
        let scene = frame.as_ref().map_or(scene, |f| &f.local);
        self.state.hydrate(&plan);
        self.text.commit(&text_plan);
        let paints = plan
            .ops
            .iter()
            .map(|(index, key)| {
                (
                    *index,
                    paint(
                        &scene.ops[*index],
                        *key,
                        ImageSource::Pixmap(self.state.cache[key].pixmap.clone()),
                    ),
                )
            })
            .collect();
        self.paint_planes(scene, frame.as_ref(), &text_plan, paints)
    }
}

#[cfg(feature = "vello-hybrid")]
pub struct HybridSession {
    state: ImageState,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: vello_hybrid::Renderer,
    projection_pipeline: std::sync::OnceLock<wgpu::ComputePipeline>,
    resources: vello_hybrid::Resources,
    text: text::TextState,
}

#[cfg(feature = "vello-hybrid")]
impl HybridSession {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        limits: SparseResourceLimits,
    ) -> Result<Self, SparseSessionError> {
        Self::new_with_text_limits(device, queue, limits, SparseTextLimits::default())
    }
    pub fn new_with_text_limits(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        limits: SparseResourceLimits,
        text_limits: SparseTextLimits,
    ) -> Result<Self, SparseSessionError> {
        let (renderer, resources) = vello_hybrid::Renderer::new(
            device,
            queue,
            &vello_hybrid::RenderTargetConfig {
                format: wgpu::TextureFormat::Rgba8Unorm,
                width: 1,
                height: 1,
            },
        );
        Ok(Self {
            state: ImageState::new(
                limits,
                device
                    .limits()
                    .max_texture_dimension_2d
                    .min(u16::MAX as u32),
            ),
            device: device.clone(),
            queue: queue.clone(),
            projection_pipeline: Default::default(),
            renderer,
            resources,
            text: text::TextState::new(text_limits),
        })
    }
    image_api!();

    pub fn render(
        &mut self,
        scene: &Scene,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
    ) -> Result<(), SparseSessionError> {
        if device != &self.device || queue != &self.queue {
            return Err(SparseSessionError::InvalidTarget {
                reason: "device/queue differs from session identity",
            });
        }
        if target.format() != wgpu::TextureFormat::Rgba8Unorm
            || target.sample_count() != 1
            || target.dimension() != wgpu::TextureDimension::D2
            || target.depth_or_array_layers() != 1
            || target.mip_level_count() != 1
            || target.width() != scene.viewport_width
            || target.height() != scene.viewport_height
            || !target
                .usage()
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(SparseSessionError::InvalidTarget {
                reason: "target must match viewport and be a single-mip, single-sample Rgba8Unorm D2 render attachment",
            });
        }
        let (frame, plan, text_plan) =
            projected::prepare(&self.state, &self.text, scene, VelloBackend::Hybrid)?;
        let scene = frame.as_ref().map_or(scene, |f| &f.local);
        self.state.hydrate(&plan);
        self.text.commit(&text_plan);
        let mut bindings = vello_hybrid::TextureBindings::new();
        let mut sources = HashMap::new();
        for (index, (key, cached)) in self.state.cache.iter_mut().enumerate() {
            if cached.texture.is_none() {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("NetRender sparse CPU-owned image"),
                    size: wgpu::Extent3d {
                        width: key.width() as u32,
                        height: key.height() as u32,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    cached.pixmap.data_as_u8_slice(),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(key.width() as u32 * 4),
                        rows_per_image: Some(key.height() as u32),
                    },
                    texture.size(),
                );
                cached.texture = Some(texture);
                self.state.uploaded = self.state.uploaded.saturating_add(1);
            }
            let id = vello_sparse_common::TextureId(index as u64);
            bindings.insert(
                id,
                cached
                    .texture
                    .as_ref()
                    .unwrap()
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
            sources.insert(
                *key,
                ImageSource::external_texture(
                    id,
                    vello_sparse_common::paint::TextureRegion::Full,
                    cached.pixmap.may_have_transparency(),
                ),
            );
        }
        let paints = plan
            .ops
            .iter()
            .map(|(index, key)| {
                (
                    *index,
                    paint(&scene.ops[*index], *key, sources[key].clone()),
                )
            })
            .collect();
        self.paint_planes(
            scene,
            frame.as_ref(),
            &text_plan,
            paints,
            bindings,
            encoder,
            target,
        )
    }
}

mod text;
pub(super) mod validate;
pub use text::{SparseTextLimits, SparseTextStats};

#[cfg(all(target_arch = "wasm32", feature = "vello-webgl"))]
#[path = "webgl.rs"]
mod webgl;
#[cfg(all(target_arch = "wasm32", feature = "vello-webgl"))]
pub use webgl::{WebGlSession, WebGlSessionInit, WebGlSessionError, WebGlPreparedFrame};

mod images;
#[cfg(any(feature = "vello-cpu", feature = "vello-hybrid"))]
mod projected;

use images::{ImageState, VariantKey};
