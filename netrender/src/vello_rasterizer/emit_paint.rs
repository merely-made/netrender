use std::borrow::Cow;

use peniko::kurbo::{Affine, Point, Rect};
use peniko::{
    self, BlendMode, Color, ColorStop, Compose, Extend, Fill, Gradient, ImageBrush, ImageData,
    ImageFormat, ImageQuality, Mix,
};

use crate::scene::{
    GradientKind, ImageKey, NO_CLIP, SceneGradient, SceneImage, ScenePattern, Transform,
};

use super::{push_clip_layer, transform_to_affine, unpremultiply_color};
use super::ImageLookup;
pub(super) fn emit_gradient(
    vscene: &mut vello::Scene,
    grad: &SceneGradient,
    transforms: &[Transform],
) {
    let target = Rect::new(
        grad.x0 as f64,
        grad.y0 as f64,
        grad.x1 as f64,
        grad.y1 as f64,
    );
    let world = transform_to_affine(&transforms[grad.transform_id as usize]);

    let stops: Vec<ColorStop> = grad
        .stops
        .iter()
        .map(|s| ColorStop::from((s.offset, unpremultiply_color(s.color))))
        .collect();

    let (mut peniko_grad, brush_xform) = match grad.kind {
        GradientKind::Linear => {
            let [sx, sy, ex, ey] = grad.params;
            let g = Gradient::new_linear(
                Point::new(sx as f64, sy as f64),
                Point::new(ex as f64, ey as f64),
            )
            .with_stops(stops.as_slice());
            (g, None)
        }
        GradientKind::Radial => {
            let [cx, cy, rx, ry] = grad.params;
            let circular = (rx - ry).abs() < 1e-3;
            if circular {
                let g = Gradient::new_radial(Point::new(cx as f64, cy as f64), rx)
                    .with_stops(stops.as_slice());
                (g, None)
            } else {
                let g = Gradient::new_radial(Point::ORIGIN, 1.0).with_stops(stops.as_slice());
                let bx = Affine::translate((cx as f64, cy as f64))
                    * Affine::scale_non_uniform(rx as f64, ry as f64);
                (g, Some(bx))
            }
        }
        GradientKind::Conic => {
            let [cx, cy, start_angle, _pad] = grad.params;
            let g = Gradient::new_sweep(
                Point::new(cx as f64, cy as f64),
                start_angle,
                start_angle + std::f32::consts::TAU,
            )
            .with_stops(stops.as_slice());
            (g, None)
        }
    };

    if grad.repeat {
        peniko_grad.extend = Extend::Repeat;
    }

    let needs_clip = grad.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, grad.clip_rect, grad.clip_corner_radii);
    }
    vscene.fill(Fill::NonZero, world, &peniko_grad, brush_xform, &target);
    if needs_clip {
        vscene.pop_layer();
    }
}

fn crop_to_uv(img: &ImageData, uv: [f32; 4]) -> ImageData {
    let (iw, ih) = (img.width, img.height);
    let px = |u: f32, dim: u32| (u * dim as f32).round().clamp(0.0, dim as f32) as u32;
    let sx0 = px(uv[0], iw);
    let sy0 = px(uv[1], ih);
    let sx1 = px(uv[2], iw).max(sx0 + 1).min(iw);
    let sy1 = px(uv[3], ih).max(sy0 + 1).min(ih);
    let (sw, sh) = (sx1 - sx0, sy1 - sy0);
    let bytes: &[u8] = img.data.as_ref();
    let mut out = Vec::with_capacity((sw * sh * 4) as usize);
    for row in 0..sh {
        let y = sy0 + row;
        let start = (((y * iw) + sx0) * 4) as usize;
        out.extend_from_slice(&bytes[start..start + (sw * 4) as usize]);
    }
    ImageData {
        data: peniko::Blob::new(std::sync::Arc::new(out)),
        format: ImageFormat::Rgba8,
        alpha_type: img.alpha_type,
        width: sw,
        height: sh,
    }
}

pub(super) fn emit_image(
    vscene: &mut vello::Scene,
    image: &SceneImage,
    transforms: &[Transform],
    cache: &ImageLookup<'_>,
) -> Option<ImageKey> {
    let Some(img) = cache.get(&image.key) else {
        return Some(image.key);
    };

    let (alpha, chromatic) = split_tint(image.color);
    let target = Rect::new(
        image.x0 as f64,
        image.y0 as f64,
        image.x1 as f64,
        image.y1 as f64,
    );
    let world = transform_to_affine(&transforms[image.transform_id as usize]);

    let quality = if image.nearest {
        ImageQuality::Low
    } else {
        ImageQuality::Medium
    };
    let (brush, brush_xform) = if image.clamp_to_uv {
        let sub = crop_to_uv(&img, image.uv);
        let (sw, sh) = (sub.width, sub.height);
        (
            ImageBrush::new(sub)
                .with_alpha(alpha)
                .with_extend(Extend::Pad)
                .with_quality(quality),
            uv_to_target_affine([0.0, 0.0, 1.0, 1.0], target, sw, sh),
        )
    } else {
        let (iw, ih) = (img.width, img.height);
        (
            ImageBrush::new(Cow::into_owned(img))
                .with_alpha(alpha)
                .with_quality(quality),
            uv_to_target_affine(image.uv, target, iw, ih),
        )
    };

    let needs_clip = image.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, image.clip_rect, image.clip_corner_radii);
    }

    if let Some(chromatic_color) = chromatic {
        vscene.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &target);
        vscene.fill(Fill::NonZero, world, &brush, Some(brush_xform), &target);
        vscene.push_layer(
            Fill::NonZero,
            BlendMode::new(Mix::Multiply, Compose::SrcAtop),
            1.0,
            Affine::IDENTITY,
            &target,
        );
        vscene.fill(Fill::NonZero, world, chromatic_color, None, &target);
        vscene.pop_layer();
        vscene.pop_layer();
    } else {
        vscene.fill(Fill::NonZero, world, &brush, Some(brush_xform), &target);
    }

    if needs_clip {
        vscene.pop_layer();
    }
    None
}

pub(super) fn emit_pattern(
    vscene: &mut vello::Scene,
    pattern: &ScenePattern,
    transforms: &[Transform],
    cache: &ImageLookup<'_>,
) -> Option<ImageKey> {
    let Some(img) = cache.get(&pattern.tile) else {
        return Some(pattern.tile);
    };

    let sx = if pattern.scale[0] > 0.0 {
        pattern.scale[0] as f64
    } else {
        1.0
    };
    let sy = if pattern.scale[1] > 0.0 {
        pattern.scale[1] as f64
    } else {
        1.0
    };

    let target = Rect::new(
        pattern.extent[0] as f64,
        pattern.extent[1] as f64,
        pattern.extent[2] as f64,
        pattern.extent[3] as f64,
    );

    let brush = ImageBrush::new(Cow::into_owned(img))
        .with_extend(Extend::Repeat)
        .with_quality(if pattern.nearest {
            ImageQuality::Low
        } else {
            ImageQuality::Medium
        });
    let brush_xform = Affine::translate((target.x0, target.y0)) * Affine::scale_non_uniform(sx, sy);
    let world = transform_to_affine(&transforms[pattern.transform_id as usize]);

    let needs_clip = pattern.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, pattern.clip_rect, pattern.clip_corner_radii);
    }
    vscene.fill(Fill::NonZero, world, &brush, Some(brush_xform), &target);
    if needs_clip {
        vscene.pop_layer();
    }
    None
}

fn uv_to_target_affine(uv: [f32; 4], target: Rect, image_w: u32, image_h: u32) -> Affine {
    let (u0, v0, u1, v1) = (uv[0] as f64, uv[1] as f64, uv[2] as f64, uv[3] as f64);
    let w = image_w as f64;
    let h = image_h as f64;
    let src_x0 = u0 * w;
    let src_y0 = v0 * h;
    let src_w = (u1 - u0) * w;
    let src_h = (v1 - v0) * h;
    let tgt_w = target.width();
    let tgt_h = target.height();
    let sx = if src_w.abs() > 0.0 {
        tgt_w / src_w
    } else {
        1.0
    };
    let sy = if src_h.abs() > 0.0 {
        tgt_h / src_h
    } else {
        1.0
    };
    Affine::translate((target.x0 - src_x0 * sx, target.y0 - src_y0 * sy))
        * Affine::scale_non_uniform(sx, sy)
}

fn split_tint(color: [f32; 4]) -> (f32, Option<Color>) {
    let [r, g, b, a] = color;
    let a_clamped = a.clamp(0.0, 1.0);
    if a_clamped <= 0.0 {
        return (0.0, None);
    }
    let sr = (r / a_clamped).clamp(0.0, 1.0);
    let sg = (g / a_clamped).clamp(0.0, 1.0);
    let sb = (b / a_clamped).clamp(0.0, 1.0);
    let achromatic = (sr - 1.0).abs() < 1e-3 && (sg - 1.0).abs() < 1e-3 && (sb - 1.0).abs() < 1e-3;
    if achromatic {
        (a_clamped, None)
    } else {
        let chromatic = Color::from_rgba8(
            (sr * 255.0).round() as u8,
            (sg * 255.0).round() as u8,
            (sb * 255.0).round() as u8,
            255,
        );
        (a_clamped, Some(chromatic))
    }
}
