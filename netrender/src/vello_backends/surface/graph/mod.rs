// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Renderer-owned image DAGs. A paint isolates its source on the destination
//! backend. Indices name earlier passes, so cycles cannot enter the executor.
use super::{SurfaceBatch, SurfaceError, SurfacePixmap};
use std::sync::Arc;
#[cfg(feature = "vello-cpu")]
mod cpu;
#[cfg(all(feature = "vello-cpu", feature = "vello-hybrid"))]
pub(super) mod gpu;
mod noise;

/// Half-open device pixel bounds.
pub type Bounds = [u32; 4];

#[derive(Debug, Clone, PartialEq)]
pub enum Transfer {
    Identity,
    Table { values: Vec<f32>, discrete: bool },
    Linear(f32, f32),
    Gamma(f32, f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Kernel {
    pub size: [usize; 2],
    pub target: [usize; 2],
    pub weights: Vec<f32>,
    pub divisor: f32,
    pub bias: f32,
    pub edge: usize,
    pub preserve_alpha: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    pub frequency: [f32; 2],
    pub octaves: u32,
    pub seed: i32,
    pub fractal: bool,
    pub stitch: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Light {
    Distant([f32; 2]),
    Point([f32; 3]),
    Spot([f32; 8]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    pub specular: bool,
    pub scale: f32,
    pub constant: f32,
    pub exponent: f32,
    pub color: [f32; 3],
    pub light: Light,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Composite {
    Over,
    In,
    Out,
    Atop,
    Xor,
    Arithmetic([f32; 4]),
    Lighter,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Darken,
    Lighten,
    Overlay,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// All colors unassociated sRGB. Operators read premultiplied pixels,
/// unassociating for color operations and converting at pass boundaries.
#[derive(Debug, Clone)]
pub enum Effect {
    Copy,
    Alpha,
    Flood([f32; 4]),
    Offset([f32; 2]),
    Matrix(Arc<[f32; 20]>),
    Transfer(Arc<[Transfer; 4]>),
    Convolve(Arc<Kernel>),
    Noise(Noise),
    Composite(Composite),
    Blend(Blend),
    Tile,
    Lighting(Lighting),
    Displace {
        scale: [f32; 2],
        channels: [usize; 2],
    },
    Morphology {
        dilate: bool,
        radius: [f32; 2],
    },
    Blur([f32; 2]),
    DropShadow {
        offset: [f32; 2],
        sigma: [f32; 2],
        color: [f32; 4],
    },
}

#[derive(Clone, Debug)]
pub struct FilteredSource {
    pub source: SurfaceBatch,
    pub graph: FilterGraph,
}

#[derive(Clone, Debug)]
pub struct FilterGraph {
    extent: Bounds,
    origin: [i32; 2],
    passes: Vec<Pass>,
}

#[derive(Debug, Clone)]
struct Pass {
    inputs: [usize; 2],
    bounds: Bounds,
    op: Op,
}
#[derive(Clone, Debug)]
enum Op {
    Pixel(Arc<[f32]>),
    Bitmap(Arc<SurfacePixmap>, [f32; 4], Bounds),
}

/// The caller supplies resolved bounds, space and input edges. Index zero is
/// the isolated source; the last appended result is the graph's output.
impl FilterGraph {
    pub fn new(width: u32, height: u32) -> Self {
        Self::at(width, height, [0; 2])
    }
    /// A scratch raster may include pixels outside the destination. Bounds
    /// and geometry use texture coordinates. The device-space origin keeps
    /// procedural effects and light positions stable when padding changes.
    pub fn at(width: u32, height: u32, origin: [i32; 2]) -> Self {
        Self {
            origin,
            extent: [0, 0, width, height],
            passes: vec![],
        }
    }
    pub fn output(&self) -> usize {
        self.passes.len()
    }
    pub fn bounds(&self, id: usize) -> Option<Bounds> {
        if id == 0 {
            Some(self.extent)
        } else {
            self.passes.get(id - 1).map(|p| p.bounds)
        }
    }
    pub fn bitmap(
        &mut self,
        pixels: Arc<SurfacePixmap>,
        rect: [f32; 4],
        clip: Bounds,
    ) -> Option<usize> {
        if !rect.iter().all(|v| v.is_finite()) || rect[2] <= rect[0] || rect[3] <= rect[1] {
            return None;
        }
        self.append([0, 0], clip, Op::Bitmap(pixels, rect, clip))
    }
    fn append(&mut self, inputs: [usize; 2], bounds: Bounds, op: Op) -> Option<usize> {
        if bounds[2] > self.extent[2]
            || bounds[3] > self.extent[3]
            || bounds[0] > bounds[2]
            || bounds[1] > bounds[3]
            || inputs.iter().any(|i| *i > self.output())
        {
            return None;
        }
        self.passes.push(Pass { inputs, bounds, op });
        Some(self.output())
    }
    /// Returns None on invalid geometry, parameters or forward references.
    pub fn push(
        &mut self,
        inputs: [usize; 2],
        bounds: Bounds,
        linear: bool,
        effect: Effect,
    ) -> Option<usize> {
        let saved = self.output();
        let result = self.lower(inputs, bounds, linear, effect);
        if result.is_none() {
            self.passes.truncate(saved);
        }
        result
    }
    fn lower(
        &mut self,
        [a, b]: [usize; 2],
        bounds: Bounds,
        linear: bool,
        effect: Effect,
    ) -> Option<usize> {
        let full = self.extent;
        let origin = self.origin.map(|v| v as f32);
        let bit = |b| if b { 1. } else { 0. };
        let mut pass = |inputs: [usize; 2], clip: Bounds, tag: u8, args: &[f32]| {
            let from = self.bounds(inputs[0])?;
            let mut data = vec![tag as f32, bit(linear)];
            data.extend(clip.map(|n| n as f32));
            data.extend(from.map(|n| n as f32));
            data.extend_from_slice(args);
            if data.iter().any(|x| !x.is_finite()) {
                return None;
            }
            self.append(inputs, clip, Op::Pixel(data.into()))
        };
        let unary = [a, a];
        match effect {
            Effect::Copy => pass(unary, bounds, 0, &[]),
            Effect::Alpha => pass(unary, bounds, 10, &[]),
            Effect::Offset(x) => pass(unary, bounds, 12, &x),
            Effect::Flood(color) => pass([0, 0], bounds, 20, &color),
            Effect::Matrix(m) => pass(unary, bounds, 3, &*m),
            Effect::Transfer(t) => {
                let mut args = vec![];
                for channel in t.iter() {
                    match channel {
                        Transfer::Identity => args.push(0.),
                        Transfer::Linear(m, b) => args.extend([3., *m, *b]),
                        Transfer::Gamma(a, e, b) => args.extend([4., *a, *e, *b]),
                        Transfer::Table { values, discrete } => {
                            args.extend([1. + bit(*discrete), values.len() as f32]);
                            args.extend(values);
                        }
                    }
                }
                pass(unary, bounds, 7, &args)
            }
            Effect::Convolve(k) => {
                let [w, h] = k.size;
                let [x, y] = k.target;
                if w.checked_mul(h)? != k.weights.len()
                    || k.divisor == 0.
                    || x >= w
                    || y >= h
                    || k.edge > 2
                {
                    return None;
                }
                let mut args = vec![
                    w as f32,
                    h as f32,
                    x as f32,
                    y as f32,
                    k.divisor,
                    k.bias,
                    k.edge as f32,
                    bit(k.preserve_alpha),
                ];
                args.extend(&k.weights);
                pass(unary, bounds, 8, &args)
            }
            Effect::Noise(n) => {
                let mut args = n.params(bounds);
                args.extend(origin);
                pass([0, 0], bounds, 9, &args)
            }
            Effect::Composite(c) => {
                use Composite::*;
                let mut args = [0.; 5];
                args[0] = match c {
                    Over => 0.,
                    In => 1.,
                    Out => 2.,
                    Atop => 3.,
                    Xor => 4.,
                    Arithmetic(k) => {
                        args[1..].copy_from_slice(&k);
                        5.
                    }
                    Lighter => 6.,
                };
                pass([a, b], bounds, 13, &args)
            }
            Effect::Blend(mode) => pass([a, b], bounds, 14, &[mode as u8 as f32]),
            Effect::Displace { scale, channels } => {
                if channels.iter().any(|&n| n > 3) {
                    return None;
                }
                pass(
                    [a, b],
                    bounds,
                    17,
                    &[scale[0], scale[1], channels[0] as f32, channels[1] as f32],
                )
            }
            Effect::Tile => pass(unary, bounds, 18, &[]),
            Effect::Lighting(l) => {
                let mut args = vec![bit(l.specular), l.scale, l.constant, l.exponent];
                args.extend(l.color);
                match l.light {
                    Light::Distant(v) => {
                        args.push(0.);
                        args.extend(v);
                    }
                    Light::Point(mut v) => {
                        v[0] -= origin[0];
                        v[1] -= origin[1];
                        args.push(1.);
                        args.extend(v);
                    }
                    Light::Spot(mut v) => {
                        for i in [0, 3] {
                            v[i] -= origin[0];
                            v[i + 1] -= origin[1];
                        }
                        args.push(2.);
                        args.extend(v);
                    }
                }
                pass(unary, bounds, 19, &args)
            }
            Effect::Morphology {
                dilate,
                radius: [x, y],
            } => {
                let h = pass(unary, full, 16, &[bit(dilate), x, 0.])?;
                pass([h, h], bounds, 16, &[bit(dilate), y, 1.])
            }
            Effect::Blur([x, y]) => {
                let h = pass(unary, full, 1, &[x, 0.])?;
                pass([h, h], bounds, 1, &[y, 1.])
            }
            Effect::DropShadow {
                offset: [dx, dy],
                sigma: [x, y],
                color: [r, g, blue, alpha],
            } => {
                let h = pass(unary, full, 1, &[x, 0.])?;
                let v = pass([h, h], full, 1, &[y, 1.])?;
                let s = pass([v, v], bounds, 2, &[dx, dy, r, g, blue, alpha])?;
                pass([a, s], bounds, 13, &[0.; 5])
            }
        }
    }
    // Keep fan-out alive until its last read. Dead producers need neither
    // dispatch nor texture. Scratch can be reused only after the pass.
    fn execute<T>(
        &self,
        source: T,
        mut step: impl FnMut(&Op, &T, &T, Option<T>) -> Result<T, SurfaceError>,
    ) -> Result<T, SurfaceError> {
        let mut last = vec![0; self.output() + 1];
        last[self.output()] = usize::MAX;
        for (i, p) in self.passes.iter().enumerate().rev() {
            if last[i + 1] != 0 {
                for &k in &p.inputs {
                    last[k] = last[k].max(i + 1);
                }
            }
        }
        let mut values = vec![Some(source)];
        let mut pool = vec![];
        for (i, p) in self.passes.iter().enumerate() {
            if last[i + 1] == 0 {
                values.push(None);
                continue;
            }
            let [a, b] = p.inputs;
            let out = step(
                &p.op,
                values[a].as_ref().unwrap(),
                values[b].as_ref().unwrap(),
                pool.pop(),
            )?;
            for &k in &p.inputs {
                if last[k] == i + 1 {
                    pool.extend(values[k].take());
                }
            }
            values.push(Some(out));
        }
        Ok(values.pop().unwrap().unwrap())
    }
}

#[cfg(feature = "vello-cpu")]
impl FilteredSource {
    fn size(&self, depth: u32) -> Result<(u16, u16), SurfaceError> {
        if depth >= 64 {
            return Err(SurfaceError::Unsupported {
                item: 0,
                reason: "invalid filter nesting",
            });
        }
        super::surface_size(self.graph.extent[2], self.graph.extent[3])
    }
}

#[cfg(feature = "vello-cpu")]
impl Op {
    fn bitmap_batch(pixels: &Arc<SurfacePixmap>, r: [f32; 4], bounds: Bounds) -> SurfaceBatch {
        use super::*;
        use vello_sparse_common::kurbo::Shape;
        let [x, y, x1, y1] = r.map(f64::from);
        let mut layer = SurfaceLayer::new(BlendMode::default());
        layer.clips.push(SurfaceClip {
            path: Rect::new(
                bounds[0].into(),
                bounds[1].into(),
                bounds[2].into(),
                bounds[3].into(),
            )
            .to_path(0.1),
            rule: Fill::NonZero,
        });
        SurfaceBatch {
            items: vec![
                SurfaceItem::PushLayer(layer),
                SurfaceItem::Draw(SurfaceDraw {
                    shape: SurfaceShape::Rect(Rect::new(x, y, x1, y1)),
                    transform: Affine::IDENTITY,
                    paint_transform: Affine::translate((x, y))
                        * Affine::scale_non_uniform(
                            (x1 - x) / f64::from(pixels.width()),
                            (y1 - y) / f64::from(pixels.height()),
                        ),
                    paint: SurfacePaint::Image(SurfaceImage {
                        pixels: pixels.clone(),
                        extend_x: Extend::Pad,
                        extend_y: Extend::Pad,
                        quality: ImageQuality::Medium,
                        alpha: 1.,
                    }),
                }),
                SurfaceItem::PopLayer,
            ],
        }
    }
}

#[cfg(all(test, feature = "vello-cpu"))]
mod tests {
    use super::*;
    #[test]
    fn backward_liveness_and_failed_expansion() {
        let mut g = FilterGraph::new(4, 3);
        let full = [0, 0, 4, 3];
        assert!(g
            .push([0; 2], full, false, Effect::Blur([1., f32::NAN]))
            .is_none());
        assert_eq!(g.output(), 0);
        let a = g.push([0; 2], full, false, Effect::Alpha).unwrap();
        g.push([a; 2], full, false, Effect::Blur([4., 4.])).unwrap();
        let b = g.push([a; 2], full, false, Effect::Copy).unwrap();
        g.push([a, b], full, false, Effect::Composite(Composite::In))
            .unwrap();
        let mut edges = vec![];
        let value = g
            .execute(0, |_, a, b, reuse| {
                edges.push((*a, *b, reuse));
                Ok(edges.len())
            })
            .unwrap();
        assert_eq!(value, 3);
        assert_eq!(edges, [(0, 0, None), (1, 1, Some(0)), (1, 2, None)]);
    }
}
