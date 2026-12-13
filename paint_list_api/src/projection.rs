// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Homogeneous z=0 geometry shared by paint, picking and authoring.
/// Completed column-major 4x4 matrix acting on local points (x,y,0,1).
#[derive(Clone, Copy, Debug)]
pub struct PlaneTransform {
    pub m: [f32; 16],
}

type Point = [f64; 3];

fn divide([x, y, w]: Point) -> Option<[f32; 2]> {
    let p = [(x / w) as f32, (y / w) as f32];
    (w > 0.0 && w.is_finite() && p.iter().all(|v| v.is_finite())).then_some(p)
}

impl PlaneTransform {
    fn homogeneous(&self, [x, y]: [f32; 2]) -> Point {
        [0, 1, 3].map(|i| {
            self.m[i] as f64 * x as f64 + self.m[i + 4] as f64 * y as f64 + self.m[i + 12] as f64
        })
    }

    /// Project a point on the local z=0 plane. Points on or behind the eye
    /// and projections outside finite f32 coordinates have no position.
    pub fn project_point(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        divide(self.homogeneous(p))
    }

    /// Return a point on the local plane, not a 4D inverse at world z=0.
    pub fn unproject_point(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        self.plane_inverse()?.project_point(p)
    }

    /// Inverse homography on the plane.
    pub fn plane_inverse(&self) -> Option<Self> {
        let [a, b, c, d, e, f, g, h, i] = [0, 4, 12, 1, 5, 13, 3, 7, 15].map(|n| self.m[n] as f64);
        let adj = [
            e * i - f * h,
            f * g - d * i,
            d * h - e * g,
            c * h - b * i,
            a * i - c * g,
            b * g - a * h,
            b * f - c * e,
            c * d - a * f,
            a * e - b * d,
        ];
        let det = a * adj[0] + b * adj[1] + c * adj[2];
        if !det.is_finite() || det == 0.0 {
            return None;
        }
        let mut inverse = Self { m: [0.; 16] };
        inverse.m[10] = 1.;
        for (k, val) in [0, 1, 3, 4, 5, 7, 12, 13, 15].into_iter().zip(adj) {
            inverse.m[k] = (val / det) as f32;
            if !inverse.m[k].is_finite() {
                return None;
            }
        }
        Some(inverse)
    }

    /// Finite visible portion of a local box within the viewport. Both boxes
    /// use [left, top, right, bottom]. Clip BEFORE dividing: throwing away
    /// corners at negative w would cut off the visible part at the horizon.
    pub fn projected_bounds(&self, local: [f32; 4], viewport: [f32; 4]) -> Option<[f32; 4]> {
        let [x, y, r, b] = local;
        if x >= r
            || y >= b
            || viewport[0] >= viewport[2]
            || viewport[1] >= viewport[3]
            || !local.iter().chain(&viewport).all(|v| v.is_finite())
        {
            return None;
        }
        let mut bounds = [viewport[2], viewport[3], viewport[0], viewport[1]];
        for [u, v] in self.project_polygon(&[[x, y], [r, y], [r, b], [x, b]], viewport) {
            bounds = [
                bounds[0].min(u),
                bounds[1].min(v),
                bounds[2].max(u),
                bounds[3].max(v),
            ];
        }
        (bounds[0] < bounds[2] && bounds[1] < bounds[3]).then_some(bounds)
    }

    /// Clip a closed contour to a finite, ordered viewport before division.
    pub fn project_polygon(&self, points: &[[f32; 2]], viewport: [f32; 4]) -> Vec<[f32; 2]> {
        if !viewport.iter().all(|x| x.is_finite())
            || viewport[0] >= viewport[2]
            || viewport[1] >= viewport[3]
        {
            return Vec::new();
        }
        let mut polygon: Vec<_> = points.iter().map(|&p| self.homogeneous(p)).collect();
        let [x, y, r, b] = viewport.map(f64::from);
        // For a positive-size viewport these four planes also imply w >= 0.
        for (axis, edge, sign) in [(0, x, 1.0), (1, y, 1.0), (0, r, -1.0), (1, b, -1.0)] {
            let Some(mut prev) = polygon.last().copied() else {
                break;
            };

            let distance = |p: Point| sign * (p[axis] - edge * p[2]);
            let mut out = Vec::with_capacity(polygon.len() + 1);
            for p in polygon {
                let (a, b) = (distance(prev), distance(p));
                if (a >= 0.0) != (b >= 0.0) {
                    let t = a / (a - b);
                    out.push(std::array::from_fn(|k| prev[k] + (p[k] - prev[k]) * t));
                }
                if b >= 0.0 {
                    out.push(p);
                }
                prev = p;
            }
            polygon = out;
        }
        polygon
            .into_iter()
            .filter_map(divide)
            .map(|[x, y]| {
                [
                    x.clamp(viewport[0], viewport[2]),
                    y.clamp(viewport[1], viewport[3]),
                ]
            })
            .collect()
    }

    /// Whether division can change the local z=0 result.
    pub fn needs_projection(&self) -> bool {
        self.m[3] != 0.0 || self.m[7] != 0.0 || self.m[15] != 1.0
    }
}
