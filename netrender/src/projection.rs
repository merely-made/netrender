// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0
use crate::Transform;

#[cfg(any(feature = "wgpu", feature = "vello-cpu"))]
mod clip;
#[cfg(any(feature = "wgpu", feature = "vello-cpu"))]
pub(crate) mod frame;
#[cfg(feature = "wgpu")]
pub(crate) mod gpu;
use paint_list_api::PlaneTransform;
impl Transform {
    pub(crate) fn plane(&self) -> PlaneTransform {
        PlaneTransform { m: self.m }
    }
    /// Apply the complete transform to local z=0, rejecting w <= 0.
    pub fn project_point(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        self.plane().project_point(p)
    }
    /// Map a screen point back onto the local plane, if visible.
    pub fn unproject_point(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        self.plane().unproject_point(p)
    }
    /// Clip to the visible viewport before the perspective divide.
    pub fn projected_bounds(&self, local: [f32; 4], viewport: [f32; 4]) -> Option<[f32; 4]> {
        self.plane().projected_bounds(local, viewport)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placement_scroll_and_inverse_apply_on_the_same_plane() {
        let mut t = Transform::IDENTITY;
        t.m[3] = 0.125;
        t.m[2] = 3.0;
        let t = Transform::translate_2d(-2., -3.)
            .then(&t)
            .then(&Transform::translate_2d(12., 16.));
        assert_eq!(t.project_point([10., 11.]), Some([16., 20.]));
        assert_eq!(t.unproject_point([16., 20.]), Some([10., 11.]));
        assert_eq!(Transform::scale_2d(0., 1.).unproject_point([5., 6.]), None);
    }

    #[test]
    fn eye_plane_clipped_before_division() {
        let mut t = Transform::IDENTITY;
        t.m[3] = -0.125;
        let viewport = [0., 0., 64., 32.];
        assert_eq!(
            t.projected_bounds([0., 0., 20., 8.], viewport),
            Some(viewport)
        );
        assert_eq!(t.projected_bounds([8., 0., 20., 8.], viewport), None);
        assert_eq!(t.project_point([8., 4.]), None);
        assert_eq!(t.project_point([9., 4.]), None);
        assert_eq!(t.unproject_point([-12., 3.]), None);
    }
}
