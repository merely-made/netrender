use peniko::kurbo::{Cap, Join, Point, Rect, RoundedRect, RoundedRectRadii, Stroke};
use peniko::{self, Fill, FontData};

use crate::scene::{
    FontBlob, NO_CLIP, SceneBlendMode, SceneBoxShadow, SceneClip, SceneGlyphRun, SceneLayer, SceneRect,
    SceneShape, SceneStroke, SceneStrokeCap, SceneStrokeJoin, Transform,
};

use super::near_tile::path_near_tile;
use super::{SceneView, build_bez_path, push_clip_layer, transform_to_affine, unpremultiply_color};
fn map_stroke_cap(c: SceneStrokeCap) -> Cap {
    match c {
        SceneStrokeCap::Butt => Cap::Butt,
        SceneStrokeCap::Round => Cap::Round,
        SceneStrokeCap::Square => Cap::Square,
    }
}

fn map_stroke_join(j: SceneStrokeJoin) -> Join {
    match j {
        SceneStrokeJoin::Bevel => Join::Bevel,
        SceneStrokeJoin::Miter => Join::Miter,
        SceneStrokeJoin::Round => Join::Round,
    }
}

fn map_layer_blend(b: SceneBlendMode, c: crate::scene::SceneCompose) -> peniko::BlendMode {
    let mix = match b {
        SceneBlendMode::Normal => peniko::Mix::Normal,
        SceneBlendMode::Multiply => peniko::Mix::Multiply,
        SceneBlendMode::Screen => peniko::Mix::Screen,
        SceneBlendMode::Overlay => peniko::Mix::Overlay,
        SceneBlendMode::Darken => peniko::Mix::Darken,
        SceneBlendMode::Lighten => peniko::Mix::Lighten,
    };
    let compose = match c {
        crate::scene::SceneCompose::SrcOver => peniko::Compose::SrcOver,
        crate::scene::SceneCompose::DestIn => peniko::Compose::DestIn,
        crate::scene::SceneCompose::Plus => peniko::Compose::Plus,
    };
    peniko::BlendMode::new(mix, compose)
}

pub(super) fn emit_rect(vscene: &mut vello::Scene, rect: &SceneRect, transforms: &[Transform]) {
    let affine = transform_to_affine(&transforms[rect.transform_id as usize]);
    let shape = Rect::new(
        rect.x0 as f64,
        rect.y0 as f64,
        rect.x1 as f64,
        rect.y1 as f64,
    );
    let color = unpremultiply_color(rect.color);

    let needs_clip = rect.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, rect.clip_rect, rect.clip_corner_radii);
    }
    vscene.fill(Fill::NonZero, affine, color, None, &shape);
    if needs_clip {
        vscene.pop_layer();
    }
}

pub(super) fn emit_glyph_run(
    vscene: &mut vello::Scene,
    run: &SceneGlyphRun,
    fonts: &[FontBlob],
    transforms: &[Transform],
    tile: Option<([f32; 4], f32)>,
) {
    if run.font_id == 0 || run.glyphs.is_empty() {
        return;
    }
    let blob = &fonts[run.font_id as usize];
    let font_data = FontData {
        data: blob.data.clone(),
        index: blob.index,
    };
    let world = transform_to_affine(&transforms[run.transform_id as usize]);
    let color = unpremultiply_color(run.color);

    let needs_clip = run.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, run.clip_rect, run.clip_corner_radii);
    }

    use skrifa::MetadataProvider;
    let tile_valid = tile.is_some_and(|(rect, scale)| {
        scale.is_finite()
            && scale > 0.0
            && rect.iter().all(|v| v.is_finite())
            && run.font_size.is_finite()
            && run.font_size > 0.0
            && run
                .font_axis_values
                .iter()
                .all(|(_, value)| value.is_finite())
            && transforms[run.transform_id as usize]
                .m
                .iter()
                .all(|v| v.is_finite())
    });
    let font = tile_valid
        .then(|| skrifa::FontRef::from_index(blob.data.data(), blob.index).ok())
        .flatten();
    let can_cull = font.as_ref().is_some_and(|font| {
        ![
            *b"COLR", *b"CPAL", *b"CBDT", *b"CBLC", *b"EBDT", *b"EBLC", *b"sbix", *b"SVG ",
            *b"bdat", *b"bloc",
        ]
        .iter()
        .any(|tag| font.table_data(skrifa::Tag::new(tag)).is_some())
    });
    let location = if can_cull {
        font.as_ref().map(|font| {
            let settings = run
                .font_axis_values
                .iter()
                .filter_map(|(tag, value)| std::str::from_utf8(tag).ok().map(|tag| (tag, *value)));
            font.axes().location(settings)
        })
    } else {
        None
    };
    let outlines = if can_cull {
        font.as_ref().map(|font| font.outline_glyphs())
    } else {
        None
    };
    let mut bounds_cache = std::collections::HashMap::<u32, Option<[f32; 4]>>::new();
    let glyphs_iter = run
        .glyphs
        .iter()
        .filter(|g| {
            let (Some(outlines), Some(location), Some((rect, scale))) =
                (&outlines, &location, tile)
            else {
                return true;
            };
            let bounds = bounds_cache.entry(g.id).or_insert_with(|| {
                let outline = outlines.get(skrifa::GlyphId::new(g.id))?;
                let mut pen = skrifa::outline::pen::ControlBoundsPen::default();
                outline
                    .draw(
                        skrifa::outline::DrawSettings::unhinted(
                            skrifa::instance::Size::new(run.font_size),
                            location,
                        ),
                        &mut pen,
                    )
                    .ok()?;
                let b = pen.bounding_box()?;
                Some([b.x_min, b.y_min, b.x_max, b.y_max])
            });
            let Some(bounds) = *bounds else {
                return true;
            };
            let local = [
                g.x + bounds[0],
                g.y - bounds[3],
                g.x + bounds[2],
                g.y - bounds[1],
            ];
            if !local.iter().all(|v| v.is_finite()) {
                return true;
            }
            let corners = [
                (local[0], local[1]),
                (local[2], local[1]),
                (local[0], local[3]),
                (local[2], local[3]),
            ];
            let mut extent = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for (x, y) in corners {
                let p = world * Point::new(x as f64, y as f64);
                extent[0] = extent[0].min(p.x);
                extent[1] = extent[1].min(p.y);
                extent[2] = extent[2].max(p.x);
                extent[3] = extent[3].max(p.y);
            }
            if !extent.iter().all(|v| v.is_finite()) {
                return true;
            }
            let margin =
                2.0 / scale as f64 + extent.iter().fold(0.0_f64, |m, v| m.max(v.abs())) * 1e-6;
            !(extent[2] + margin < rect[0] as f64
                || extent[0] - margin > rect[2] as f64
                || extent[3] + margin < rect[1] as f64
                || extent[1] - margin > rect[3] as f64)
        })
        .map(|g| vello::Glyph {
            id: g.id,
            x: g.x,
            y: g.y,
        });

    let normalized_coords: Vec<vello::NormalizedCoord> = if run.font_axis_values.is_empty() {
        Vec::new()
    } else {
        compute_normalized_coords(blob, &run.font_axis_values)
    };

    let mut draw = vscene
        .draw_glyphs(&font_data)
        .font_size(run.font_size)
        .transform(world)
        .brush(color);
    if !normalized_coords.is_empty() {
        draw = draw.normalized_coords(&normalized_coords);
    }
    draw.draw(Fill::NonZero, glyphs_iter);

    if needs_clip {
        vscene.pop_layer();
    }
}

fn compute_normalized_coords(
    blob: &FontBlob,
    user_settings: &[(crate::scene::SceneFontAxisTag, f32)],
) -> Vec<vello::NormalizedCoord> {
    use skrifa::MetadataProvider;
    let Ok(font) = skrifa::FontRef::from_index(blob.data.data(), blob.index) else {
        return Vec::new();
    };
    let axes = font.axes();
    if axes.len() == 0 {
        return Vec::new();
    }
    let settings: Vec<(&str, f32)> = user_settings
        .iter()
        .filter_map(|(tag, value)| std::str::from_utf8(tag).ok().map(|s| (s, *value)))
        .collect();
    axes.location(settings)
        .coords()
        .iter()
        .map(|c| c.to_bits())
        .collect()
}

pub(super) fn emit_box_shadow(
    scene: &mut vello::Scene,
    shadow: &SceneBoxShadow,
    transforms: &[Transform],
) {
    let [x0, y0, x1, y1] = shadow.blur_rect.map(f64::from);
    scene.draw_blurred_rounded_rect_in(
        &build_bez_path(&shadow.clip),
        transform_to_affine(&transforms[shadow.transform_id as usize]),
        Rect::new(x0, y0, x1, y1),
        unpremultiply_color(shadow.color),
        f64::from(shadow.radius),
        f64::from(shadow.std_dev),
        shadow.invert,
    );
}

pub(super) fn emit_shape(
    vscene: &mut vello::Scene,
    shape: &SceneShape,
    view: &SceneView<'_>,
    tile: Option<([f32; 4], f32)>,
) {
    if shape.fill_color.is_none() && shape.stroke.is_none() {
        return;
    }
    let affine = transform_to_affine(&view.transforms[shape.transform_id as usize]);
    let stroke = shape.stroke.as_ref().map(|stroke| {
        let style = Stroke::new(stroke.width as f64)
            .with_caps(map_stroke_cap(stroke.cap))
            .with_join(map_stroke_join(stroke.join));
        let style = if stroke.dash_pattern.is_empty() {
            style
        } else {
            style.with_dashes(
                stroke.dash_offset as f64,
                stroke.dash_pattern.iter().map(|&v| v as f64),
            )
        };
        (style, unpremultiply_color(stroke.color))
    });
    let bp = path_near_tile(
        &shape.path,
        &view.contours,
        stroke.as_ref().map(|(style, _)| style),
        affine,
        tile,
    );
    if bp.elements().is_empty() {
        return;
    }

    let needs_clip = shape.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, shape.clip_rect, shape.clip_corner_radii);
    }

    if let Some(color) = shape.fill_color {
        let fill = unpremultiply_color(color);
        vscene.fill(Fill::NonZero, affine, fill, None, &bp);
    }
    if let Some((style, color)) = &stroke {
        vscene.stroke(style, affine, *color, None, &bp);
    }

    if needs_clip {
        vscene.pop_layer();
    }
}

pub(super) fn emit_stroke(
    vscene: &mut vello::Scene,
    stroke: &SceneStroke,
    transforms: &[Transform],
) {
    let affine = transform_to_affine(&transforms[stroke.transform_id as usize]);
    let rect = Rect::new(
        stroke.x0 as f64,
        stroke.y0 as f64,
        stroke.x1 as f64,
        stroke.y1 as f64,
    );
    let color = unpremultiply_color(stroke.color);
    let mut style = Stroke::new(stroke.stroke_width as f64)
        .with_caps(map_stroke_cap(stroke.cap))
        .with_join(map_stroke_join(stroke.join));
    if !stroke.dash_pattern.is_empty() {
        style = style.with_dashes(
            stroke.dash_offset as f64,
            stroke.dash_pattern.iter().map(|&v| v as f64),
        );
    }

    let needs_clip = stroke.clip_rect != NO_CLIP;
    if needs_clip {
        push_clip_layer(vscene, stroke.clip_rect, stroke.clip_corner_radii);
    }

    let any_radii = stroke.stroke_corner_radii.iter().any(|&r| r > 0.0);
    if any_radii {
        let rrect = RoundedRect::from_rect(
            rect,
            RoundedRectRadii::new(
                stroke.stroke_corner_radii[0] as f64,
                stroke.stroke_corner_radii[1] as f64,
                stroke.stroke_corner_radii[2] as f64,
                stroke.stroke_corner_radii[3] as f64,
            ),
        );
        vscene.stroke(&style, affine, color, None, &rrect);
    } else {
        vscene.stroke(&style, affine, color, None, &rect);
    }

    if needs_clip {
        vscene.pop_layer();
    }
}

pub(crate) fn emit_push_layer(
    vscene: &mut vello::Scene,
    layer: &SceneLayer,
    transforms: &[Transform],
    viewport_width: u32,
    viewport_height: u32,
) {
    let blend = map_layer_blend(layer.blend_mode, layer.compose);
    let alpha = layer.alpha.clamp(0.0, 1.0);
    let world = transform_to_affine(&transforms[layer.transform_id as usize]);

    match &layer.clip {
        SceneClip::None => {
            let viewport = Rect::new(0.0, 0.0, viewport_width as f64, viewport_height as f64);
            vscene.push_layer(Fill::NonZero, blend, alpha, world, &viewport);
        }
        SceneClip::Rect { rect, radii } => {
            let r = Rect::new(
                rect[0] as f64,
                rect[1] as f64,
                rect[2] as f64,
                rect[3] as f64,
            );
            if radii.iter().any(|&v| v > 0.0) {
                let rrect = RoundedRect::from_rect(
                    r,
                    RoundedRectRadii::new(
                        radii[0] as f64,
                        radii[1] as f64,
                        radii[2] as f64,
                        radii[3] as f64,
                    ),
                );
                vscene.push_layer(Fill::NonZero, blend, alpha, world, &rrect);
            } else {
                vscene.push_layer(Fill::NonZero, blend, alpha, world, &r);
            }
        }
        SceneClip::Path(path) => {
            let bez = build_bez_path(path);
            vscene.push_layer(Fill::NonZero, blend, alpha, world, &bez);
        }
    }
}
