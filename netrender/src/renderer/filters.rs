use crate::scene::{ImageKey, Scene, SceneOp};

pub(super) fn scene_tail_fragment(scene: &Scene, scene_op_boundary: usize) -> Scene {
    scene_segment_fragment(scene, scene_op_boundary, scene.ops.len(), false)
}

pub(super) fn scene_segment_fragment(
    scene: &Scene,
    start: usize,
    end: usize,
    keep_surfaces: bool,
) -> Scene {
    let end = end.min(scene.ops.len());
    let start = start.min(end);
    let mut open_layers = Vec::new();
    for op in &scene.ops[..start] {
        match op {
            SceneOp::PushLayer(layer) => open_layers.push(layer.clone()),
            SceneOp::PopLayer => {
                let popped = open_layers.pop();
                debug_assert!(
                    popped.is_some(),
                    "scene segment boundary has an unbalanced PopLayer in its prefix"
                );
            }
            _ => {}
        }
    }
    let mut depth = open_layers.len();
    for op in &scene.ops[start..end] {
        match op {
            SceneOp::PushLayer(_) => depth += 1,
            SceneOp::PopLayer => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let mut fragment = scene.clone();
    fragment.ops = open_layers
        .into_iter()
        .map(SceneOp::PushLayer)
        .chain(scene.ops[start..end].iter().cloned())
        .chain(std::iter::repeat_n(SceneOp::PopLayer, depth))
        .collect();
    if !keep_surfaces {
        fragment.compositor_surfaces.clear();
    }
    fragment
}

pub(super) fn make_external_tail_target(
    device: &wgpu::Device,
    viewport_width: u32,
    viewport_height: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("netrender external texture ordered tail"),
        size: wgpu::Extent3d {
            width: viewport_width,
            height: viewport_height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn blur_kernel_plan(blur_radius_px: f32) -> (usize, f32) {
    const MAX_STEP_PX: f32 = 2.0;
    const MAX_PASSES: usize = 50;

    let target_sigma = (blur_radius_px * 0.5).max(0.5);
    if target_sigma <= MAX_STEP_PX {
        return (1, target_sigma);
    }
    let passes = ((target_sigma / MAX_STEP_PX).powi(2)).ceil().max(1.0) as usize;
    (passes.min(MAX_PASSES), MAX_STEP_PX)
}

pub(super) fn has_backdrop_filter(scene: &Scene) -> bool {
    scene
        .ops
        .iter()
        .any(|op| matches!(op, crate::scene::SceneOp::PushLayer(l) if l.backdrop_filter.is_some()))
}

pub(super) fn build_prefix_scene(scene: &Scene, cutoff_idx: usize) -> Scene {
    use crate::scene::SceneOp;
    let mut prefix = Scene::new(scene.viewport_width, scene.viewport_height);
    prefix.transforms = scene.transforms.clone();
    prefix.fonts = scene.fonts.clone();
    prefix.image_sources = scene.image_sources.clone();
    prefix.root_alpha = scene.root_alpha;
    prefix.root_blend_mode = scene.root_blend_mode;
    prefix.ops = scene.ops[..cutoff_idx].to_vec();
    for op in &mut prefix.ops {
        if let SceneOp::PushLayer(l) = op {
            l.backdrop_filter = None;
        }
    }
    let mut depth: i32 = 0;
    for op in &prefix.ops {
        match op {
            SceneOp::PushLayer(_) => depth += 1,
            SceneOp::PopLayer => depth -= 1,
            _ => {}
        }
    }
    for _ in 0..depth.max(0) {
        prefix.ops.push(SceneOp::PopLayer);
    }
    prefix
}

pub(super) const BACKDROP_FILTER_KEY_BASE: ImageKey = crate::EXTERNAL_IMAGE_KEY_BASE - 1;
pub(super) const ELEMENT_FILTER_KEY_BASE: ImageKey = u64::MAX / 2;

pub(super) fn scene_uses_image_key(scene: &Scene, key: ImageKey) -> bool {
    scene.ops.iter().any(|op| match op {
        crate::scene::SceneOp::Image(image) => image.key == key,
        crate::scene::SceneOp::Pattern(pattern) => pattern.tile == key,
        _ => false,
    })
}

pub(super) fn has_element_filter(scene: &Scene) -> bool {
    use crate::scene::SceneOp;
    scene
        .ops
        .iter()
        .any(|op| matches!(op, SceneOp::PushLayer(l) if !l.filters.is_empty()))
}

pub(super) fn matching_pop(ops: &[crate::scene::SceneOp], push_idx: usize) -> Option<usize> {
    use crate::scene::SceneOp;
    let mut depth: i32 = 0;
    for (i, op) in ops.iter().enumerate().skip(push_idx) {
        match op {
            SceneOp::PushLayer(_) => depth += 1,
            SceneOp::PopLayer => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

mod content;
pub(super) use content::build_layer_content_scene;

const FILTER_IDENTITY: [f32; 20] = [
    1.0, 0.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 1.0, 0.0,
];

pub(super) fn scene_filter_to_matrix(f: crate::scene::SceneFilter) -> [f32; 20] {
    use crate::scene::SceneFilter as F;
    match f {
        F::Blur(_) | F::BackdropBlurMirrored(_) => FILTER_IDENTITY,
        F::Grayscale(a) => {
            let s = 1.0 - a.clamp(0.0, 1.0);
            [
                0.2126 + 0.7874 * s,
                0.7152 - 0.7152 * s,
                0.0722 - 0.0722 * s,
                0.0,
                0.0,
                0.2126 - 0.2126 * s,
                0.7152 + 0.2848 * s,
                0.0722 - 0.0722 * s,
                0.0,
                0.0,
                0.2126 - 0.2126 * s,
                0.7152 - 0.7152 * s,
                0.0722 + 0.9278 * s,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        F::Sepia(a) => {
            let s = 1.0 - a.clamp(0.0, 1.0);
            [
                0.393 + 0.607 * s,
                0.769 - 0.769 * s,
                0.189 - 0.189 * s,
                0.0,
                0.0,
                0.349 - 0.349 * s,
                0.686 + 0.314 * s,
                0.168 - 0.168 * s,
                0.0,
                0.0,
                0.272 - 0.272 * s,
                0.534 - 0.534 * s,
                0.131 + 0.869 * s,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        F::Saturate(a) => {
            let s = a.max(0.0);
            [
                0.213 + 0.787 * s,
                0.715 - 0.715 * s,
                0.072 - 0.072 * s,
                0.0,
                0.0,
                0.213 - 0.213 * s,
                0.715 + 0.285 * s,
                0.072 - 0.072 * s,
                0.0,
                0.0,
                0.213 - 0.213 * s,
                0.715 - 0.715 * s,
                0.072 + 0.928 * s,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        F::HueRotate(deg) => {
            let t = deg.to_radians();
            let (c, n) = (t.cos(), t.sin());
            [
                0.213 + c * 0.787 - n * 0.213,
                0.715 - c * 0.715 - n * 0.715,
                0.072 - c * 0.072 + n * 0.928,
                0.0,
                0.0,
                0.213 - c * 0.213 + n * 0.143,
                0.715 + c * 0.285 + n * 0.140,
                0.072 - c * 0.072 - n * 0.283,
                0.0,
                0.0,
                0.213 - c * 0.213 - n * 0.787,
                0.715 - c * 0.715 + n * 0.715,
                0.072 + c * 0.928 + n * 0.072,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        F::Brightness(a) => {
            let m = a.max(0.0);
            [
                m, 0.0, 0.0, 0.0, 0.0,
                0.0, m, 0.0, 0.0, 0.0,
                0.0, 0.0, m, 0.0, 0.0,
                0.0, 0.0, 0.0, 1.0, 0.0,
            ]
        }
        F::Contrast(a) => {
            let m = a.max(0.0);
            let b = 0.5 * (1.0 - m);
            [
                m, 0.0, 0.0, 0.0, b,
                0.0, m, 0.0, 0.0, b,
                0.0, 0.0, m, 0.0, b,
                0.0, 0.0, 0.0, 1.0, 0.0,
            ]
        }
        F::Invert(a) => {
            let a = a.clamp(0.0, 1.0);
            let d = 1.0 - 2.0 * a;
            [
                d, 0.0, 0.0, 0.0, a,
                0.0, d, 0.0, 0.0, a,
                0.0, 0.0, d, 0.0, a,
                0.0, 0.0, 0.0, 1.0, 0.0,
            ]
        }
    }
}

pub(crate) fn blur_kernel_plan_with_downscale(blur_radius_px: f32) -> (u32, usize, f32) {
    const SINGLE_LEVEL_MAX_RADIUS: f32 = 28.0;
    const MAX_LEVEL: u32 = 8;

    let level: u32 = if blur_radius_px <= SINGLE_LEVEL_MAX_RADIUS {
        1
    } else {
        let raw = (blur_radius_px / SINGLE_LEVEL_MAX_RADIUS).ceil() as u32;
        raw.min(MAX_LEVEL).next_power_of_two()
    };
    let scaled_radius = blur_radius_px / level as f32;
    let (passes, step_px) = blur_kernel_plan(scaled_radius);
    (level, passes, step_px)
}

#[cfg(test)]
mod scene_tail_tests {
    use super::{scene_segment_fragment, scene_tail_fragment};
    use crate::{Scene, SceneLayer, SceneOp};

    #[test]
    fn tail_reopens_nested_layers_without_replaying_prefix_content() {
        let mut scene = Scene::new(64, 64);
        scene.push_layer(SceneLayer::alpha(0.75));
        scene.push_rect(0.0, 0.0, 8.0, 8.0, [1.0, 0.0, 0.0, 1.0]);
        scene.push_layer(SceneLayer::alpha(0.5));
        scene.push_rect(8.0, 8.0, 16.0, 16.0, [0.0, 1.0, 0.0, 1.0]);
        let boundary = scene.ops.len();
        scene.push_rect(16.0, 16.0, 24.0, 24.0, [0.0, 0.0, 1.0, 1.0]);
        scene.pop_layer();
        scene.pop_layer();

        let tail = scene_tail_fragment(&scene, boundary);
        assert_eq!(tail.ops.len(), 5);
        assert!(matches!(tail.ops[0], SceneOp::PushLayer(ref layer) if layer.alpha == 0.75));
        assert!(matches!(tail.ops[1], SceneOp::PushLayer(ref layer) if layer.alpha == 0.5));
        assert!(
            matches!(tail.ops[2], SceneOp::Rect(ref rect) if rect.color == [0.0, 0.0, 1.0, 1.0])
        );
        assert!(matches!(tail.ops[3], SceneOp::PopLayer));
        assert!(matches!(tail.ops[4], SceneOp::PopLayer));
    }

    #[test]
    fn tail_after_closed_layers_does_not_reopen_or_duplicate_them() {
        let mut scene = Scene::new(64, 64);
        scene.push_layer(SceneLayer::alpha(0.5));
        scene.push_rect(0.0, 0.0, 8.0, 8.0, [1.0, 0.0, 0.0, 1.0]);
        scene.pop_layer();
        let boundary = scene.ops.len();
        scene.push_rect(8.0, 8.0, 16.0, 16.0, [0.0, 1.0, 0.0, 1.0]);

        let tail = scene_tail_fragment(&scene, boundary);
        assert_eq!(tail.ops.len(), 1);
        assert!(
            matches!(tail.ops[0], SceneOp::Rect(ref rect) if rect.color == [0.0, 1.0, 0.0, 1.0])
        );
    }

    #[test]
    fn segment_closes_layers_left_open_at_its_end() {
        let mut scene = Scene::new(64, 64);
        scene.push_layer(SceneLayer::alpha(0.5));
        scene.push_rect(0.0, 0.0, 8.0, 8.0, [1.0, 0.0, 0.0, 1.0]);
        let boundary = scene.ops.len();
        scene.push_rect(8.0, 8.0, 16.0, 16.0, [0.0, 1.0, 0.0, 1.0]);
        scene.pop_layer();

        let head = scene_segment_fragment(&scene, 0, boundary, true);
        assert_eq!(head.ops.len(), 3);
        assert!(matches!(head.ops[0], SceneOp::PushLayer(ref layer) if layer.alpha == 0.5));
        assert!(
            matches!(head.ops[1], SceneOp::Rect(ref rect) if rect.color == [1.0, 0.0, 0.0, 1.0])
        );
        assert!(matches!(head.ops[2], SceneOp::PopLayer));
    }
}

#[cfg(test)]
mod blur_plan_tests {
    use super::blur_kernel_plan;

    #[track_caller]
    fn assert_close(actual: f32, expected: f32, tol: f32, label: &str) {
        let diff = (actual - expected).abs();
        assert!(
            diff <= tol,
            "{}: actual {}, expected {} (diff = {}, tol = {})",
            label,
            actual,
            expected,
            diff,
            tol,
        );
    }

    #[test]
    fn zero_radius_collapses_to_single_tight_pass() {
        let (passes, step) = blur_kernel_plan(0.0);
        assert_eq!(passes, 1);
        assert_close(step, 0.5, 0.01, "step at radius 0 floors to 0.5");
    }

    #[test]
    fn small_radius_uses_one_pass_with_step_eq_sigma() {
        let (passes, step) = blur_kernel_plan(2.0);
        assert_eq!(passes, 1);
        assert_close(step, 1.0, 0.01, "step matches target σ when σ ≤ 2");
    }

    #[test]
    fn radius_at_step_cap_still_one_pass() {
        let (passes, step) = blur_kernel_plan(4.0);
        assert_eq!(passes, 1);
        assert_close(step, 2.0, 0.01, "σ at MAX_STEP_PX still single-pass");
    }

    #[test]
    fn large_radius_cascades() {
        let (passes, step) = blur_kernel_plan(10.0);
        assert_eq!(passes, 7);
        assert_close(step, 2.0, 0.01, "step pinned at MAX_STEP_PX for cascaded");

        let actual_sigma = step * (passes as f32).sqrt();
        assert!(
            actual_sigma >= 5.0,
            "cascaded σ {} should reach target 5.0",
            actual_sigma,
        );
    }

    #[test]
    fn pass_count_capped() {
        let (passes, _) = blur_kernel_plan(1000.0);
        assert!(
            passes <= 50,
            "MAX_PASSES = 50 should cap unbounded radii; got {}",
            passes,
        );
    }

    use super::blur_kernel_plan_with_downscale;

    #[test]
    fn pr5_small_radius_keeps_level_one() {
        let (level, _, _) = blur_kernel_plan_with_downscale(8.0);
        assert_eq!(level, 1, "small radii skip downscale");
        let (level, _, _) = blur_kernel_plan_with_downscale(28.0);
        assert_eq!(level, 1, "exactly at the cap stays at level 1");
    }

    #[test]
    fn pr5_medium_radius_picks_level_two() {
        let (level, _, _) = blur_kernel_plan_with_downscale(40.0);
        assert_eq!(level, 2, "radius 40 picks level 2");
    }

    #[test]
    fn pr5_large_radius_picks_higher_level() {
        let (level, _, _) = blur_kernel_plan_with_downscale(100.0);
        assert!(level >= 4, "radius 100 picks level ≥ 4, got {level}");
        let (level, _, _) = blur_kernel_plan_with_downscale(1000.0);
        assert!(level <= 8, "level capped at 8, got {level}");
    }

    #[test]
    fn pr5_passes_stay_unclipped_for_realistic_radii() {
        for &r in &[8.0_f32, 28.0, 40.0, 64.0, 100.0, 200.0, 224.0] {
            let (level, passes, _) = blur_kernel_plan_with_downscale(r);
            assert!(
                passes <= 50,
                "radius {r}: at level {level}, passes = {passes} exceeds MAX_PASSES"
            );
            if r <= 200.0 {
                assert!(
                    passes < 50,
                    "radius {r}: at level {level}, passes = {passes} should be below the 50-pass cap (downscale path has headroom)"
                );
            }
        }
    }
    #[test]
    fn huge_finite_radius_keeps_the_work_bounded() {
        let (level, passes, step) = blur_kernel_plan_with_downscale(f32::MAX);
        assert_eq!(level, 8);
        assert_eq!(passes, 50);
        assert!(step.is_finite());
    }
}

#[cfg(test)]
mod key_tests;
