use super::*;

impl Scene {
    pub fn push_gradient(&mut self, gradient: SceneGradient) {
        self.ops.push(SceneOp::Gradient(gradient));
    }

    pub fn push_linear_gradient(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        start: [f32; 2],
        end: [f32; 2],
        color0: [f32; 4],
        color1: [f32; 4],
    ) {
        self.ops.push(SceneOp::Gradient(two_stop_gradient(
            GradientKind::Linear,
            x0,
            y0,
            x1,
            y1,
            [start[0], start[1], end[0], end[1]],
            color0,
            color1,
            0,
            NO_CLIP,
        )));
    }

    pub fn push_linear_gradient_full(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        start: [f32; 2],
        end: [f32; 2],
        color0: [f32; 4],
        color1: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
    ) {
        self.ops.push(SceneOp::Gradient(two_stop_gradient(
            GradientKind::Linear,
            x0,
            y0,
            x1,
            y1,
            [start[0], start[1], end[0], end[1]],
            color0,
            color1,
            transform_id,
            clip_rect,
        )));
    }

    pub fn push_radial_gradient(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        center: [f32; 2],
        radii: [f32; 2],
        color0: [f32; 4],
        color1: [f32; 4],
    ) {
        self.ops.push(SceneOp::Gradient(two_stop_gradient(
            GradientKind::Radial,
            x0,
            y0,
            x1,
            y1,
            [center[0], center[1], radii[0], radii[1]],
            color0,
            color1,
            0,
            NO_CLIP,
        )));
    }

    pub fn push_conic_gradient(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        center: [f32; 2],
        start_angle: f32,
        color0: [f32; 4],
        color1: [f32; 4],
    ) {
        self.ops.push(SceneOp::Gradient(two_stop_gradient(
            GradientKind::Conic,
            x0,
            y0,
            x1,
            y1,
            [center[0], center[1], start_angle, 0.0],
            color0,
            color1,
            0,
            NO_CLIP,
        )));
    }

    pub fn push_conic_gradient_full(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        center: [f32; 2],
        start_angle: f32,
        color0: [f32; 4],
        color1: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
    ) {
        self.ops.push(SceneOp::Gradient(two_stop_gradient(
            GradientKind::Conic,
            x0,
            y0,
            x1,
            y1,
            [center[0], center[1], start_angle, 0.0],
            color0,
            color1,
            transform_id,
            clip_rect,
        )));
    }

    pub fn push_radial_gradient_full(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        center: [f32; 2],
        radii: [f32; 2],
        color0: [f32; 4],
        color1: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
    ) {
        self.ops.push(SceneOp::Gradient(two_stop_gradient(
            GradientKind::Radial,
            x0,
            y0,
            x1,
            y1,
            [center[0], center[1], radii[0], radii[1]],
            color0,
            color1,
            transform_id,
            clip_rect,
        )));
    }
}
