#![allow(
    clippy::unreadable_literal,
    clippy::new_without_default,
    clippy::too_many_arguments,
    unknown_lints,
    mismatched_lifetime_syntaxes
)]

pub mod types;
#[cfg(feature = "wgpu")]
pub(crate) mod adapter;
#[cfg(feature = "wgpu")]
pub(crate) mod binding;
#[cfg(feature = "wgpu")]
pub mod compositor;
#[cfg(feature = "wgpu")]
pub(crate) mod core;
#[cfg(feature = "wgpu")]
pub(crate) mod frame;
#[cfg(feature = "wgpu")]
pub(crate) mod pipeline;
#[cfg(feature = "wgpu")]
pub(crate) mod readback;
#[cfg(feature = "wgpu")]
pub mod render_graph;
#[cfg(feature = "wgpu")]
pub(crate) mod shader;

pub use crate::types::{GradientKind, SurfaceKey};
#[cfg(feature = "wgpu")]
pub use crate::adapter::WgpuDevice;
#[cfg(feature = "wgpu")]
pub use crate::compositor::{Compositor, LayerPresent, PresentedFrame};
#[cfg(all(feature = "wgpu", not(target_arch = "wasm32")))]
pub use crate::core::{boot, boot_on, boot_shared, boot_with};
#[cfg(feature = "wgpu")]
pub use crate::core::{
    BootError, REQUIRED_FEATURES, REQUIRED_INTER_STAGE_VARIABLES, TenantNeeds, WgpuHandles,
    boot_async, boot_async_on, boot_async_shared, boot_async_with,
};
#[cfg(feature = "wgpu")]
pub use crate::pipeline::{
    BrushBlurPipeline, ClipRectanglePipeline, ColorMatrixPipeline, build_brush_blur,
    build_clip_rectangle, build_color_matrix,
};
