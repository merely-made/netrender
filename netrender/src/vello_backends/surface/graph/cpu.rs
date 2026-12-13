// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Scalar reference for the same packed pass program as the GPU.
use super::{FilteredSource, Op, SurfaceError, SurfacePixmap};
use super::super::{CpuSurface, premultiplied_pixmap};
use std::{array::from_fn, sync::Arc};
#[path = "math.rs"]
mod math;
type Pixel = [f32; 4];

fn saturate(v: f32) -> f32 {
    v.clamp(0., 1.)
}
fn straight(mut c: Pixel) -> Pixel {
    if c[3] > 0. {
        for i in 0..3 {
            c[i] /= c[3];
        }
    }
    c
}
fn premul(mut c: Pixel) -> Pixel {
    c[3] = saturate(c[3]);
    for i in 0..3 {
        c[i] = saturate(c[i]) * c[3];
    }
    c
}
fn convert(c: Pixel, linear: bool) -> Pixel {
    let mut v = straight(c);
    for x in &mut v[..3] {
        *x = if linear {
            if *x <= 0.04045 {
                *x / 12.92
            } else {
                ((*x + 0.055) / 1.055).powf(2.4)
            }
        } else if *x <= 0.0031308 {
            *x * 12.92
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        };
    }
    premul(v)
}

impl FilteredSource {
    pub(in super::super) fn render_cpu(
        &self,
        w: u16,
        h: u16,
        depth: u32,
    ) -> Result<Arc<SurfacePixmap>, SurfaceError> {
        self.check(w, h, depth)?;
        let raster = |batch: &super::SurfaceBatch| {
            let mut target = CpuSurface::new(w.into(), h.into())?;
            if !target.apply_at(batch, depth + 1)?.refused.is_empty() {
                return Err(SurfaceError::Unflattenable);
            }
            Ok(target.pixmap().data_as_u8_slice().to_vec())
        };
        let pixels = self
            .graph
            .execute(raster(&self.source)?, |op, a, b, reuse| {
                let p = match op {
                    Op::Pixel(p) => p,
                    Op::Bitmap(img, r, clip) => return raster(&Op::bitmap_batch(img, *r, *clip)),
                };
                let mut out = reuse.unwrap_or_else(|| vec![0; a.len()]);
                out.fill(0);
                let k = Kernel {
                    p,
                    a,
                    b,
                    w: w.into(),
                    h: h.into(),
                    linear: p[1] > 0.,
                };
                for y in p[3] as i32..p[5] as i32 {
                    for x in p[2] as i32..p[4] as i32 {
                        let i = (y * k.w + x) as usize * 4;
                        let mut c = k.eval(x, y);
                        c[3] = saturate(c[3]);
                        for j in 0..3 {
                            c[j] = c[j].max(0.).min(c[3]);
                        }
                        if k.linear {
                            c = convert(c, false);
                        }
                        for j in 0..4 {
                            out[i + j] = (255. * c[j]).round() as u8;
                        }
                    }
                }
                Ok(out)
            })?;
        Ok(Arc::new(premultiplied_pixmap(pixels, w, h)?))
    }
}

struct Kernel<'a> {
    p: &'a [f32],
    a: &'a [u8],
    b: &'a [u8],
    w: i32,
    h: i32,
    linear: bool,
}
impl Kernel<'_> {
    fn read(&self, data: &[u8], x: i32, y: i32) -> Pixel {
        if x < 0 || x >= self.w || y < 0 || y >= self.h {
            return [0.; 4];
        }
        let i = (y * self.w + x) as usize * 4;
        let c = from_fn(|j| data[i + j] as f32 / 255.);
        if self.linear {
            convert(c, true)
        } else {
            c
        }
    }
    fn sample(&self, x: f32, y: f32) -> Pixel {
        if x < -1. || x >= self.w as f32 || y < -1. || y >= self.h as f32 {
            return [0.; 4];
        }
        let (i, j) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - i as f32, y - j as f32);
        let [a, b, c, d] =
            [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].map(|(x, y)| self.read(self.a, x, y));
        from_fn(|t| {
            (1. - fy) * (a[t] * (1. - fx) + b[t] * fx) + fy * (c[t] * (1. - fx) + d[t] * fx)
        })
    }
    fn ink(&self, c: Pixel) -> Pixel {
        if self.linear {
            convert(premul(c), true)
        } else {
            premul(c)
        }
    }
    fn eval(&self, x: i32, y: i32) -> Pixel {
        let a = self.read(self.a, x, y);
        let b = self.read(self.b, x, y);
        let p = &self.p[10..];
        let (u, v) = (x as f32, y as f32);
        match self.p[0] as u8 {
            0 => a,
            1 => {
                let s = p[0];
                if s <= 0. {
                    return a;
                }
                let n = ((s * 3.).ceil() as i32).min(3 * self.w.max(self.h));
                let mut total = 0.;
                let mut sum = [0.; 4];
                for i in -n..=n {
                    let weight = (-0.5 * (i as f32 / s).powi(2)).exp();
                    let t = if p[1] == 0. {
                        self.read(self.a, x + i, y)
                    } else {
                        self.read(self.a, x, y + i)
                    };
                    total += weight;
                    for j in 0..4 {
                        sum[j] += weight * t[j];
                    }
                }
                sum.map(|v| v / total)
            }
            2 => self.ink([p[2], p[3], p[4], p[5] * self.sample(u - p[0], v - p[1])[3]]),
            3 => {
                let t = straight(a);
                premul(from_fn(|i| {
                    (0..4).fold(p[5 * i + 4], |s, j| s + p[5 * i + j] * t[j])
                }))
            }
            7 => math::transfer(p, a),
            8 => self.convolve(x, y, p),
            9 => math::noise(p, u + 0.5, v + 0.5),
            10 => [0., 0., 0., a[3]],
            12 => self.sample(u - p[0], v - p[1]),
            13 => from_fn(|i| match p[0] as u8 {
                0 => a[i] + b[i] * (1. - a[3]),
                1 => a[i] * b[3],
                2 => a[i] * (1. - b[3]),
                3 => a[i] * b[3] + b[i] * (1. - a[3]),
                4 => a[i] * (1. - b[3]) + b[i] * (1. - a[3]),
                5 => p[1] * a[i] * b[i] + p[2] * a[i] + p[3] * b[i] + p[4],
                _ => a[i] + b[i],
            }),
            14 => math::blend(p[0] as u8, a, b),
            16 => {
                let n = (p[1] as i32).clamp(0, self.w.max(self.h));
                let mut c = a;
                for i in -n..=n {
                    let s = if p[2] == 0. {
                        self.read(self.a, x + i, y)
                    } else {
                        self.read(self.a, x, y + i)
                    };
                    for j in 0..4 {
                        c[j] = if p[0] > 0. {
                            c[j].max(s[j])
                        } else {
                            c[j].min(s[j])
                        };
                    }
                }
                c
            }
            17 => {
                let c = straight(b);
                self.sample(
                    u + p[0] * (c[p[2] as usize] - 0.5),
                    v + p[1] * (c[p[3] as usize] - 0.5),
                )
            }
            18 => {
                let coord = |x: i32, k: usize| {
                    let lo = self.p[k] as i32;
                    lo + (x - lo).rem_euclid((self.p[k + 2] as i32 - lo).max(1))
                };
                self.read(self.a, coord(x, 6), coord(y, 7))
            }
            19 => self.lighting(p, x, y),
            20 => self.ink([p[0], p[1], p[2], p[3]]),
            _ => unreachable!(),
        }
    }
    fn convolve(&self, x: i32, y: i32, p: &[f32]) -> Pixel {
        let coord = |x: i32, k: usize| {
            let lo = self.p[k] as i32;
            let hi = self.p[k + 2] as i32;
            if hi <= lo {
                return -1;
            }
            match p[6] as u8 {
                0 => x.clamp(lo, hi - 1),
                1 => lo + (x - lo).rem_euclid(hi - lo),
                _ => x,
            }
        };
        let mut sum = [0.; 4];
        let keep = p[7] != 0.;
        for (i, &v) in p[8..].iter().rev().enumerate() {
            let dx = i as i32 % p[0] as i32 - p[2] as i32;
            let dy = i as i32 / p[0] as i32 - p[3] as i32;
            let c = self.read(self.a, coord(x + dx, 6), coord(y + dy, 7));
            let c = if keep { straight(c) } else { c };
            for j in 0..4 {
                sum[j] += v * c[j];
            }
        }
        let mut val = sum.map(|s| s / p[4]);
        if keep {
            val = val.map(|s| s + p[5]);
            val[3] = self.read(self.a, x, y)[3];
            premul(val)
        } else {
            val[3] = saturate(val[3] + p[5]);
            for i in 0..3 {
                val[i] += p[5] * val[3];
            }
            val
        }
    }

    fn lighting(&self, p: &[f32], x: i32, y: i32) -> Pixel {
        let height = |x, y| self.read(self.a, x, y)[3] * p[1];
        let grad = |i: i32, j: i32, k: usize, l: usize, swap: bool| {
            let lo = self.p[k] as i32;
            let hi = self.p[k + 2] as i32 - 1;
            if i < lo || i > hi || j < self.p[l] as i32 || j >= self.p[l + 2] as i32 {
                return 0.;
            }
            let mut sum = 0.;
            let mut weight = 0.;
            let at = |i, j| if swap { height(j, i) } else { height(i, j) };
            for d in -1..=1 {
                if j + d < self.p[l] as i32 || j + d >= self.p[l + 2] as i32 {
                    continue;
                }
                let w = if d == 0 { 2. } else { 1. };
                sum += w * (at((i + 1).min(hi), j + d) - at((i - 1).max(lo), j + d));
                weight += w;
            }
            if weight == 0. {
                0.
            } else {
                sum / weight * if i <= lo || i >= hi { 2. } else { 1. }
            }
        };
        let normal = [-grad(x, y, 6, 7, false), -grad(y, x, 7, 6, true), 1.];
        let pos = [x as f32 + 0.5, y as f32 + 0.5, height(x, y)];
        math::light(p, normal, pos, self.ink([p[4], p[5], p[6], 1.]))
    }
}
