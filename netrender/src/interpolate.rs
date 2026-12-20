use core::ops::{Add, Mul, Sub};

#[inline]
pub fn linear(t: f32) -> f32 {
    t
}

#[inline]
pub fn ease_in(t: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 1.0, 1.0, t)
}

#[inline]
pub fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.0, 0.0, 0.58, 1.0, t)
}

#[inline]
pub fn ease_in_out(t: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 0.58, 1.0, t)
}

#[inline]
pub fn ease(t: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, t)
}

#[inline]
pub fn step_start(t: f32) -> f32 {
    if t > 0.0 {
        1.0
    } else {
        0.0
    }
}

#[inline]
pub fn step_end(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else {
        0.0
    }
}

pub fn cubic_bezier(p1x: f32, p1y: f32, p2x: f32, p2y: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let t = solve_bezier_x(p1x, p2x, x);
    bezier_axis(p1y, p2y, t)
}

fn bezier_axis(c1: f32, c2: f32, t: f32) -> f32 {
    let one_minus = 1.0 - t;
    3.0 * one_minus * one_minus * t * c1 + 3.0 * one_minus * t * t * c2 + t * t * t
}

fn solve_bezier_x(p1x: f32, p2x: f32, target_x: f32) -> f32 {
    const ITERATIONS: usize = 10;
    const EPSILON: f32 = 1.0e-6;

    let mut t = target_x;
    for _ in 0..ITERATIONS {
        let x = bezier_axis(p1x, p2x, t);
        let dx = x - target_x;
        if dx.abs() < EPSILON {
            return t;
        }
        let one_minus = 1.0 - t;
        let dxdt = 3.0 * one_minus * one_minus * p1x
            + 6.0 * one_minus * t * (p2x - p1x)
            + 3.0 * t * t * (1.0 - p2x);
        if dxdt.abs() < EPSILON {
            break;
        }
        t -= dx / dxdt;
        if t < 0.0 || t > 1.0 {
            break;
        }
    }
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    let mut t = target_x;
    for _ in 0..32 {
        let x = bezier_axis(p1x, p2x, t);
        if (x - target_x).abs() < EPSILON {
            return t;
        }
        if x < target_x {
            lo = t;
        } else {
            hi = t;
        }
        t = 0.5 * (lo + hi);
    }
    t
}

#[inline]
pub fn lerp<T>(a: T, b: T, t: f32) -> T
where
    T: Copy + Add<Output = T> + Sub<Output = T> + Mul<f32, Output = T>,
{
    a + (b - a) * t
}

#[inline]
pub fn lerp_array<const N: usize>(a: [f32; N], b: [f32; N], t: f32) -> [f32; N] {
    let mut out = [0.0_f32; N];
    for i in 0..N {
        out[i] = a[i] + (b[i] - a[i]) * t;
    }
    out
}

#[inline]
pub fn lerp_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    lerp_array(a, b, t)
}

pub fn sample_keyframes<T>(keyframes: &[(f32, T)], t: f32, default: T) -> T
where
    T: Copy + Add<Output = T> + Sub<Output = T> + Mul<f32, Output = T>,
{
    if keyframes.is_empty() {
        return default;
    }
    if t <= keyframes[0].0 {
        return keyframes[0].1;
    }
    let last = keyframes.len() - 1;
    if t >= keyframes[last].0 {
        return keyframes[last].1;
    }
    for i in 0..last {
        let (t0, v0) = keyframes[i];
        let (t1, v1) = keyframes[i + 1];
        if t >= t0 && t <= t1 {
            let span = t1 - t0;
            if span <= f32::EPSILON {
                return v1;
            }
            let local = (t - t0) / span;
            return lerp(v0, v1, local);
        }
    }
    keyframes[last].1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() < tol
    }

    #[test]
    fn linear_is_identity() {
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            assert!(approx(linear(t), t, 1e-6));
        }
    }

    #[test]
    fn ease_curves_endpoints_are_zero_and_one() {
        for f in [ease as fn(f32) -> f32, ease_in, ease_out, ease_in_out] {
            assert!(approx(f(0.0), 0.0, 1e-6));
            assert!(approx(f(1.0), 1.0, 1e-6));
        }
    }

    #[test]
    fn ease_in_starts_slow() {
        assert!(ease_in(0.25) < 0.25, "ease_in(0.25) = {}", ease_in(0.25));
    }

    #[test]
    fn ease_out_starts_fast() {
        assert!(ease_out(0.25) > 0.25, "ease_out(0.25) = {}", ease_out(0.25));
    }

    #[test]
    fn ease_in_out_is_symmetric_around_midpoint() {
        assert!(approx(ease_in_out(0.5), 0.5, 1e-3));
        for t in [0.1, 0.25, 0.4] {
            let sum = ease_in_out(t) + ease_in_out(1.0 - t);
            assert!(
                approx(sum, 1.0, 1e-3),
                "ease_in_out symmetry at {t}: sum={sum}"
            );
        }
    }

    #[test]
    fn cubic_bezier_clamps_endpoints() {
        assert_eq!(cubic_bezier(0.42, 0.0, 0.58, 1.0, -0.5), 0.0);
        assert_eq!(cubic_bezier(0.42, 0.0, 0.58, 1.0, 1.5), 1.0);
    }

    #[test]
    fn step_start_step_end_match_css() {
        assert_eq!(step_start(0.0), 0.0);
        assert_eq!(step_start(0.001), 1.0);
        assert_eq!(step_start(1.0), 1.0);
        assert_eq!(step_end(0.0), 0.0);
        assert_eq!(step_end(0.999), 0.0);
        assert_eq!(step_end(1.0), 1.0);
    }

    #[test]
    fn lerp_scalar() {
        assert!(approx(lerp(0.0_f32, 10.0, 0.0), 0.0, 1e-6));
        assert!(approx(lerp(0.0_f32, 10.0, 0.5), 5.0, 1e-6));
        assert!(approx(lerp(0.0_f32, 10.0, 1.0), 10.0, 1e-6));
        assert!(approx(lerp(0.0_f32, 10.0, 2.0), 20.0, 1e-6));
    }

    #[test]
    fn lerp_array_blends_componentwise() {
        let a = [0.0, 10.0, 20.0, 30.0];
        let b = [10.0, 0.0, 30.0, 20.0];
        let mid = lerp_array(a, b, 0.5);
        assert_eq!(mid, [5.0, 5.0, 25.0, 25.0]);
    }

    #[test]
    fn lerp_color_blends_premultiplied() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let green = [0.0, 1.0, 0.0, 1.0];
        let mid = lerp_color(red, green, 0.5);
        assert_eq!(mid, [0.5, 0.5, 0.0, 1.0]);
    }

    #[test]
    fn sample_keyframes_handles_empty_and_clamping() {
        let empty: &[(f32, f32)] = &[];
        assert_eq!(sample_keyframes(empty, 0.5, 42.0), 42.0);

        let kf = &[(0.0, 0.0), (1.0, 100.0)];
        assert_eq!(sample_keyframes(kf, -1.0, 0.0), 0.0);
        assert_eq!(sample_keyframes(kf, 0.5, 0.0), 50.0);
        assert_eq!(sample_keyframes(kf, 2.0, 0.0), 100.0);
    }

    #[test]
    fn sample_keyframes_lerps_between_bracketing_pair() {
        let kf = &[(0.0, 0.0), (0.5, 80.0), (1.0, 100.0)];
        assert_eq!(sample_keyframes(kf, 0.75, 0.0), 90.0);
    }

    #[test]
    fn sample_keyframes_zero_span_uses_later_value() {
        let kf = &[(0.0, 0.0), (0.5, 50.0), (0.5, 100.0), (1.0, 200.0)];
        assert_eq!(sample_keyframes(kf, 0.5, 0.0), 50.0);
    }

    #[test]
    fn easing_composes_with_keyframes() {
        let kf = &[(0.0_f32, 0.0_f32), (1.0, 100.0)];
        let mid_linear = sample_keyframes(kf, 0.5, 0.0);
        let mid_eased = sample_keyframes(kf, ease_in_out(0.5), 0.0);
        assert!(approx(mid_linear, 50.0, 1e-3));
        assert!(approx(mid_eased, 50.0, 1.0));
    }
}
