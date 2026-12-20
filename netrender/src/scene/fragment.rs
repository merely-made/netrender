use super::*;

#[derive(Debug, Clone)]
pub struct SceneFragment {
    pub ops: Vec<SceneOp>,
    pub transforms: Vec<Transform>,
    pub fonts: Vec<FontBlob>,
    pub image_sources: HashMap<ImageKey, ImageData>,
}

impl Default for SceneFragment {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneFragment {
    #[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
    pub(crate) fn has_nested_retained_placement(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, SceneOp::Fragment(_)))
    }

    pub fn new() -> Self {
        Self {
            ops: Vec::new(),
            transforms: vec![Transform::IDENTITY],
            fonts: vec![FontBlob {
                data: sentinel_blob(),
                index: 0,
            }],
            image_sources: HashMap::new(),
        }
    }

    pub fn push_transform(&mut self, t: Transform) -> u32 {
        let id = self.transforms.len() as u32;
        self.transforms.push(t);
        id
    }

    pub fn push_font(&mut self, blob: FontBlob) -> FontId {
        let id = self.fonts.len() as u32;
        self.fonts.push(blob);
        id
    }

    pub fn set_image_source(&mut self, key: ImageKey, data: ImageData) {
        self.image_sources.insert(key, data);
    }

    pub fn push_op(&mut self, op: SceneOp) {
        self.ops.push(op);
    }

    pub fn push_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
        self.ops.push(SceneOp::Rect(SceneRect {
            x0,
            y0,
            x1,
            y1,
            color,
            transform_id: 0,
            clip_rect: NO_CLIP,
            clip_corner_radii: SHARP_CLIP,
        }));
    }

    pub fn from_scene(scene: crate::scene::Scene) -> Self {
        if scene.root_alpha != 1.0 || scene.root_blend_mode != crate::scene::SceneBlendMode::Normal
        {
            log::warn!(
                "SceneFragment::from_scene: dropping scene-level alpha/blend \
                 (alpha={}, blend={:?}); wrap the placement in a SceneLayer instead",
                scene.root_alpha,
                scene.root_blend_mode
            );
        }
        if !scene.compositor_surfaces.is_empty() {
            log::warn!(
                "SceneFragment::from_scene: dropping {} declared compositor surface(s); \
                 surfaces are per-frame state and cannot be retained in a fragment",
                scene.compositor_surfaces.len()
            );
        }
        Self {
            ops: scene.ops,
            transforms: scene.transforms,
            fonts: scene.fonts,
            image_sources: scene.image_sources,
        }
    }
}

pub type FragmentId = u64;

impl Scene {
    pub fn append_fragment(&mut self, fragment: SceneFragment) {
        let xf_base = self.transforms.len() as u32 - 1;
        let font_base = self.fonts.len() as u32 - 1;

        let SceneFragment {
            ops,
            transforms,
            fonts,
            image_sources,
        } = fragment;

        self.transforms.extend(transforms.into_iter().skip(1));
        self.fonts.extend(fonts.into_iter().skip(1));
        for (k, v) in image_sources {
            self.image_sources.insert(k, v);
        }

        for mut op in ops {
            remap_op_ids(&mut op, xf_base, font_base);
            self.ops.push(op);
        }
    }
}

fn remap_op_ids(op: &mut SceneOp, xf_base: u32, font_base: u32) {
    if let Some(xf) = op_transform_id_mut(op) {
        if *xf != 0 {
            *xf += xf_base;
        }
    }
    if let SceneOp::GlyphRun(r) = op {
        if r.font_id != 0 {
            r.font_id += font_base;
        }
    }
}

pub(crate) fn op_transform_id_mut(op: &mut SceneOp) -> Option<&mut u32> {
    match op {
        SceneOp::Rect(r) => Some(&mut r.transform_id),
        SceneOp::Stroke(s) => Some(&mut s.transform_id),
        SceneOp::Gradient(g) => Some(&mut g.transform_id),
        SceneOp::Image(i) => Some(&mut i.transform_id),
        SceneOp::Pattern(p) => Some(&mut p.transform_id),
        SceneOp::Shape(s) => Some(&mut s.transform_id),
        SceneOp::GlyphRun(r) => Some(&mut r.transform_id),
        SceneOp::PushLayer(l) => Some(&mut l.transform_id),
        SceneOp::PopLayer => None,
        SceneOp::Fragment(f) => Some(&mut f.transform_id),
        SceneOp::BoxShadow(f) => Some(&mut f.transform_id),
    }
}
