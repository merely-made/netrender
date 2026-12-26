use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;

use log::warn;
use netrender::{
    ExternalTexturePlacement, Glyph as NrGlyph, ImageKey as NrImageKey, NO_CLIP, SHARP_CLIP, Scene,
    SceneGlyphRun, SceneImage, SceneOp, ScenePathStroke, ScenePattern, SceneShape, Transform,
    external_image_key,
};
use paint_list_api::{self as ple, FontResource, ImageKey, ImageResource, PaintCmd, PaintList};

#[cfg(feature = "resource-bundle")]
pub mod bundle;
mod composite;
mod convert;
mod emit;
mod rounded;
mod shadows;

#[cfg(test)]
mod tests;

use composite::{register_fonts, register_images};
use convert::*;
use emit::*;
use rounded::rounded_fill;
use shadows::emit_shadow;
pub use composite::{composite_paint_layers, CompositeLayer};
#[derive(Clone, Debug)]
pub struct ExternalTextureDraw {
    pub texture_key: u64,
    pub content_generation: Option<u64>,
    pub image_key: NrImageKey,
    pub placement: ExternalTexturePlacement,
    pub scene_op_boundary: usize,
}

#[derive(Clone, Debug)]
pub struct BoxShadowMaskRequest {
    pub key: NrImageKey,
    pub dim: u32,
    pub bounds: [f32; 4],
    pub corner_radius: f32,
    pub blur_radius_px: f32,
    pub invert: bool,
}

#[derive(Debug)]
pub struct TranslatedDisplayList {
    pub scene: Scene,
    pub external_textures: Vec<ExternalTextureDraw>,
    pub box_shadow_masks: Vec<BoxShadowMaskRequest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslationError {
    pub command: usize,
    pub reason: &'static str,
}

impl fmt::Display for TranslationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "paint command {}: {}", self.command, self.reason)
    }
}

impl std::error::Error for TranslationError {}

fn preflight_backdrop<C: Borrow<PaintCmd>>(
    viewport: ple::DeviceIntSize,
    commands: &[C],
    check_all_scopes: bool,
) -> Result<(), TranslationError> {
    if !check_all_scopes
        && !commands
            .iter()
            .any(|c| matches!(c.borrow(), PaintCmd::DrawBackdropBlur(_)))
    {
        return Ok(());
    }
    let mut layers = Vec::new();
    let mut transforms = 0usize;
    let mut seen = false;
    for (command, cmd) in commands.iter().enumerate() {
        let bad = |reason| TranslationError { command, reason };
        match cmd.borrow() {
            PaintCmd::PushTransform(_) => transforms += 1,
            PaintCmd::PopTransform => {
                transforms = transforms
                    .checked_sub(1)
                    .ok_or_else(|| bad("unbalanced transform"))?
            }
            PaintCmd::PushClip(_) => layers.push(false),
            PaintCmd::PushLayer(_) => layers.push(true),
            PaintCmd::DrawBackdropBlur(spec) => {
                let b = spec.bounds;
                if seen || transforms != 0 || !layers.is_empty() {
                    return Err(bad("backdrop requires one top-level pane"));
                }
                if ![b.min.x, b.min.y, b.max.x, b.max.y, spec.radius_px]
                    .iter()
                    .all(|v| v.is_finite())
                    || [b.min.x, b.min.y, b.max.x, b.max.y]
                        .iter()
                        .any(|v| v.fract() != 0.0)
                    || b.min.x < 0.0
                    || b.min.y < 0.0
                    || b.max.x > viewport.width as f32
                    || b.max.y > viewport.height as f32
                    || b.min.x >= b.max.x
                    || b.min.y >= b.max.y
                    || spec.radius_px < 0.0
                {
                    return Err(bad("invalid backdrop bounds or radius"));
                }
                seen = true;
            }
            PaintCmd::PopClip => {
                if layers.pop() != Some(false) {
                    return Err(bad("unbalanced clip"));
                }
            }
            PaintCmd::PopLayer => {
                if layers.pop() != Some(true) {
                    return Err(bad("unbalanced layer"));
                }
            }
            _ => {}
        }
    }
    if transforms != 0 || !layers.is_empty() {
        return Err(TranslationError {
            command: commands.len(),
            reason: "unterminated scopes",
        });
    }
    Ok(())
}

fn preflight_borders<C: Borrow<PaintCmd>>(
    commands: &[C],
    images: &[ImageResource],
    mode: TranslationMode,
) -> Result<(), TranslationError> {
    for (command, cmd) in commands.iter().enumerate() {
        let PaintCmd::DrawBorder(border) = cmd.borrow() else {
            continue;
        };
        let reason = match &border.details {
            ple::BorderDetails::Normal(sides) => mode.normal_border(border, sides).err(),
            ple::BorderDetails::NinePatch(np) => {
                let bounds = &border.placement.bounds;
                let widths = &border.widths;
                if [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y]
                    .iter()
                    .any(|value| !value.is_finite())
                {
                    Some("non-finite border bounds")
                } else if [widths.top, widths.right, widths.bottom, widths.left]
                    .iter()
                    .any(|width| !width.is_finite() || *width < 0.0)
                {
                    Some("invalid nine-patch border width")
                } else {
                    match &np.source {
                        ple::NinePatchSource::Image(key, _) => {
                            if np.width <= 0 || np.height <= 0 {
                                Some("nine-patch source extent is not positive")
                            } else if np.slice.top < 0
                                || np.slice.bottom < 0
                                || np.slice.left < 0
                                || np.slice.right < 0
                            {
                                Some("negative nine-patch source slice")
                            } else if np.slice.top > np.height
                                || np.slice.bottom > np.height
                                || np.slice.left > np.width
                                || np.slice.right > np.width
                            {
                                Some("nine-patch source slice exceeds its axis extent")
                            } else if !images.iter().any(|image| image.key == *key) {
                                Some("nine-patch source image is not registered")
                            } else {
                                None
                            }
                        }
                        _ => Some("nine-patch gradient source is not lowered"),
                    }
                }
            }
        };
        if let Some(reason) = reason {
            return Err(TranslationError { command, reason });
        }
    }
    Ok(())
}

pub fn translate_paint_list<L: PaintList>(list: &L) -> Result<Scene, TranslationError> {
    translate_list(list, TranslationMode::Scene).map(|translated| translated.scene)
}

pub fn translate_live_paint_list<L: PaintList>(
    list: &L,
) -> Result<TranslatedDisplayList, TranslationError> {
    translate_list(list, TranslationMode::Live)
}

fn translate_list<L: PaintList>(
    list: &L,
    mode: TranslationMode,
) -> Result<TranslatedDisplayList, TranslationError> {
    stream::translate_stream(
        list.viewport(),
        list.commands(),
        list.fonts(),
        list.images(),
        mode,
    )
}

pub fn translate_envelope(
    envelope: &paint_list_api::PaintEnvelope,
) -> Result<Scene, TranslationError> {
    translate_paint_list(envelope)
}

pub fn translate_paint_cmds_to_fragment(
    commands: &[PaintCmd],
    fonts: &[FontResource],
    images: &[ImageResource],
) -> Result<netrender::scene::SceneFragment, TranslationError> {
    let translated = stream::translate_stream(
        paint_list_api::DeviceIntSize::new(1, 1),
        commands,
        fonts,
        images,
        TranslationMode::Scene,
    )?;
    if !translated.external_textures.is_empty() {
        log::warn!(
            "translate_paint_cmds_to_fragment: {} DrawExternalTexture command(s) skipped — \
             external textures are per-frame composite state and cannot be retained in a \
             fragment (Path-B leaves keep the envelope path)",
            translated.external_textures.len()
        );
    }
    Ok(netrender::scene::SceneFragment::from_scene(
        translated.scene,
    ))
}

pub fn translate_envelope_with_external_textures(
    envelope: &paint_list_api::PaintEnvelope,
) -> Result<TranslatedDisplayList, TranslationError> {
    translate_paint_cmd_stream(
        envelope.viewport(),
        envelope.commands(),
        envelope.fonts(),
        envelope.images(),
    )
}

pub fn draw_unsupported_borders_solid(commands: &mut [PaintCmd]) -> usize {
    let mut changed = 0;
    for command in commands {
        let PaintCmd::DrawBorder(border) = command else {
            continue;
        };
        let ple::BorderDetails::Normal(sides) = &border.details else {
            continue;
        };
        if normal_border_mode(border, sides, true) == Ok(NormalBorderMode::SolidFallback) {
            border.details = ple::BorderDetails::Normal(solid_sides(sides));
            changed += 1;
        }
    }
    changed
}

mod stream;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TranslationMode {
    Portable,
    Scene,
    Live,
}

impl TranslationMode {
    fn normal_border(
        self,
        border: &ple::BorderItem,
        sides: &ple::NormalBorder,
    ) -> Result<NormalBorderMode, &'static str> {
        normal_border_mode(border, sides, self == Self::Live)
    }
}

pub use stream::translate_paint_cmd_stream;
