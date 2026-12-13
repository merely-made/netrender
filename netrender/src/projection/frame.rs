// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Split only a non-affine frame. Runs retain their original operation
//! index for image admission, glyph plans, and ordering inside parent layers.
use crate::scene::*;
use crate::tile_cache::{world_aabb_glyph_run, world_aabb_shape};
use std::ops::Range;

type Bounds = [f32; 4];

pub(crate) struct Frame {
    pub local: Scene,
    pub runs: Vec<Run>,
}

pub(crate) struct Run {
    pub range: Range<usize>,
    pub size: [u32; 2],
    pub output: Option<Surface>,
}

pub(crate) struct Surface {
    pub image: SceneOp,
    pub inverse: Transform,
    pub size: [u32; 2],
}

fn expand([x, y, r, b]: Bounds, d: f32) -> Bounds {
    [x - d, y - d, r + d, b + d]
}

fn bounds(op: &SceneOp, local: &Scene) -> Option<Bounds> {
    Some(match op {
        SceneOp::Rect(v) => [v.x0, v.y0, v.x1, v.y1],
        SceneOp::Image(v) => [v.x0, v.y0, v.x1, v.y1],
        SceneOp::Gradient(v) => [v.x0, v.y0, v.x1, v.y1],
        SceneOp::Stroke(v) => expand([v.x0, v.y0, v.x1, v.y1], v.stroke_width * 0.5),
        SceneOp::Pattern(v) => v.extent,
        SceneOp::Shape(v) => world_aabb_shape(v, local)?,
        SceneOp::BoxShadow(v) => v.clip.local_aabb()?,
        SceneOp::GlyphRun(v) => {
            let mut rect = world_aabb_glyph_run(v, local)?;
            if !rect.iter().all(|p| p.is_finite()) {
                // Color fonts and bitmap strikes have no outline bounds.
                rect = v
                    .glyphs
                    .iter()
                    .map(|g| expand([g.x, g.y, g.x, g.y], v.font_size * 2.0))
                    .reduce(union)?;
            }
            rect
        }
        SceneOp::Fragment(_) => [
            0.,
            0.,
            local.viewport_width as f32,
            local.viewport_height as f32,
        ],
        SceneOp::PushLayer(_) | SceneOp::PopLayer => return None,
    })
}

fn union(a: Bounds, b: Bounds) -> Bounds {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn take_clip(op: &mut SceneOp) -> (Bounds, Bounds) {
    let (rect, radii) = match op {
        SceneOp::Rect(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        SceneOp::Image(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        SceneOp::Gradient(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        SceneOp::Stroke(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        SceneOp::Pattern(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        SceneOp::Shape(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        SceneOp::GlyphRun(v) => (&mut v.clip_rect, &mut v.clip_corner_radii),
        _ => return (NO_CLIP, SHARP_CLIP),
    };
    (
        std::mem::replace(rect, NO_CLIP),
        std::mem::replace(radii, SHARP_CLIP),
    )
}

impl Frame {
    pub(crate) fn prepare(
        scene: &Scene,
        dim: u32,
        pixels: usize,
    ) -> Result<Option<Self>, &'static str> {
        if !scene
            .transforms
            .iter()
            .any(|t| t.plane().needs_projection())
        {
            return Ok(None);
        }
        if scene
            .transforms
            .iter()
            .any(|t| t.m.iter().any(|x| !x.is_finite()))
        {
            return Err("nonfinite projective transform");
        }
        if dim == 0 || pixels == 0 {
            return Err("empty projection budget");
        }
        let mut local = scene.clone();
        for t in &mut local.transforms {
            if t.plane().needs_projection() {
                *t = Transform::IDENTITY;
            }
        }
        let viewport = [
            0.,
            0.,
            scene.viewport_width as f32,
            scene.viewport_height as f32,
        ];
        let mut groups: Vec<(Range<usize>, u32, (Bounds, Bounds))> = Vec::new();
        for (i, op) in local.ops.iter_mut().enumerate() {
            let Some(id) = op_transform_id_mut(op).copied() else {
                continue;
            };
            let t = scene
                .transforms
                .get(id as usize)
                .ok_or("missing transform")?;
            if !t.plane().needs_projection() {
                continue;
            }
            if let SceneOp::PushLayer(layer) = op {
                layer.clip = super::clip::project(&layer.clip, t, viewport);
                layer.transform_id = 0;
                continue;
            }
            let clip = take_clip(op);
            if (clip.0 != NO_CLIP
                && (!clip.0.iter().all(|v| v.is_finite())
                    || clip.0[0] > clip.0[2]
                    || clip.0[1] > clip.0[3]))
                || !clip.1.iter().all(|v| v.is_finite() && *v >= 0.)
            {
                return Err("invalid projective clip");
            }
            if let Some((r, tid, c)) = groups.last_mut() {
                if *tid == id && r.end == i && *c == clip {
                    r.end += 1;
                    continue;
                }
            }
            groups.push((i..i + 1, id, clip));
        }
        let mut runs = Vec::with_capacity(groups.len());
        for (range, id, clip) in groups {
            let transform = scene.transforms[id as usize];
            let rect = local.ops[range.clone()]
                .iter()
                .filter_map(|op| bounds(op, &local))
                .reduce(union);
            let mut run = Run {
                range,
                size: [1, 1],
                output: None,
            };
            if let Some((offset, out)) =
                rect.and_then(|rect| Surface::plan(transform, rect, viewport, clip, dim, pixels))
            {
                run.size = offset.1;
                run.output = Some(out);
                let translation = local.push_transform(offset.0);
                for op in &mut local.ops[run.range.clone()] {
                    *op_transform_id_mut(op).unwrap() = translation;
                }
            }
            runs.push(run);
        }
        Ok(Some(Self { local, runs }))
    }

    pub fn outer_ops(&self) -> impl Iterator<Item = (usize, &SceneOp)> {
        let mut runs = self.runs.iter().peekable();
        self.local
            .ops
            .iter()
            .enumerate()
            .filter_map(move |(i, op)| {
                while runs.peek().is_some_and(|r| i >= r.range.end) {
                    runs.next();
                }
                if let Some(r) = runs.peek().filter(|r| r.range.contains(&i)) {
                    if r.range.start != i {
                        return None;
                    }
                    return r.output.as_ref().map(|out| (i, &out.image));
                }
                Some((i, op))
            })
    }
}

impl Surface {
    fn plan(
        t: Transform,
        rect: Bounds,
        viewport: Bounds,
        (clip_rect, clip_corner_radii): (Bounds, Bounds),
        dim: u32,
        pixels: usize,
    ) -> Option<((Transform, [u32; 2]), Self)> {
        let inverse = Transform {
            m: t.plane().plane_inverse()?.m,
        };
        let view = [
            clip_rect[0].max(0.),
            clip_rect[1].max(0.),
            clip_rect[2].min(viewport[2]),
            clip_rect[3].min(viewport[3]),
        ];
        let [x, y, r, b] = t.projected_bounds(rect, view)?;
        let [x0, y0, x1, y1] = [x.floor(), y.floor(), r.ceil(), b.ceil()];
        // Do not allocate a million-pixel texture for a tall scroll frame.
        // Bound the visible portion in source space before adding filter taps.
        let [l, top, right, bottom] = expand(inverse.projected_bounds(view, rect)?, 1.);
        let (l, top) = (l.floor(), top.floor());
        let (w, h) = (right.ceil() - l, bottom.ceil() - top);
        let scale = 1f32
            .min(dim as f32 / w)
            .min(dim as f32 / h)
            .min((pixels as f32 / (w * h)).sqrt());
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let size = [w, h].map(|v| ((v * scale).ceil() as u32).clamp(1, dim));
        let local = Transform::translate_2d(-l, -top).then(&Transform::scale_2d(scale, scale));
        let image = SceneOp::Image(SceneImage {
            x0,
            y0,
            x1,
            y1,
            uv: [0., 0., 1., 1.],
            color: [1.; 4],
            key: 0,
            transform_id: 0,
            clip_rect,
            clip_corner_radii,
            clamp_to_uv: false,
            nearest: true,
        });
        let inverse = Transform::translate_2d(x0, y0).then(&inverse).then(&local);
        Some((
            (local, size),
            Self {
                image,
                inverse,
                size: [(x1 - x0) as u32, (y1 - y0) as u32],
            },
        ))
    }
}
