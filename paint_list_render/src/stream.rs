use std::borrow::Borrow;

use super::*;

pub fn translate_paint_cmd_stream(
    viewport: paint_list_api::DeviceIntSize,
    commands: &[PaintCmd],
    fonts: &[FontResource],
    images: &[ImageResource],
) -> Result<TranslatedDisplayList, TranslationError> {
    translate_stream(viewport, commands, fonts, images, TranslationMode::Portable)
}

pub(super) fn translate_stream<C: Borrow<PaintCmd>>(
    viewport: paint_list_api::DeviceIntSize,
    commands: &[C],
    fonts: &[FontResource],
    images: &[ImageResource],
    mode: TranslationMode,
) -> Result<TranslatedDisplayList, TranslationError> {
    preflight_backdrop(viewport, commands, mode == TranslationMode::Live)?;
    preflight_borders(commands, images, mode)?;
    let viewport_w = viewport.width.max(0) as u32;
    let viewport_h = viewport.height.max(0) as u32;
    let mut scene = Scene::new(viewport_w, viewport_h);
    let mut external_textures = Vec::new();
    let font_map = register_fonts(&mut scene, fonts);
    let image_map = register_images(&mut scene, images);
    let image_dims: HashMap<ImageKey, (u32, u32)> = images
        .iter()
        .map(|ir| (ir.key, (ir.width, ir.height)))
        .collect();
    let mut transform_stack: Vec<u32> = Vec::new();

    let mut rest = commands;
    while let Some((cmd, after)) = rest.split_first() {
        rest = after;
        let tid = transform_stack.last().copied().unwrap_or(0);
        match cmd.borrow() {
            PaintCmd::PushClip(spec) => {
                if let Some(shape) = rounded_fill(spec, after, tid) {
                    scene.push_shape(shape);
                    rest = &after[2..];
                } else {
                    emit_push_clip(&mut scene, spec, tid);
                }
            }
            PaintCmd::PopClip => {
                scene.pop_layer();
            }
            PaintCmd::PushTransform(spec) => {
                let parent = transform_at(&scene, tid);
                let local = compose_with_origin(
                    &layout_transform_to_scene(&spec.transform),
                    spec.origin.x,
                    spec.origin.y,
                );
                let composed = Transform {
                    m: mat_mul(&parent.m, &local.m),
                };
                scene.transforms.push(composed);
                transform_stack.push((scene.transforms.len() - 1) as u32);
                let _ = spec.kind;
            }
            PaintCmd::PopTransform => {
                transform_stack.pop();
            }
            PaintCmd::PushLayer(spec) => emit_push_layer(&mut scene, spec, tid),
            PaintCmd::DrawBackdropBlur(spec) => {
                let (x0, y0, x1, y1) = rect_corners(&spec.bounds);
                let mut layer = netrender::SceneLayer::clip(netrender::SceneClip::Rect {
                    rect: [x0, y0, x1, y1],
                    radii: [0.0; 4],
                });
                layer.backdrop_filter =
                    Some(netrender::SceneFilter::BackdropBlurMirrored(spec.radius_px));
                scene.push_layer(layer);
                scene.pop_layer();
            }
            PaintCmd::PopLayer => {
                scene.pop_layer();
            }

            PaintCmd::DrawRect(r) => {
                let (x0, y0, x1, y1) = rect_corners(&r.placement.bounds);
                scene.push_rect_transformed(x0, y0, x1, y1, color_to_array(&r.color), tid);
            }
            PaintCmd::DrawStroke(s) => {
                let (dash_pattern, dash_offset) = dash_to_scene(&s.dash);
                scene.push_shape(SceneShape {
                    path: path_data_to_scene_path(&s.path),
                    fill_color: None,
                    stroke: Some(ScenePathStroke {
                        color: color_to_array(&s.color),
                        width: s.width,
                        cap: stroke_cap_to_scene(s.cap),
                        join: stroke_join_to_scene(s.join),
                        dash_pattern,
                        dash_offset,
                    }),
                    transform_id: tid,
                    clip_rect: NO_CLIP,
                    clip_corner_radii: SHARP_CLIP,
                });
            }
            PaintCmd::DrawLine(line) => {
                let (x0, y0, x1, y1) = rect_corners(&line.placement.bounds);
                scene.push_rect_transformed(x0, y0, x1, y1, color_to_array(&line.color), tid);
            }
            PaintCmd::DrawPath(p) => {
                let fill_color = p.fill.as_ref().map(color_to_array);
                let stroke = p.stroke.as_ref().map(|st| {
                    let (dash_pattern, dash_offset) = dash_to_scene(&st.dash);
                    ScenePathStroke {
                        color: color_to_array(&st.color),
                        width: st.width,
                        cap: stroke_cap_to_scene(st.cap),
                        join: stroke_join_to_scene(st.join),
                        dash_pattern,
                        dash_offset,
                    }
                });
                if fill_color.is_some() || stroke.is_some() {
                    scene.push_shape(SceneShape {
                        path: path_data_to_scene_path(&p.path),
                        fill_color,
                        stroke,
                        transform_id: tid,
                        clip_rect: NO_CLIP,
                        clip_corner_radii: SHARP_CLIP,
                    });
                }
            }
            PaintCmd::DrawBorder(border) => match &border.details {
                ple::BorderDetails::NinePatch(np) => {
                    emit_nine_patch(&mut scene, border, np, &image_map, tid)
                }
                ple::BorderDetails::Normal(sides) => {
                    let mode = mode.normal_border(border, sides)
                        .expect("border preflight already admitted this command");
                    emit_border_first_cut(&mut scene, border, sides, mode, tid);
                }
            },
            PaintCmd::DrawLinearGradient(g) => emit_linear_gradient(&mut scene, g, tid),
            PaintCmd::DrawRadialGradient(g) => emit_radial_gradient(&mut scene, g, tid),
            PaintCmd::DrawConicGradient(g) => emit_conic_gradient(&mut scene, g, tid),
            PaintCmd::DrawText(t) => {
                if t.glyphs.is_empty() {
                } else if let Some(&(font_id, axes)) = font_map.get(&t.font_instance) {
                    let glyphs: Vec<NrGlyph> = t
                        .glyphs
                        .iter()
                        .map(|g| NrGlyph {
                            id: g.index,
                            x: g.point.x,
                            y: g.point.y,
                        })
                        .collect();
                    scene.ops.push(SceneOp::GlyphRun(SceneGlyphRun {
                        font_id,
                        font_size: t.font_size,
                        glyphs,
                        color: color_to_array(&t.color),
                        transform_id: tid,
                        clip_rect: NO_CLIP,
                        clip_corner_radii: SHARP_CLIP,
                        font_axis_values: axes.to_vec(),
                    }));
                } else {
                    warn!(
                        "[paint translator] DrawText references unregistered font {:?}; skipping",
                        t.font_instance
                    );
                }
            }
            PaintCmd::DrawImage(img) => {
                if let Some(&nr_key) = image_map.get(&img.image_key) {
                    let (x0, y0, x1, y1) = rect_corners(&img.placement.bounds);
                    scene.ops.push(SceneOp::Image(SceneImage {
                        x0,
                        y0,
                        x1,
                        y1,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: color_to_array(&img.color),
                        key: nr_key,
                        transform_id: tid,
                        clip_rect: NO_CLIP,
                        clip_corner_radii: SHARP_CLIP,
                        clamp_to_uv: false,
                        nearest: !matches!(img.image_rendering, ple::ImageRendering::Auto),
                    }));
                } else {
                    warn!(
                        "[paint translator] DrawImage references unregistered image {:?}; skipping",
                        img.image_key
                    );
                }
            }
            PaintCmd::DrawRepeatingImage(ri) => {
                if let Some(&nr_key) = image_map.get(&ri.image_key) {
                    let (x0, y0, x1, y1) = rect_corners(&ri.placement.bounds);
                    let (nw, nh) = image_dims.get(&ri.image_key).copied().unwrap_or((0, 0));
                    let sx = if nw > 0 && ri.stretch_size.width > 0.0 {
                        ri.stretch_size.width / nw as f32
                    } else {
                        1.0
                    };
                    let sy = if nh > 0 && ri.stretch_size.height > 0.0 {
                        ri.stretch_size.height / nh as f32
                    } else {
                        1.0
                    };
                    scene.ops.push(SceneOp::Pattern(ScenePattern {
                        tile: nr_key,
                        extent: [x0, y0, x1, y1],
                        scale: [sx, sy],
                        transform_id: tid,
                        clip_rect: NO_CLIP,
                        clip_corner_radii: [0.0; 4],
                        nearest: !matches!(ri.image_rendering, ple::ImageRendering::Auto),
                    }));
                } else {
                    warn!(
                        "[paint translator] DrawRepeatingImage references unregistered image {:?}; skipping",
                        ri.image_key
                    );
                }
            }
            PaintCmd::DrawExternalTexture(et) => {
                let (x0, y0, x1, y1) = rect_corners(&et.placement.bounds);
                let image_key = external_image_key(et.texture_key);
                external_textures.push(ExternalTextureDraw {
                    texture_key: et.texture_key,
                    content_generation: et.content_generation,
                    image_key,
                    placement: ExternalTexturePlacement::new([x0, y0, x1, y1])
                        .with_opacity(et.opacity),
                    scene_op_boundary: scene.ops.len(),
                });
                scene.ops.push(SceneOp::Image(SceneImage {
                    x0,
                    y0,
                    x1,
                    y1,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: [et.opacity, et.opacity, et.opacity, et.opacity],
                    key: image_key,
                    transform_id: tid,
                    clip_rect: NO_CLIP,
                    clip_corner_radii: SHARP_CLIP,
                    clamp_to_uv: false,
                    nearest: false,
                }));
            }
            PaintCmd::DrawShadow(s) => emit_shadow(&mut scene, s, tid),
            PaintCmd::PushShadow(_) | PaintCmd::PopAllShadows => {
            }
            PaintCmd::HitTest(_) => {
            }
            PaintCmd::PlaceRetainedFragment(fr) => {
                let parent = transform_at(&scene, tid);
                let local = compose_with_origin(
                    &layout_transform_to_scene(&paint_list_api::LayoutTransform::identity()),
                    fr.origin.x,
                    fr.origin.y,
                );
                let composed = Transform {
                    m: mat_mul(&parent.m, &local.m),
                };
                scene.transforms.push(composed);
                let transform_id = (scene.transforms.len() - 1) as u32;
                scene.ops.push(netrender::scene::SceneOp::Fragment(
                    netrender::scene::ScenePlacedFragment {
                        id: fr.id,
                        transform_id,
                    },
                ));
            }
        }
    }

    Ok(TranslatedDisplayList {
        scene,
        external_textures,
        box_shadow_masks: Vec::new(),
    })
}
