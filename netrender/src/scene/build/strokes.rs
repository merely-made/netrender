use super::*;

impl Scene {
    pub fn push_shape_filled(&mut self, path: ScenePath, color: [f32; 4]) {
        self.ops.push(SceneOp::Shape(SceneShape {
            path,
            fill_color: Some(color),
            stroke: None,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
        }));
    }

    pub fn push_shape_stroked(&mut self, path: ScenePath, color: [f32; 4], stroke_width: f32) {
        self.ops.push(SceneOp::Shape(SceneShape {
            path,
            fill_color: None,
            stroke: Some(ScenePathStroke {
                color,
                width: stroke_width,
                cap: SceneStrokeCap::default(),
                join: SceneStrokeJoin::default(),
                dash_pattern: Vec::new(),
                dash_offset: 0.0,
            }),
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
        }));
    }

    pub fn push_stroke_op(&mut self, stroke: SceneStroke) {
        self.ops.push(SceneOp::Stroke(stroke));
    }

    pub fn push_stroke(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        stroke_width: f32,
    ) {
        self.ops.push(SceneOp::Stroke(SceneStroke {
            x0,
            y0,
            x1,
            y1,
            color,
            stroke_width,
            stroke_corner_radii: SHARP_CLIP,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            cap: SceneStrokeCap::default(),
            join: SceneStrokeJoin::default(),
            dash_pattern: Vec::new(),
            dash_offset: 0.0,
        }));
    }

    pub fn push_stroke_rounded(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        stroke_width: f32,
        stroke_corner_radii: [f32; 4],
    ) {
        self.ops.push(SceneOp::Stroke(SceneStroke {
            x0,
            y0,
            x1,
            y1,
            color,
            stroke_width,
            stroke_corner_radii,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            cap: SceneStrokeCap::default(),
            join: SceneStrokeJoin::default(),
            dash_pattern: Vec::new(),
            dash_offset: 0.0,
        }));
    }

    pub fn push_stroke_full(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        stroke_width: f32,
        stroke_corner_radii: [f32; 4],
        transform_id: u32,
        clip_rect: [f32; 4],
        clip_corner_radii: [f32; 4],
    ) {
        self.ops.push(SceneOp::Stroke(SceneStroke {
            x0,
            y0,
            x1,
            y1,
            color,
            stroke_width,
            stroke_corner_radii,
            transform_id,
            clip_rect,
            clip_corner_radii,
            cap: SceneStrokeCap::default(),
            join: SceneStrokeJoin::default(),
            dash_pattern: Vec::new(),
            dash_offset: 0.0,
        }));
    }

    pub fn push_stroke_decorated(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: [f32; 4],
        stroke_width: f32,
        cap: SceneStrokeCap,
        join: SceneStrokeJoin,
        dash_pattern: Vec<f32>,
    ) {
        self.ops.push(SceneOp::Stroke(SceneStroke {
            x0,
            y0,
            x1,
            y1,
            color,
            stroke_width,
            stroke_corner_radii: SHARP_CLIP,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
            cap,
            join,
            dash_pattern,
            dash_offset: 0.0,
        }));
    }
}
