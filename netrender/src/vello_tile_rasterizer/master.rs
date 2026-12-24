use vello::{
    Renderer,
    kurbo::{Affine, Rect},
    peniko::{BlendMode, Brush, Color, Compose, Fill, Mix},
};

use crate::scene::{ImageKey, Scene, SceneBlendMode, SceneOp};
use crate::tile_cache::TileCache;

use super::{MasterEntry, VelloTileRasterizer};

pub(super) fn map_blend_mode(b: SceneBlendMode) -> BlendMode {
    let mix = match b {
        SceneBlendMode::Normal => Mix::Normal,
        SceneBlendMode::Multiply => Mix::Multiply,
        SceneBlendMode::Screen => Mix::Screen,
        SceneBlendMode::Overlay => Mix::Overlay,
        SceneBlendMode::Darken => Mix::Darken,
        SceneBlendMode::Lighten => Mix::Lighten,
    };
    BlendMode::new(mix, Compose::SrcOver)
}

impl VelloTileRasterizer {
    pub(super) fn ensure_master_texture(
        &mut self,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) {
        let needs_realloc = match &self.master_pool {
            Some(e) => e.width != width || e.height != height || e.format != format,
            None => true,
        };
        if !needs_realloc {
            return;
        }

        let texture = self
            .handles
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("netrender path-b' master"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
        self.master_pool = Some(MasterEntry {
            width,
            height,
            format,
            texture,
        });
        self.master_allocations += 1;
    }

    pub fn compose_into(
        &mut self,
        scene: &Scene,
        tile_cache: &mut TileCache,
        master: &mut vello::Scene,
        transform: Affine,
    ) {
        use crate::profiling::{FrameTimings, Span};
        let total_span = Span::start("total");
        let mut timings = FrameTimings::empty();

        let mut tile_scenes = std::mem::take(&mut self.tile_scenes);
        let local_master =
            self.build_master_scene_timed(scene, tile_cache, &mut tile_scenes, &mut timings, None);
        self.tile_scenes = tile_scenes;

        let append_span = Span::start("master_append");
        let xform = if transform == Affine::IDENTITY {
            None
        } else {
            Some(transform)
        };
        master.append(&local_master, xform);
        super::ensure_classic_draw_stream(master);
        append_span.stop_recording(&mut timings);

        timings.total = total_span.stop();
        self.last_timings = Some(timings);
    }

    pub(super) fn build_master_scene_timed(
        &mut self,
        scene: &Scene,
        tile_cache: &mut TileCache,
        tile_scenes: &mut std::collections::HashMap<crate::tile_cache::TileCoord, vello::Scene>,
        timings: &mut crate::profiling::FrameTimings,
        glyph_scale: Option<f32>,
    ) -> vello::Scene {
        use crate::profiling::Span;

        if super::retained::has_fragments(scene) {
            return self.build_master_scene_fragments(scene, timings);
        }

        let glyph_scale = glyph_scale.filter(|_| !scene.ops.iter().any(|op| {
            matches!(op, SceneOp::PushLayer(layer) if !layer.filters.is_empty() || layer.backdrop_filter.is_some())
        }));
        let key = glyph_scale.map(f32::to_bits);
        if tile_cache.glyph_scale != Some(key) {
            tile_cache.clear();
            tile_scenes.clear();
            tile_cache.glyph_scale = Some(key);
        }
        let refresh_span = Span::start("refresh_image_data");
        let replaced_images = self.refresh_image_data(scene);
        refresh_span.stop_recording(timings);

        let viewport = [scene.viewport_width, scene.viewport_height];
        self.drew_whole = !self.dirty_overlay_enabled && self.motion.draws_whole(viewport);
        if self.drew_whole {
            let whole_span = Span::start("whole_scene");
            let master = self.lower_whole(scene, glyph_scale);
            whole_span.stop_recording(timings);
            self.last_dirty_count = viewport
                .map(|side| side.div_ceil(tile_cache.tile_size()) as usize)
                .iter()
                .product();
            self.last_dirty_tiles.clear();
            tile_cache.clear();
            tile_scenes.clear();
            return master;
        }

        let invalidate_span = Span::start("tile_invalidate");
        let mut dirty = tile_cache.invalidate(scene);
        if !replaced_images.is_empty() {
            for coord in tile_cache.tiles_drawing_images(scene, &replaced_images) {
                if !dirty.contains(&coord) {
                    dirty.push(coord);
                }
            }
        }
        invalidate_span.stop_recording(timings);
        self.last_dirty_count = dirty.len();
        self.last_dirty_tiles = dirty.clone();
        self.motion.record(dirty.len(), tile_cache.tile_count());

        let rebuild_span = Span::start("dirty_tile_rebuild");
        let view = crate::vello_rasterizer::SceneView::from_scene(scene);
        for &coord in &dirty {
            let ops = filter_scene_to_tile_indices(scene, tile_cache.op_indices(coord));
            let tile_scene = crate::vello_rasterizer::scene_to_vello_with_tile(
                &view,
                ops.iter().copied(),
                self.image_data.entries(),
                &self.image_overrides,
                tile_cache.tile_world_rect(coord).zip(glyph_scale),
            );
            tile_scenes.insert(coord, tile_scene);
        }

        tile_scenes.retain(|coord, _| tile_cache.tile_world_rect(*coord).is_some());
        rebuild_span.stop_recording(timings);

        let compose_span = Span::start("master_compose");
        let master = self.compose_master(tile_cache, scene, tile_scenes);
        compose_span.stop_recording(timings);
        master
    }

    fn lower_whole(&self, scene: &Scene, glyph_scale: Option<f32>) -> vello::Scene {
        let mut ops = crate::tile_cache::ops_in_view(scene);
        prune_empty_tile_layer_refs(&mut ops);
        let bounds = [
            0.0,
            0.0,
            scene.viewport_width as f32,
            scene.viewport_height as f32,
        ];
        let drawn = crate::vello_rasterizer::scene_to_vello_with_tile(
            &crate::vello_rasterizer::SceneView::from_scene(scene),
            ops.iter().copied(),
            self.image_data.entries(),
            &self.image_overrides,
            glyph_scale.map(|scale| (bounds, scale)),
        );
        let Some(mut master) = root_layer(scene) else {
            return drawn;
        };
        master.append(&drawn, None);
        master.pop_layer();
        master
    }

    pub(super) fn refresh_image_data(&mut self, scene: &Scene) -> Vec<crate::scene::ImageKey> {
        let replaced = self.image_data.refresh(scene);
        if !replaced.is_empty() {
            self.retained.invalidate_image_override_cache(&replaced);
        }
        replaced
    }

    pub fn cached_image_blob_id(&self, key: ImageKey) -> Option<u64> {
        self.image_data.entries().get(&key).map(|img| img.data.id())
    }

    fn compose_master(
        &self,
        tile_cache: &TileCache,
        scene: &Scene,
        tile_scenes: &std::collections::HashMap<crate::tile_cache::TileCoord, vello::Scene>,
    ) -> vello::Scene {
        let root = root_layer(scene);
        let needs_root_layer = root.is_some();
        let mut master = root.unwrap_or_default();

        let mut ordered_tiles: Vec<_> = tile_scenes.iter().collect();
        ordered_tiles.sort_unstable_by_key(|(coord, _)| (coord.1, coord.0));
        for (coord, tile_scene) in ordered_tiles {
            let Some(world_rect) = tile_cache.tile_world_rect(*coord) else {
                continue;
            };
            let clip = Rect::new(
                world_rect[0] as f64,
                world_rect[1] as f64,
                world_rect[2] as f64,
                world_rect[3] as f64,
            );
            master.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &clip);
            master.append(tile_scene, None);
            master.pop_layer();
        }

        if needs_root_layer {
            master.pop_layer();
        }

        if self.dirty_overlay_enabled {
            self.paint_dirty_overlay(&mut master, tile_cache);
        }

        log::debug!(target: "netrender::tile_scopes",
            "master_clip_records={};cached_tiles={}",
            master.encoding().n_clips, tile_scenes.len());
        master
    }

    fn paint_dirty_overlay(&self, master: &mut vello::Scene, tile_cache: &TileCache) {
        const OVERLAY_PEAK_ALPHA: f32 = 0.4;

        let recent = tile_cache.recent_dirty_tiles(self.dirty_overlay_window_frames as u64);
        if recent.is_empty() {
            return;
        }
        for (rect, age_frac) in recent {
            let alpha = OVERLAY_PEAK_ALPHA * (1.0 - age_frac);
            let alpha_u8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if alpha_u8 == 0 {
                continue;
            }
            let color = Color::from_rgba8(255, 0, 0, alpha_u8);
            let shape = Rect::new(
                rect[0] as f64,
                rect[1] as f64,
                rect[2] as f64,
                rect[3] as f64,
            );
            master.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                &Brush::Solid(color),
                None,
                &shape,
            );
        }
    }

    pub fn vello_renderer_mut(&mut self) -> &mut Renderer {
        &mut self.vello_renderer
    }
}

/// A scene with its whole-page fade or blend already open, when it has one.
fn root_layer(scene: &Scene) -> Option<vello::Scene> {
    let alpha = scene.root_alpha.clamp(0.0, 1.0);
    let blend = map_blend_mode(scene.root_blend_mode);
    if alpha >= 1.0 && blend.mix == Mix::Normal {
        return None;
    }
    let viewport = Rect::new(
        0.0,
        0.0,
        scene.viewport_width as f64,
        scene.viewport_height as f64,
    );
    let mut master = vello::Scene::new();
    master.push_layer(Fill::NonZero, blend, alpha, Affine::IDENTITY, &viewport);
    Some(master)
}

fn filter_scene_to_tile_indices<'a>(
    scene: &'a Scene,
    op_indices: impl Iterator<Item = usize>,
) -> Vec<&'a SceneOp> {
    let mut filtered: Vec<_> = op_indices
        .map(|index| {
            scene
                .ops
                .get(index)
                .expect("tile index must refer to an op in the current scene")
        })
        .collect();
    prune_empty_tile_layer_refs(&mut filtered);
    filtered
}

fn prune_empty_tile_layer_refs(ops: &mut Vec<&SceneOp>) {
    use crate::scene::SceneCompose;

    let mut keep = vec![true; ops.len()];
    let mut stack: Vec<(usize, bool)> = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        match op {
            SceneOp::PushLayer(_) => stack.push((index, false)),
            SceneOp::PopLayer => {
                let Some((start, has_content)) = stack.pop() else {
                    return;
                };
                let SceneOp::PushLayer(layer) = ops[start] else {
                    unreachable!();
                };
                let harmless = layer.compose == SceneCompose::SrcOver
                    && layer.blend_mode == SceneBlendMode::Normal
                    && layer.backdrop_filter.is_none()
                    && layer.filters.is_empty()
                    && layer.alpha.is_finite()
                    && (0.0..=1.0).contains(&layer.alpha);
                if !has_content && harmless {
                    keep[start] = false;
                    keep[index] = false;
                } else if let Some((_, parent_content)) = stack.last_mut() {
                    *parent_content = true;
                }
            }
            _ => {
                if let Some((_, has_content)) = stack.last_mut() {
                    *has_content = true;
                }
            }
        }
    }
    if !stack.is_empty() {
        return;
    }
    let mut index = 0;
    ops.retain(|_| {
        let retain = keep[index];
        index += 1;
        retain
    });
}

#[cfg(test)]
mod empty_tile_layers_tests {
    use super::*;
    use crate::scene::{SceneClip, SceneFilter, SceneLayer};
    use crate::tile_cache::TileCache;

    fn filter_tile_with_index(scene: &Scene, coord: crate::tile_cache::TileCoord) -> Vec<&SceneOp> {
        const TILE_SIZE: u32 = 64;
        let mut cache = TileCache::new(TILE_SIZE);
        cache.invalidate(scene);
        filter_scene_to_tile_indices(scene, cache.op_indices(coord))
    }

    #[test]
    fn spatially_filtered_empty_nested_scopes_are_removed() {
        let mut scene = Scene::new(128, 128);
        scene.push_layer(SceneLayer::alpha(0.5));
        scene.push_layer(SceneLayer::clip(SceneClip::Rect {
            rect: [64.0, 64.0, 128.0, 128.0],
            radii: [4.0; 4],
        }));
        scene.push_rect(70.0, 70.0, 90.0, 90.0, [1.0; 4]);
        scene.pop_layer();
        scene.pop_layer();
        let filtered = filter_tile_with_index(&scene, (0, 0));
        assert!(filtered.is_empty());
        assert_eq!(scene.ops.len(), 5);
    }

    #[test]
    fn retained_draw_preserves_nested_clip_alpha_and_painter_order() {
        let mut scene = Scene::new(128, 128);
        scene.push_layer(SceneLayer::alpha(0.5));
        scene.push_layer(SceneLayer::clip(SceneClip::Rect {
            rect: [0.0, 0.0, 128.0, 128.0],
            radii: [4.0; 4],
        }));
        scene.push_rect(1.0, 1.0, 9.0, 9.0, [1.0; 4]);
        scene.pop_layer();
        scene.pop_layer();
        let filtered = filter_tile_with_index(&scene, (0, 0));
        assert_eq!(filtered.len(), 5);
        let SceneOp::PushLayer(layer) = filtered[0] else {
            panic!()
        };
        assert_eq!(layer.alpha, 0.5);
        assert!(
            matches!(filtered[1], SceneOp::PushLayer(SceneLayer { clip: SceneClip::Rect { radii, .. }, .. }) if *radii == [4.0; 4])
        );
        assert!(matches!(filtered[2], SceneOp::Rect(_)));
    }

    #[test]
    fn empty_masks_filters_backdrops_and_blends_keep_parent_scopes() {
        let mut effects = vec![SceneLayer::alpha_mask()];
        let mut backdrop = SceneLayer::alpha(1.0);
        backdrop.backdrop_filter = Some(SceneFilter::Blur(2.0));
        effects.push(backdrop);
        let mut filtered = SceneLayer::alpha(1.0);
        filtered.filters.push(SceneFilter::Invert(1.0));
        effects.push(filtered);
        let mut blend = SceneLayer::alpha(1.0);
        blend.blend_mode = SceneBlendMode::Multiply;
        effects.push(blend);
        for effect in effects {
            let owned_ops = vec![
                SceneOp::PushLayer(SceneLayer::alpha(0.5)),
                SceneOp::PushLayer(effect),
                SceneOp::PopLayer,
                SceneOp::PopLayer,
            ];
            let mut ops: Vec<_> = owned_ops.iter().collect();
            prune_empty_tile_layer_refs(&mut ops);
            assert_eq!(ops.len(), 4);
        }
    }

    #[test]
    fn malformed_scopes_are_not_rewritten() {
        for ops in [
            vec![SceneOp::PushLayer(SceneLayer::alpha(1.0))],
            vec![
                SceneOp::PushLayer(SceneLayer::alpha(1.0)),
                SceneOp::PopLayer,
                SceneOp::PopLayer,
            ],
        ] {
            let original_len = ops.len();
            let mut ops: Vec<_> = ops.iter().collect();
            prune_empty_tile_layer_refs(&mut ops);
            assert_eq!(ops.len(), original_len);
        }
    }

    #[test]
    fn indexed_lowering_view_borrows_scene_palettes_and_ops() {
        let mut scene = Scene::new(128, 128);
        scene.push_rect(1.0, 1.0, 9.0, 9.0, [1.0; 4]);
        let view = crate::vello_rasterizer::SceneView::from_scene(&scene);
        let selected = filter_tile_with_index(&scene, (0, 0));
        assert!(std::ptr::eq(
            view.transforms.as_ptr(),
            scene.transforms.as_ptr()
        ));
        assert!(std::ptr::eq(view.fonts.as_ptr(), scene.fonts.as_ptr()));
        assert!(std::ptr::eq(selected[0], &scene.ops[0]));
    }
}

#[cfg(test)]
#[path = "glyph_tests.rs"]
mod glyph_tests;

#[cfg(test)]
#[path = "path_tests.rs"]
mod path_tests;

#[cfg(test)]
#[path = "tile_test_support.rs"]
mod tile_test_support;
