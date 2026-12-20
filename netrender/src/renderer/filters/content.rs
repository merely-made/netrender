use crate::scene::{ImageKey, Scene};

pub(in crate::renderer) fn build_layer_content_scene(
    scene: &Scene,
    push_idx: usize,
    pop_idx: usize,
    backdrop_keys: &[ImageKey],
) -> Scene {
    use crate::scene::SceneOp;
    let mut content = Scene::new(scene.viewport_width, scene.viewport_height);
    content.transforms = scene.transforms.clone();
    content.fonts = scene.fonts.clone();
    content.image_sources = scene.image_sources.clone();
    content.root_alpha = scene.root_alpha;
    content.root_blend_mode = scene.root_blend_mode;
    content.ops = scene.ops[push_idx + 1..pop_idx]
        .iter()
        .filter(|op| !matches!(op, SceneOp::Image(im) if backdrop_keys.contains(&im.key)))
        .cloned()
        .collect();
    for op in &mut content.ops {
        if let SceneOp::PushLayer(l) = op {
            l.backdrop_filter = None;
            l.filters.clear();
        }
    }
    let mut depth: i32 = 0;
    for op in &content.ops {
        match op {
            SceneOp::PushLayer(_) => depth += 1,
            SceneOp::PopLayer => depth -= 1,
            _ => {}
        }
    }
    for _ in 0..depth.max(0) {
        content.ops.push(SceneOp::PopLayer);
    }
    content
}
