use super::*;

impl Scene {
    pub fn dump_ops(&self) -> String {
        use std::fmt::Write;

        let mut out = String::new();
        writeln!(
            out,
            "Scene {}x{}  transforms={}  fonts={}  images={}  surfaces={}  ops={}",
            self.viewport_width,
            self.viewport_height,
            self.transforms.len(),
            self.fonts.len(),
            self.image_sources.len(),
            self.compositor_surfaces.len(),
            self.ops.len(),
        )
        .ok();

        if self.root_alpha != 1.0 || self.root_blend_mode != SceneBlendMode::Normal {
            writeln!(
                out,
                "  root_alpha={}  root_blend_mode={:?}",
                self.root_alpha, self.root_blend_mode,
            )
            .ok();
        }

        let mut depth: usize = 0;
        for (i, op) in self.ops.iter().enumerate() {
            if matches!(op, SceneOp::PopLayer) {
                depth = depth.saturating_sub(1);
            }
            let pad = "  ".repeat(depth + 1);
            write!(out, "  {:04}{}", i, pad).ok();
            dump_op(&mut out, op);
            writeln!(out).ok();
            if matches!(op, SceneOp::PushLayer(_)) {
                depth += 1;
            }
        }

        out
    }

    pub fn iter_rects(&self) -> impl Iterator<Item = &SceneRect> + '_ {
        self.ops.iter().filter_map(|op| match op {
            SceneOp::Rect(r) => Some(r),
            _ => None,
        })
    }

    pub fn iter_strokes(&self) -> impl Iterator<Item = &SceneStroke> + '_ {
        self.ops.iter().filter_map(|op| match op {
            SceneOp::Stroke(s) => Some(s),
            _ => None,
        })
    }

    pub fn iter_gradients(&self) -> impl Iterator<Item = &SceneGradient> + '_ {
        self.ops.iter().filter_map(|op| match op {
            SceneOp::Gradient(g) => Some(g),
            _ => None,
        })
    }

    pub fn iter_images(&self) -> impl Iterator<Item = &SceneImage> + '_ {
        self.ops.iter().filter_map(|op| match op {
            SceneOp::Image(i) => Some(i),
            _ => None,
        })
    }

    pub fn iter_shapes(&self) -> impl Iterator<Item = &SceneShape> + '_ {
        self.ops.iter().filter_map(|op| match op {
            SceneOp::Shape(s) => Some(s),
            _ => None,
        })
    }

    pub fn iter_glyph_runs(&self) -> impl Iterator<Item = &SceneGlyphRun> + '_ {
        self.ops.iter().filter_map(|op| match op {
            SceneOp::GlyphRun(g) => Some(g),
            _ => None,
        })
    }
}
