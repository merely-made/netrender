use std::hash::{BuildHasher as _, Hasher};

use crate::scene::{
    PathOp, SceneGlyphRun, SceneGradient, SceneImage, ScenePattern, SceneRect, SceneShape,
    SceneStroke,
};

#[cfg(test)]
use crate::scene::{Scene, SceneOp};
#[cfg(test)]
use super::{
    aabb_intersects, world_aabb, world_aabb_glyph_run, world_aabb_gradient, world_aabb_image,
    world_aabb_rect, world_aabb_shape, world_aabb_stroke,
};

/// Compares one frame's drawing with the last one's. It never leaves this process.
pub(crate) type SceneHasher = foldhash::quality::FoldHasher<'static>;

pub(crate) fn scene_hasher() -> SceneHasher {
    foldhash::quality::FixedState::default().build_hasher()
}

#[cfg(test)]
pub(super) fn hash_tile_deps_reference(scene: &Scene, tile_rect: [f32; 4]) -> u64 {
    let mut hasher = scene_hasher();

    hasher.write_u32(scene.root_alpha.to_bits());
    hasher.write_u8(scene.root_blend_mode as u8);

    for op in &scene.ops {
        match op {
            SceneOp::Rect(rect) => {
                let aabb = world_aabb_rect(rect, scene);
                if aabb_intersects(aabb, tile_rect) {
                    hash_aabb(&mut hasher, aabb);
                    hash_rect(&mut hasher, rect);
                }
            }
            SceneOp::Image(image) => {
                let aabb = world_aabb_image(image, scene);
                if aabb_intersects(aabb, tile_rect) {
                    hash_aabb(&mut hasher, aabb);
                    hash_image(&mut hasher, image);
                }
            }
            SceneOp::Pattern(pattern) => {
                let aabb = world_aabb(pattern.extent, pattern.transform_id, scene);
                if aabb_intersects(aabb, tile_rect) {
                    hash_aabb(&mut hasher, aabb);
                    hash_pattern(&mut hasher, pattern);
                }
            }
            SceneOp::Gradient(grad) => {
                let aabb = world_aabb_gradient(grad, scene);
                if aabb_intersects(aabb, tile_rect) {
                    hash_aabb(&mut hasher, aabb);
                    hash_gradient(&mut hasher, grad);
                }
            }
            SceneOp::Stroke(stroke) => {
                let aabb = world_aabb_stroke(stroke, scene);
                if aabb_intersects(aabb, tile_rect) {
                    hash_aabb(&mut hasher, aabb);
                    hash_stroke(&mut hasher, stroke);
                }
            }
            SceneOp::BoxShadow(shadow) => {
                if let Some(bounds) = shadow.clip.local_aabb() {
                    let aabb = world_aabb(bounds, shadow.transform_id, scene);
                    if aabb_intersects(aabb, tile_rect) {
                        hash_aabb(&mut hasher, aabb);
                        hash_box_shadow(&mut hasher, shadow);
                        for value in scene.transforms[shadow.transform_id as usize].m {
                            hasher.write_u32(value.to_bits());
                        }
                    }
                }
            }
            SceneOp::Shape(shape) => {
                if let Some(aabb) = world_aabb_shape(shape, scene) {
                    if aabb_intersects(aabb, tile_rect) {
                        hash_aabb(&mut hasher, aabb);
                        hash_shape(&mut hasher, shape);
                    }
                }
            }
            SceneOp::GlyphRun(run) => {
                if let Some(aabb) = world_aabb_glyph_run(run, scene) {
                    if aabb_intersects(aabb, tile_rect) {
                        hash_aabb(&mut hasher, aabb);
                        hash_glyph_run(&mut hasher, run);
                    }
                }
            }
            SceneOp::PushLayer(layer) => hash_push_layer(&mut hasher, layer),
            SceneOp::PopLayer => hasher.write_u8(0xFF),
            SceneOp::Fragment(f) => {
                hasher.write_u64(f.id);
                hasher.write_u32(f.transform_id);
                for v in scene.transforms[f.transform_id as usize].m {
                    hasher.write_u32(v.to_bits());
                }
            }
        }
    }

    hasher.finish()
}

pub(super) fn hash_aabb(h: &mut SceneHasher, aabb: [f32; 4]) {
    for v in aabb {
        h.write_u32(v.to_bits());
    }
}

pub(super) fn hash_rect(h: &mut SceneHasher, r: &SceneRect) {
    h.write_u32(r.x0.to_bits());
    h.write_u32(r.y0.to_bits());
    h.write_u32(r.x1.to_bits());
    h.write_u32(r.y1.to_bits());
    for c in r.color {
        h.write_u32(c.to_bits());
    }
    h.write_u32(r.transform_id);
    for c in r.clip_rect {
        h.write_u32(c.to_bits());
    }
    for c in r.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
}

pub(super) fn hash_image(h: &mut SceneHasher, i: &SceneImage) {
    h.write_u32(i.x0.to_bits());
    h.write_u32(i.y0.to_bits());
    h.write_u32(i.x1.to_bits());
    h.write_u32(i.y1.to_bits());
    for c in i.uv {
        h.write_u32(c.to_bits());
    }
    for c in i.color {
        h.write_u32(c.to_bits());
    }
    h.write_u64(i.key);
    h.write_u32(i.transform_id);
    for c in i.clip_rect {
        h.write_u32(c.to_bits());
    }
    for c in i.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
    h.write_u8(i.clamp_to_uv as u8);
    h.write_u8(i.nearest as u8);
}

pub(super) fn hash_glyph_run(h: &mut SceneHasher, r: &SceneGlyphRun) {
    h.write_u32(r.font_id);
    h.write_u32(r.font_size.to_bits());
    h.write_usize(r.glyphs.len());
    for g in &r.glyphs {
        h.write_u32(g.id);
        h.write_u32(g.x.to_bits());
        h.write_u32(g.y.to_bits());
    }
    for c in r.color {
        h.write_u32(c.to_bits());
    }
    h.write_u32(r.transform_id);
    for c in r.clip_rect {
        h.write_u32(c.to_bits());
    }

    for c in r.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
    h.write_usize(r.font_axis_values.len());
    for (tag, value) in &r.font_axis_values {
        h.write(tag);
        h.write_u32(value.to_bits());
    }
}

pub(super) fn hash_pattern(h: &mut SceneHasher, p: &ScenePattern) {
    h.write_u64(p.tile);
    for c in p.extent {
        h.write_u32(c.to_bits());
    }
    for s in p.scale {
        h.write_u32(s.to_bits());
    }
    h.write_u32(p.transform_id);
    for c in p.clip_rect {
        h.write_u32(c.to_bits());
    }
    for c in p.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
    h.write_u8(p.nearest as u8);
}

pub(super) fn hash_box_shadow(h: &mut SceneHasher, shadow: &crate::scene::SceneBoxShadow) {
    hash_path(h, &shadow.clip);
    hash_aabb(h, shadow.blur_rect);
    for value in shadow.color {
        h.write_u32(value.to_bits());
    }
    h.write_u32(shadow.radius.to_bits());
    h.write_u32(shadow.std_dev.to_bits());
    h.write_u8(u8::from(shadow.invert));
    h.write_u32(shadow.transform_id);
}

fn hash_path(h: &mut SceneHasher, path: &crate::scene::ScenePath) {
    h.write_usize(path.ops.len());
    for op in &path.ops {
        match *op {
            PathOp::MoveTo(x, y) => {
                h.write_u8(0);
                h.write_u32(x.to_bits());
                h.write_u32(y.to_bits());
            }
            PathOp::LineTo(x, y) => {
                h.write_u8(1);
                h.write_u32(x.to_bits());
                h.write_u32(y.to_bits());
            }
            PathOp::QuadTo(cx, cy, x, y) => {
                h.write_u8(2);
                h.write_u32(cx.to_bits());
                h.write_u32(cy.to_bits());
                h.write_u32(x.to_bits());
                h.write_u32(y.to_bits());
            }
            PathOp::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                h.write_u8(3);
                h.write_u32(c1x.to_bits());
                h.write_u32(c1y.to_bits());
                h.write_u32(c2x.to_bits());
                h.write_u32(c2y.to_bits());
                h.write_u32(x.to_bits());
                h.write_u32(y.to_bits());
            }
            PathOp::Close => h.write_u8(4),
        }
    }
}

pub(super) fn hash_shape(h: &mut SceneHasher, s: &SceneShape) {
    hash_path(h, &s.path);
    if let Some(c) = s.fill_color {
        h.write_u8(1);
        for v in c {
            h.write_u32(v.to_bits());
        }
    } else {
        h.write_u8(0);
    }
    if let Some(stroke) = &s.stroke {
        h.write_u8(1);
        for v in stroke.color {
            h.write_u32(v.to_bits());
        }
        h.write_u32(stroke.width.to_bits());
        h.write_u8(stroke.cap as u8);
        h.write_u8(stroke.join as u8);
        h.write_usize(stroke.dash_pattern.len());
        for v in &stroke.dash_pattern {
            h.write_u32(v.to_bits());
        }
        h.write_u32(stroke.dash_offset.to_bits());
    } else {
        h.write_u8(0);
    }
    h.write_u32(s.transform_id);
    for c in s.clip_rect {
        h.write_u32(c.to_bits());
    }
    for c in s.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
}

pub(super) fn hash_stroke(h: &mut SceneHasher, s: &SceneStroke) {
    h.write_u32(s.x0.to_bits());
    h.write_u32(s.y0.to_bits());
    h.write_u32(s.x1.to_bits());
    h.write_u32(s.y1.to_bits());
    for c in s.color {
        h.write_u32(c.to_bits());
    }
    h.write_u32(s.stroke_width.to_bits());
    for c in s.stroke_corner_radii {
        h.write_u32(c.to_bits());
    }
    h.write_u32(s.transform_id);
    for c in s.clip_rect {
        h.write_u32(c.to_bits());
    }
    for c in s.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
    h.write_u8(s.cap as u8);
    h.write_u8(s.join as u8);
    h.write_usize(s.dash_pattern.len());
    for v in &s.dash_pattern {
        h.write_u32(v.to_bits());
    }
    h.write_u32(s.dash_offset.to_bits());
}

pub(super) fn hash_gradient(h: &mut SceneHasher, g: &SceneGradient) {
    h.write_u32(g.x0.to_bits());
    h.write_u32(g.y0.to_bits());
    h.write_u32(g.x1.to_bits());
    h.write_u32(g.y1.to_bits());
    h.write_u32(g.kind.as_u32());
    for f in g.params {
        h.write_u32(f.to_bits());
    }
    h.write_usize(g.stops.len());
    for stop in &g.stops {
        h.write_u32(stop.offset.to_bits());
        for c in stop.color {
            h.write_u32(c.to_bits());
        }
    }
    h.write_u32(g.transform_id);
    for c in g.clip_rect {
        h.write_u32(c.to_bits());
    }
    for c in g.clip_corner_radii {
        h.write_u32(c.to_bits());
    }
}

fn hash_scene_filter(h: &mut SceneHasher, f: crate::scene::SceneFilter) {
    use crate::scene::SceneFilter as F;
    let (tag, v) = match f {
        F::Blur(v) => (0u8, v),
        F::Brightness(v) => (1, v),
        F::Contrast(v) => (2, v),
        F::Grayscale(v) => (3, v),
        F::HueRotate(v) => (4, v),
        F::Invert(v) => (5, v),
        F::Saturate(v) => (6, v),
        F::Sepia(v) => (7, v),
        F::BackdropBlurMirrored(v) => (8, v),
    };
    h.write_u8(tag);
    h.write_u32(v.to_bits());
}

pub(super) fn hash_push_layer(h: &mut SceneHasher, layer: &crate::scene::SceneLayer) {
    use crate::scene::SceneClip;
    h.write_u32(layer.alpha.to_bits());
    h.write_u8(layer.blend_mode as u8);
    h.write_u8(layer.compose as u8);
    h.write_u32(layer.transform_id);
    match layer.backdrop_filter {
        None => h.write_u8(0),
        Some(f) => {
            h.write_u8(1);
            hash_scene_filter(h, f);
        }
    }
    h.write_usize(layer.filters.len());
    for f in &layer.filters {
        hash_scene_filter(h, *f);
    }
    match &layer.clip {
        SceneClip::None => h.write_u8(0),
        SceneClip::Rect { rect, radii } => {
            h.write_u8(1);
            for f in rect {
                h.write_u32(f.to_bits());
            }
            for f in radii {
                h.write_u32(f.to_bits());
            }
        }
        SceneClip::Path(path) => {
            h.write_u8(2);
            h.write_usize(path.ops.len());
            for op in &path.ops {
                match *op {
                    crate::scene::PathOp::MoveTo(x, y) => {
                        h.write_u8(b'M');
                        h.write_u32(x.to_bits());
                        h.write_u32(y.to_bits());
                    }
                    crate::scene::PathOp::LineTo(x, y) => {
                        h.write_u8(b'L');
                        h.write_u32(x.to_bits());
                        h.write_u32(y.to_bits());
                    }
                    crate::scene::PathOp::QuadTo(cx, cy, x, y) => {
                        h.write_u8(b'Q');
                        h.write_u32(cx.to_bits());
                        h.write_u32(cy.to_bits());
                        h.write_u32(x.to_bits());
                        h.write_u32(y.to_bits());
                    }
                    crate::scene::PathOp::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                        h.write_u8(b'C');
                        h.write_u32(c1x.to_bits());
                        h.write_u32(c1y.to_bits());
                        h.write_u32(c2x.to_bits());
                        h.write_u32(c2y.to_bits());
                        h.write_u32(x.to_bits());
                        h.write_u32(y.to_bits());
                    }
                    crate::scene::PathOp::Close => h.write_u8(b'Z'),
                }
            }
        }
    }
}
