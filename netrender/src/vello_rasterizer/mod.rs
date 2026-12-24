use std::{borrow::Cow, collections::HashMap};

use peniko::kurbo::{Affine, Rect, RoundedRect, RoundedRectRadii};
use peniko::{self, Color, Fill, ImageAlphaType, ImageData, ImageFormat};

use crate::scene::{ImageKey, Scene, SceneOp, Transform};

mod emit;
mod emit_paint;
mod near_tile;
pub(crate) use emit::emit_push_layer;
pub(crate) use crate::scene::path_geometry::{build_bez_path, transform_to_affine};
use emit::{emit_box_shadow, emit_glyph_run, emit_rect, emit_shape, emit_stroke};
use emit_paint::{emit_gradient, emit_image, emit_pattern};
pub fn scene_to_vello(scene: &Scene) -> vello::Scene {
    scene_to_vello_with_overrides(scene, &HashMap::new())
}

pub fn scene_to_vello_with_overrides(
    scene: &Scene,
    image_overrides: &HashMap<ImageKey, ImageData>,
) -> vello::Scene {
    let empty = HashMap::new();
    let images = ImageLookup::new(&empty, &scene.image_sources, image_overrides);
    scene_to_vello_with_lookup(scene, &images)
}

pub fn scene_to_vello_with_cache(
    scene: &Scene,
    images: &HashMap<ImageKey, ImageData>,
) -> vello::Scene {
    let empty_sources = HashMap::new();
    let empty_overrides = HashMap::new();
    let images = ImageLookup::new(images, &empty_sources, &empty_overrides);
    scene_to_vello_with_lookup(scene, &images)
}

pub(crate) fn scene_to_vello_with_image_sources(
    scene: &Scene,
    cached: &HashMap<ImageKey, ImageData>,
    overrides: &HashMap<ImageKey, ImageData>,
) -> vello::Scene {
    let view = SceneView::from_scene(scene);
    scene_to_vello_with_view(&view, scene.ops.iter(), cached, overrides)
}

pub(crate) struct SceneView<'a> {
    pub(crate) viewport_width: u32,
    pub(crate) viewport_height: u32,
    pub(crate) transforms: Cow<'a, [Transform]>,
    pub(crate) fonts: Cow<'a, [crate::scene::FontBlob]>,
    pub(crate) image_sources: &'a HashMap<ImageKey, crate::scene::ImageData>,
    contours: near_tile::Contours,
}

impl<'a> SceneView<'a> {
    pub(crate) fn from_scene(scene: &'a Scene) -> Self {
        Self {
            viewport_width: scene.viewport_width,
            viewport_height: scene.viewport_height,
            transforms: Cow::Borrowed(&scene.transforms),
            fonts: Cow::Borrowed(&scene.fonts),
            image_sources: &scene.image_sources,
            contours: Default::default(),
        }
    }

    pub(crate) fn from_fragment(fragment: &'a crate::scene::SceneFragment) -> Self {
        let transforms = if fragment
            .transforms
            .first()
            .is_some_and(|t| t.m == Transform::IDENTITY.m)
        {
            Cow::Borrowed(fragment.transforms.as_slice())
        } else {
            let mut normalized = Vec::with_capacity(fragment.transforms.len().max(1));
            normalized.push(Transform::IDENTITY);
            normalized.extend(fragment.transforms.iter().skip(1).copied());
            Cow::Owned(normalized)
        };
        let fonts = if fragment
            .fonts
            .first()
            .is_some_and(crate::scene::is_sentinel_font)
        {
            Cow::Borrowed(fragment.fonts.as_slice())
        } else {
            let sentinel = Scene::new(1, 1).fonts[0].clone();
            let mut normalized = Vec::with_capacity(fragment.fonts.len().max(1));
            normalized.push(sentinel);
            normalized.extend(fragment.fonts.iter().skip(1).cloned());
            Cow::Owned(normalized)
        };
        Self {
            viewport_width: 1,
            viewport_height: 1,
            transforms,
            fonts,
            image_sources: &fragment.image_sources,
            contours: Default::default(),
        }
    }
}

pub(crate) fn scene_to_vello_with_view<'a>(
    view: &SceneView<'a>,
    ops: impl IntoIterator<Item = &'a SceneOp>,
    cached: &HashMap<ImageKey, ImageData>,
    overrides: &HashMap<ImageKey, ImageData>,
) -> vello::Scene {
    scene_to_vello_with_inputs(view, ops, cached, view.image_sources, overrides, None)
}

pub(crate) fn scene_to_vello_with_tile<'a>(
    view: &SceneView<'a>,
    ops: impl IntoIterator<Item = &'a SceneOp>,
    cached: &HashMap<ImageKey, ImageData>,
    overrides: &HashMap<ImageKey, ImageData>,
    tile: Option<([f32; 4], f32)>,
) -> vello::Scene {
    scene_to_vello_with_inputs(view, ops, cached, view.image_sources, overrides, tile)
}

fn scene_to_vello_with_inputs<'a>(
    view: &SceneView<'a>,
    ops: impl IntoIterator<Item = &'a SceneOp>,
    cached: &HashMap<ImageKey, ImageData>,
    sources: &'a HashMap<ImageKey, crate::scene::ImageData>,
    overrides: &HashMap<ImageKey, ImageData>,
    tile: Option<([f32; 4], f32)>,
) -> vello::Scene {
    let images = ImageLookup::new(cached, sources, overrides);
    let mut vscene = vello::Scene::new();

    let mut layer_depth: u32 = 0;
    let mut missing_images: Vec<ImageKey> = Vec::new();
    for op in ops {
        match op {
            SceneOp::Rect(rect) => emit_rect(&mut vscene, rect, view.transforms.as_ref()),
            SceneOp::Stroke(stroke) => emit_stroke(&mut vscene, stroke, view.transforms.as_ref()),
            SceneOp::Gradient(gradient) => {
                emit_gradient(&mut vscene, gradient, view.transforms.as_ref())
            }
            SceneOp::Image(image) => {
                if let Some(key) = emit_image(&mut vscene, image, view.transforms.as_ref(), &images)
                {
                    missing_images.push(key);
                }
            }
            SceneOp::Pattern(pattern) => {
                if let Some(key) =
                    emit_pattern(&mut vscene, pattern, view.transforms.as_ref(), &images)
                {
                    missing_images.push(key);
                }
            }
            SceneOp::BoxShadow(shadow) => emit_box_shadow(&mut vscene, shadow, &view.transforms),
            SceneOp::Shape(shape) => emit_shape(&mut vscene, shape, view, tile),
            SceneOp::GlyphRun(run) => emit_glyph_run(
                &mut vscene,
                run,
                view.fonts.as_ref(),
                view.transforms.as_ref(),
                tile,
            ),
            SceneOp::PushLayer(layer) => {
                emit_push_layer(
                    &mut vscene,
                    layer,
                    view.transforms.as_ref(),
                    view.viewport_width,
                    view.viewport_height,
                );
                layer_depth += 1;
            }
            SceneOp::PopLayer => {
                debug_assert!(
                    layer_depth > 0,
                    "SceneOp::PopLayer with no matching PushLayer"
                );
                if layer_depth > 0 {
                    vscene.pop_layer();
                    layer_depth -= 1;
                }
            }
            SceneOp::Fragment(f) => {
                log::warn!(
                    "scene_to_vello: SceneOp::Fragment(id={}) has no registry here; skipped \
                     (use the tile rasterizer path for retained fragments)",
                    f.id
                );
            }
        }
    }
    if !missing_images.is_empty() {
        let unique: std::collections::HashSet<_> = missing_images.iter().copied().collect();
        log::warn!(
            "scene_to_vello: {} image/pattern op(s) referenced {} unregistered image key(s) \
             and were skipped (up to {} image lookup entries were available). Keys >= {:#x} are unbuilt box-shadow \
             masks; lower keys are content images with no registered source. Missing: {:?}",
            missing_images.len(),
            unique.len(),
            images.source_count_upper_bound(),
            0xFFFF_0000_0000_0000u64,
            unique,
        );
    }
    debug_assert_eq!(
        layer_depth, 0,
        "Scene ended with {} unclosed PushLayer(s)",
        layer_depth,
    );

    vscene
}

pub(crate) fn ensure_classic_draw_stream(scene: &mut vello::Scene) {
    if scene.encoding().draw_tags.is_empty() {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::TRANSPARENT,
            None,
            &Rect::new(0.0, 0.0, 1.0, 1.0),
        );
    }
}

fn scene_to_vello_with_lookup(scene: &Scene, images: &ImageLookup<'_>) -> vello::Scene {
    let view = SceneView::from_scene(scene);
    let mut lowered = scene_to_vello_with_inputs(
        &view,
        scene.ops.iter(),
        images.cached,
        images.sources,
        images.overrides,
        None,
    );
    ensure_classic_draw_stream(&mut lowered);
    lowered
}

pub struct VelloRasterizer {
    image_data: CpuImageCache,
    image_overrides: HashMap<ImageKey, ImageData>,
}

impl VelloRasterizer {
    pub fn new() -> Self {
        Self {
            image_data: CpuImageCache::default(),
            image_overrides: HashMap::new(),
        }
    }

    pub fn cached_image_count(&self) -> usize {
        self.image_data.len()
    }

    pub fn cached_image_blob_id(&self, key: ImageKey) -> Option<u64> {
        self.image_data.entries().get(&key).map(|img| img.data.id())
    }

    pub fn register_texture(&mut self, key: ImageKey, image: ImageData) {
        self.image_overrides.insert(key, image);
    }

    pub fn unregister_texture(&mut self, key: ImageKey) -> Option<ImageData> {
        self.image_overrides.remove(&key)
    }

    pub fn scene_to_vello(&mut self, scene: &Scene) -> vello::Scene {
        let _ = self.image_data.refresh(scene);
        let mut lowered = scene_to_vello_with_image_sources(
            scene,
            self.image_data.entries(),
            &self.image_overrides,
        );
        ensure_classic_draw_stream(&mut lowered);
        lowered
    }
}

impl Default for VelloRasterizer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
pub(crate) struct CpuImageCache {
    entries: HashMap<ImageKey, ImageData>,
}

impl CpuImageCache {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(crate) fn entries(&self) -> &HashMap<ImageKey, ImageData> {
        &self.entries
    }
    pub(crate) fn refresh(&mut self, scene: &Scene) -> Vec<ImageKey> {
        let mut replaced = Vec::new();
        for (key, data) in &scene.image_sources {
            match self.entries.entry(*key) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(convert_image_source(data));
                }
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    let held = slot.get();
                    if held.data.id() != data.data.id()
                        || (held.width, held.height) != (data.width, data.height)
                    {
                        slot.insert(convert_image_source(data));
                        replaced.push(*key);
                    }
                }
            }
        }
        self.entries
            .retain(|key, _| scene.image_sources.contains_key(key));
        replaced
    }
}

pub(crate) struct ImageLookup<'a> {
    cached: &'a HashMap<ImageKey, ImageData>,
    sources: &'a HashMap<ImageKey, crate::scene::ImageData>,
    overrides: &'a HashMap<ImageKey, ImageData>,
}
impl<'a> ImageLookup<'a> {
    fn new(
        cached: &'a HashMap<ImageKey, ImageData>,
        sources: &'a HashMap<ImageKey, crate::scene::ImageData>,
        overrides: &'a HashMap<ImageKey, ImageData>,
    ) -> Self {
        Self {
            cached,
            sources,
            overrides,
        }
    }
    pub(crate) fn get(&self, key: &ImageKey) -> Option<Cow<'_, ImageData>> {
        if let Some(image) = self.overrides.get(key).or_else(|| self.cached.get(key)) {
            return Some(Cow::Borrowed(image));
        }
        self.sources
            .get(key)
            .map(|data| Cow::Owned(convert_image_source(data)))
    }
    fn source_count_upper_bound(&self) -> usize {
        self.sources.len() + self.cached.len() + self.overrides.len()
    }
}

fn convert_image_source(data: &crate::scene::ImageData) -> ImageData {
    ImageData {
        data: data.data.clone(),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: data.width,
        height: data.height,
    }
}

fn push_clip_layer(vscene: &mut vello::Scene, clip_rect: [f32; 4], radii: [f32; 4]) {
    let rect = Rect::new(
        clip_rect[0] as f64,
        clip_rect[1] as f64,
        clip_rect[2] as f64,
        clip_rect[3] as f64,
    );
    let any_radius = radii.iter().any(|&r| r > 0.0);
    if any_radius {
        let rrect = RoundedRect::from_rect(
            rect,
            RoundedRectRadii::new(
                radii[0] as f64,
                radii[1] as f64,
                radii[2] as f64,
                radii[3] as f64,
            ),
        );
        vscene.push_layer(
            Fill::NonZero,
            peniko::Mix::Normal,
            1.0,
            Affine::IDENTITY,
            &rrect,
        );
    } else {
        vscene.push_layer(
            Fill::NonZero,
            peniko::Mix::Normal,
            1.0,
            Affine::IDENTITY,
            &rect,
        );
    }
}

fn unpremultiply_color(c: [f32; 4]) -> Color {
    let a = c[3];
    if a > 0.0 {
        Color::from_rgba8(
            (c[0] / a * 255.0).round().clamp(0.0, 255.0) as u8,
            (c[1] / a * 255.0).round().clamp(0.0, 255.0) as u8,
            (c[2] / a * 255.0).round().clamp(0.0, 255.0) as u8,
            (a * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    } else {
        Color::from_rgba8(0, 0, 0, 0)
    }
}

#[cfg(test)]
mod borrowed_view_tests {
    use super::*;
    use crate::scene::SceneFragment;

    #[test]
    fn valid_fragment_palettes_are_borrowed_and_local_ids_stay_local() {
        let mut fragment = SceneFragment::new();
        fragment.push_transform(Transform::translate_2d(7.0, 11.0));
        let view = SceneView::from_fragment(&fragment);

        assert!(std::ptr::eq(
            view.transforms.as_ptr(),
            fragment.transforms.as_ptr()
        ));
        assert!(std::ptr::eq(view.fonts.as_ptr(), fragment.fonts.as_ptr()));
        assert_eq!(view.transforms[1].m, Transform::translate_2d(7.0, 11.0).m);
        assert_eq!((view.viewport_width, view.viewport_height), (1, 1));
    }

    #[test]
    fn malformed_fragment_slot_zero_keeps_append_fragment_defaults() {
        let mut fragment = SceneFragment::new();
        fragment.transforms[0] = Transform::translate_2d(70.0, 90.0);
        fragment.fonts.clear();

        let view = SceneView::from_fragment(&fragment);
        assert_eq!(view.transforms[0].m, Transform::IDENTITY.m);
        assert_eq!(view.fonts[0].index, 0);
        assert!(crate::scene::is_sentinel_font(&view.fonts[0]));
    }
}
