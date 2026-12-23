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
    let mut box_shadow_masks: Vec<BoxShadowMaskRequest> = Vec::new();
    let mask_dim = viewport_w.max(viewport_h).max(1);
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
                } else if let Some(&font_id) = font_map.get(&t.font_instance) {
                    let glyphs: Vec<NrGlyph> = t
                        .glyphs
                        .iter()
                        .map(|g| NrGlyph {
                            id: g.index,
                            x: g.point.x,
                            y: g.point.y,
                        })
                        .collect();
                    scene.push_glyph_run_full(
                        font_id,
                        t.font_size,
                        glyphs,
                        color_to_array(&t.color),
                        tid,
                        NO_CLIP,
                        [0.0; 4],
                    );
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
            PaintCmd::DrawShadow(s) => {
                if s.blur_radius > 0.0 && mode != TranslationMode::Portable {
                    emit_analytic_shadow(&mut scene, s, tid);
                    continue;
                }
                if matches!(s.clip_mode, ple::BoxShadowClipMode::Inset) {
                    let b = &s.box_bounds;
                    let (bx0, by0, bx1, by1) = (b.min.x, b.min.y, b.max.x, b.max.y);
                    let hx0 = bx0 + s.offset.x + s.spread_radius;
                    let hy0 = by0 + s.offset.y + s.spread_radius;
                    let hx1 = bx1 + s.offset.x - s.spread_radius;
                    let hy1 = by1 + s.offset.y - s.spread_radius;
                    if s.blur_radius <= 0.0 {
                        let col = color_to_array(&s.color);
                        let hcx0 = hx0.max(bx0);
                        let hcy0 = hy0.max(by0);
                        let hcx1 = hx1.min(bx1);
                        let hcy1 = hy1.min(by1);
                        let mut strip = |x0: f32, y0: f32, x1: f32, y1: f32| {
                            if x1 > x0 && y1 > y0 {
                                scene.push_rect_transformed(x0, y0, x1, y1, col, tid);
                            }
                        };
                        if hcx1 <= hcx0 || hcy1 <= hcy0 {
                            strip(bx0, by0, bx1, by1);
                        } else {
                            strip(bx0, by0, bx1, hcy0);
                            strip(bx0, hcy1, bx1, by1);
                            strip(bx0, hcy0, hcx0, hcy1);
                            strip(hcx1, hcy0, bx1, hcy1);
                        }
                    } else {
                        let m = transform_at(&scene, tid).m;
                        let (bax0, bay0) = apply_transform_2d(&m, bx0, by0);
                        let (bax1, bay1) = apply_transform_2d(&m, bx1, by1);
                        let (box_x0, box_x1) = (bax0.min(bax1), bax0.max(bax1));
                        let (box_y0, box_y1) = (bay0.min(bay1), bay0.max(bay1));
                        let (hax0, hay0) = apply_transform_2d(&m, hx0, hy0);
                        let (hax1, hay1) = apply_transform_2d(&m, hx1, hy1);
                        let (hole_x0, hole_x1) = (hax0.min(hax1), hax0.max(hax1));
                        let (hole_y0, hole_y1) = (hay0.min(hay1), hay0.max(hay1));

                        let key = BOX_SHADOW_MASK_KEY_BASE + box_shadow_masks.len() as u64;
                        box_shadow_masks.push(BoxShadowMaskRequest {
                            key,
                            dim: mask_dim,
                            bounds: [hole_x0, hole_y0, hole_x1, hole_y1],
                            corner_radius: 0.0,
                            blur_radius_px: s.blur_radius,
                            invert: true,
                        });

                        let dim_f = mask_dim as f32;
                        scene.push_image_full(
                            box_x0,
                            box_y0,
                            box_x1,
                            box_y1,
                            [
                                box_x0 / dim_f,
                                box_y0 / dim_f,
                                box_x1 / dim_f,
                                box_y1 / dim_f,
                            ],
                            color_to_array(&s.color),
                            key,
                            0,
                            [box_x0, box_y0, box_x1, box_y1],
                        );
                    }
                } else {
                    let b = &s.box_bounds;
                    let lx0 = b.min.x + s.offset.x - s.spread_radius;
                    let ly0 = b.min.y + s.offset.y - s.spread_radius;
                    let lx1 = b.max.x + s.offset.x + s.spread_radius;
                    let ly1 = b.max.y + s.offset.y + s.spread_radius;

                    if s.blur_radius <= 0.0 {
                        scene.push_rect_transformed(
                            lx0,
                            ly0,
                            lx1,
                            ly1,
                            color_to_array(&s.color),
                            tid,
                        );
                    } else {
                        let m = transform_at(&scene, tid).m;
                        let (ax0, ay0) = apply_transform_2d(&m, lx0, ly0);
                        let (ax1, ay1) = apply_transform_2d(&m, lx1, ly1);
                        let (sx0, sx1) = (ax0.min(ax1), ax0.max(ax1));
                        let (sy0, sy1) = (ay0.min(ay1), ay0.max(ay1));

                        let key = BOX_SHADOW_MASK_KEY_BASE + box_shadow_masks.len() as u64;
                        box_shadow_masks.push(BoxShadowMaskRequest {
                            key,
                            dim: mask_dim,
                            bounds: [sx0, sy0, sx1, sy1],
                            corner_radius: 0.0,
                            blur_radius_px: s.blur_radius,
                            invert: false,
                        });

                        let margin = s.blur_radius;
                        let tx0 = sx0 - margin;
                        let ty0 = sy0 - margin;
                        let tx1 = sx1 + margin;
                        let ty1 = sy1 + margin;
                        let dim_f = mask_dim as f32;
                        scene.push_image_full(
                            tx0,
                            ty0,
                            tx1,
                            ty1,
                            [tx0 / dim_f, ty0 / dim_f, tx1 / dim_f, ty1 / dim_f],
                            color_to_array(&s.color),
                            key,
                            0,
                            NO_CLIP,
                        );
                    }
                }
            }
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
        box_shadow_masks,
    })
}
