// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

use super::{Pixel, straight, premul, saturate, from_fn};

pub(super) fn transfer(mut p: &[f32], a: Pixel) -> Pixel {
    premul(straight(a).map(|x| {
        let (y, n) = match p[0] as u8 {
            0 => (x, 1),
            3 => (p[1] * x + p[2], 3),
            4 => (p[1] * x.powf(p[2]) + p[3], 4),
            mode => {
                let n = p[1] as usize;
                let table = &p[2..2 + n];
                let y = if n == 0 {
                    x
                } else if mode == 2 {
                    table[((x * n as f32) as usize).min(n - 1)]
                } else {
                    let at = x * (n - 1) as f32;
                    let i = (at as usize).min(n - 1);
                    table[i] + (table[(i + 1).min(n - 1)] - table[i]) * (at - i as f32)
                };
                (y, 2 + n)
            }
        };
        p = &p[n..];
        y
    }))
}
pub(super) fn noise(p: &[f32], x: f32, y: f32) -> Pixel {
    let mut q = [(x + p[2310]) * p[0], (y + p[2311]) * p[1]];
    let mut period = [p[4], p[5]];
    let mut sum = [0.; 4];
    let mut weight = 1.;
    for _ in 0..p[2] as usize {
        let index = |d: usize, i: usize| {
            let mut v = q[d].floor() + i as f32;
            if period[d] > 0. {
                v = v.rem_euclid(period[d]);
            }
            v.rem_euclid(256.) as usize & 255
        };
        let [u, v] = q.map(|t| t - t.floor());
        let interp = |a: f32, b: f32, t: f32| a + (b - a) * t * t * (3. - 2. * t);
        for (c, s) in sum.iter_mut().enumerate() {
            let dot = |i, j| {
                let hash = p[6 + ((p[6 + index(0, i)] as usize + index(1, j)) & 255)] as usize;
                let n = 262 + (c * 256 + hash) * 2;
                p[n] * (u - i as f32) + p[n + 1] * (v - j as f32)
            };
            let val = interp(
                interp(dot(0, 0), dot(1, 0), u),
                interp(dot(0, 1), dot(1, 1), u),
                v,
            );
            *s += weight * if p[3] > 0. { val } else { val.abs() };
        }
        weight *= 0.5;
        period = period.map(|x| x * 2.);
        q = q.map(|x| x * 2.);
    }
    premul(if p[3] > 0. {
        sum.map(|x| 0.5 + 0.5 * x)
    } else {
        sum
    })
}
type Triple = [f32; 3];
fn lum([r, g, b]: Triple) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}
fn low(c: Triple) -> f32 {
    c[0].min(c[1]).min(c[2])
}
fn high(c: Triple) -> f32 {
    c[0].max(c[1]).max(c[2])
}
fn sat(c: Triple) -> f32 {
    high(c) - low(c)
}
fn set_sat(c: Triple, s: f32) -> Triple {
    if sat(c) > 0. {
        c.map(|v| (v - low(c)) * s / sat(c))
    } else {
        [0.; 3]
    }
}
fn set_lum(c: Triple, l: f32) -> Triple {
    let mut out = c.map(|v| v + l - lum(c));
    let (lo, hi) = (low(out), high(out));
    if lo < 0. {
        out = out.map(|v| l + (v - l) * l / (l - lo));
    }
    if hi > 1. {
        out = out.map(|v| l + (v - l) * (1. - l) / (hi - l));
    }
    out
}
fn channel(mode: u8, b: f32, s: f32) -> f32 {
    let hard = |a: f32, x: f32| {
        if x <= 0.5 {
            2. * a * x
        } else {
            1. - 2. * (1. - a) * (1. - x)
        }
    };
    match mode {
        1 => b * s,
        2 => b + s - b * s,
        3 => b.min(s),
        4 => b.max(s),
        5 => hard(s, b),
        6 => {
            if b == 0. {
                0.
            } else {
                (b / (1. - s)).min(1.)
            }
        }
        7 => {
            if b == 1. {
                1.
            } else {
                1. - ((1. - b) / s).min(1.)
            }
        }
        8 => hard(b, s),
        9 => {
            if s <= 0.5 {
                b - (1. - 2. * s) * b * (1. - b)
            } else {
                let d = if b <= 0.25 {
                    ((16. * b - 12.) * b + 4.) * b
                } else {
                    b.sqrt()
                };
                b + (2. * s - 1.) * (d - b)
            }
        }
        10 => (b - s).abs(),
        11 => b + s - 2. * b * s,
        _ => s,
    }
}
pub(super) fn blend(mode: u8, a: Pixel, b: Pixel) -> Pixel {
    let rgb = |c: Pixel| -> Triple { straight(c)[..3].try_into().unwrap() };
    let (s, d) = (rgb(a), rgb(b));
    let out = match mode {
        12 => set_lum(set_sat(s, sat(d)), lum(d)),
        13 => set_lum(set_sat(d, sat(s)), lum(d)),
        14 => set_lum(s, lum(d)),
        15 => set_lum(d, lum(s)),
        _ => from_fn(|i| channel(mode, d[i], s[i])),
    };
    from_fn(|i| {
        if i == 3 {
            a[3] + b[3] * (1. - a[3])
        } else {
            a[i] * (1. - b[3]) + b[i] * (1. - a[3]) + a[3] * b[3] * out[i]
        }
    })
}
pub(super) fn light(p: &[f32], normal: Triple, pos: Triple, color: Pixel) -> Pixel {
    let dot = |a: Triple, b: Triple| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |a: Triple| {
        let len = dot(a, a).sqrt();
        if len > 0. {
            a.map(|x| x / len)
        } else {
            [0.; 3]
        }
    };
    let mut k = p[2];
    let l = if p[7] == 0. {
        let az = p[8].to_radians();
        let el = p[9].to_radians();
        [az.cos() * el.cos(), az.sin() * el.cos(), el.sin()]
    } else {
        let l = unit(from_fn(|i| p[8 + i] - pos[i]));
        if p[7] == 2. {
            let dir = unit(from_fn(|i| p[11 + i] - p[8 + i]));
            let cos = -dot(l, dir);
            k *= if cos > 0. && cos >= p[15].to_radians().cos() {
                cos.powf(p[14])
            } else {
                0.
            };
        }
        l
    };
    let n = unit(normal);
    let spec = p[0] != 0.;
    k *= if spec {
        saturate(dot(n, unit([l[0], l[1], l[2] + 1.]))).powf(p[3])
    } else {
        saturate(dot(n, l))
    };
    let [r, g, b, _] = color.map(|x| saturate(x * k));
    [r, g, b, if spec { r.max(g).max(b) } else { 1. }]
}
