#![allow(
    clippy::unreadable_literal,
    clippy::new_without_default,
    clippy::too_many_arguments,
    unknown_lints,
    mismatched_lifetime_syntaxes
)]

#![cfg_attr(
    all(feature = "wgpu", not(feature = "classic-vello")),
    allow(unreachable_code, unused_variables, unused_mut, unused_imports, dead_code)
)]
#[cfg(all(feature = "wgpu", not(feature = "classic-vello"), not(target_arch = "wasm32")))]
compile_error!(
    "netrender's `wgpu` without `classic-vello` is only for wasm32 browser artifacts; native hosts present through Classic Vello"
);
mod external_key;
#[cfg(feature = "wgpu")]
pub mod external_texture;
#[cfg(feature = "wgpu")]
mod filter;
pub mod hit_test;
pub mod interpolate;
pub mod profiling;
mod projection;
#[cfg(feature = "wgpu")]
pub use renderer::{ClassicQualityObservation, DiagnosticWorkSpan, GpuReport, GpuStatus};
pub mod registry;
#[cfg(all(test, feature = "wgpu"))]
mod render_graph_tests;
#[cfg(feature = "wgpu")]
mod renderer;
#[cfg(feature = "wgpu")]
pub use renderer::{ExternalImagePromotion, ExternalImagePromotionError};
pub mod scene;
pub mod tile_cache;
pub mod vello_backends;
#[cfg(feature = "wgpu")]
pub mod vello_rasterizer;
#[cfg(feature = "wgpu")]
pub mod vello_tile_rasterizer;

pub use crate::hit_test::{HitOpKind, HitResult, hit_test, hit_test_topmost};
pub use crate::external_key::{
    EXTERNAL_IMAGE_KEY_BASE, ExternalTexturePlacement, SourceAlpha, external_image_key,
};
#[cfg(feature = "wgpu")]
pub use crate::external_texture::ExternalTextureComposite;
pub use crate::registry::{FontRegistry, ImageRegistry};
#[cfg(feature = "wgpu")]
pub use crate::renderer::init::{NetrenderOptions, create_netrender_instance};
#[cfg(feature = "wgpu")]
pub use crate::renderer::{
    ColorLoad, OpaqueTenantInput, OpaqueTenantMetadata, OpaqueTenantReceipt, Renderer,
    RendererError, RetainedFragmentError,
};

pub use ::peniko;
#[cfg(feature = "wgpu")]
pub use vello::Error as VelloError;
pub use crate::scene::{
    CompositorSurface, FontBlob, FontId, Glyph, GradientKind, GradientStop, ImageData, ImageKey,
    NO_CLIP, PathOp, SHARP_CLIP, Scene, SceneBlendMode, SceneClip, SceneCompose, SceneFilter,
    SceneFontAxisTag, SceneGlyphRun, SceneGradient, SceneImage, SceneLayer, SceneOp, ScenePath,
    ScenePathStroke, ScenePattern, SceneFragment, SceneRect, SceneShape, SceneStroke,
    SceneStrokeCap, SceneStrokeJoin, SurfaceKey, Transform,
};
pub use crate::tile_cache::{TileCache, TileCoord};

#[cfg(all(feature = "wgpu", not(target_arch = "wasm32")))]
pub use netrender_device::{boot, boot_on, boot_shared, boot_with};
#[cfg(feature = "wgpu")]
pub use netrender_device::{
    BrushBlurPipeline, ClipRectanglePipeline, Compositor, LayerPresent, PresentedFrame,
    REQUIRED_FEATURES, REQUIRED_INTER_STAGE_VARIABLES, TenantNeeds, WgpuDevice, WgpuHandles,
    boot_async, boot_async_on, boot_async_shared, boot_async_with, build_brush_blur,
    build_clip_rectangle,
};
