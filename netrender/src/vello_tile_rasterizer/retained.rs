use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::Hasher;

use peniko::kurbo::{Affine, Rect};
use peniko::{Fill, Mix};

use crate::scene::{FragmentId, ImageKey, Scene, SceneFragment, SceneOp, Transform};
use crate::tile_cache::op_hash;
use crate::vello_rasterizer::{
    SceneView, emit_push_layer, scene_to_vello_with_view, transform_to_affine,
};

use super::VelloTileRasterizer;

pub(super) struct RetainedFragment {
    generation: u64,
    fragment: SceneFragment,
    lowered: Option<vello::Scene>,
}

#[derive(Default)]
pub(crate) struct RetainedState {
    fragments: HashMap<FragmentId, RetainedFragment>,
    next_id: FragmentId,
    cached_master: Option<(u64, vello::Scene)>,
    lower_count: u64,
    master_hits: u64,
}

impl RetainedState {
    pub(crate) fn invalidate_image_override_cache(&mut self, keys: &[ImageKey]) {
        self.cached_master = None;
        for fragment in self.fragments.values_mut() {
            let affected = fragment.fragment.ops.iter().any(|op| match op {
                SceneOp::Image(image) => keys.contains(&image.key),
                SceneOp::Pattern(pattern) => keys.contains(&pattern.tile),
                _ => false,
            });
            if affected {
                fragment.lowered = None;
            }
        }
    }

    pub(crate) fn register(&mut self, fragment: SceneFragment) -> FragmentId {
        let id = self.next_id;
        self.next_id += 1;
        self.fragments.insert(
            id,
            RetainedFragment {
                generation: 0,
                fragment,
                lowered: None,
            },
        );
        id
    }

    pub(crate) fn update(&mut self, id: FragmentId, fragment: SceneFragment) -> bool {
        match self.fragments.get_mut(&id) {
            Some(r) => {
                r.generation += 1;
                r.fragment = fragment;
                r.lowered = None;
                self.cached_master = None;
                true
            }
            None => false,
        }
    }

    pub(crate) fn contains(&self, id: FragmentId) -> bool {
        self.fragments.contains_key(&id)
    }

    pub(crate) fn remove(&mut self, id: FragmentId) -> bool {
        let removed = self.fragments.remove(&id).is_some();
        if removed {
            self.cached_master = None;
        }
        removed
    }

    pub(crate) fn lower_count(&self) -> u64 {
        self.lower_count
    }

    pub(crate) fn master_hits(&self) -> u64 {
        self.master_hits
    }
}

pub(super) fn has_fragments(scene: &Scene) -> bool {
    scene
        .ops
        .iter()
        .any(|op| matches!(op, SceneOp::Fragment(_)))
}

fn frame_signature(scene: &Scene, state: &RetainedState) -> u64 {
    let mut h = DefaultHasher::new();
    h.write_u32(scene.viewport_width);
    h.write_u32(scene.viewport_height);
    h.write_u32(scene.root_alpha.to_bits());
    h.write_u8(scene.root_blend_mode as u8);

    for op in &scene.ops {
        match op {
            SceneOp::Fragment(f) => {
                h.write_u8(0xF0);
                h.write_u64(f.id);
                let generation = state
                    .fragments
                    .get(&f.id)
                    .map_or(u64::MAX, |r| r.generation);
                h.write_u64(generation);
                hash_matrix(&mut h, &scene.transforms[f.transform_id as usize]);
            }
            other => {
                h.write_u8(0x0D);
                op_hash::hash_op_fields(&mut h, other);
                if let Some(tid) = op_hash::op_transform_id(other) {
                    hash_matrix(&mut h, &scene.transforms[tid as usize]);
                }
            }
        }
    }

    let mut keys: Vec<_> = scene.image_sources.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        h.write_u64(k);
    }
    h.finish()
}

fn hash_matrix(h: &mut DefaultHasher, t: &Transform) {
    for v in t.m {
        h.write_u32(v.to_bits());
    }
}

struct Run<'a> {
    view: SceneView<'a>,
    ops: Vec<&'a SceneOp>,
    is_empty: bool,
}

impl<'a> Run<'a> {
    fn new(parent: &'a Scene) -> Self {
        Self {
            view: SceneView::from_scene(parent),
            ops: Vec::new(),
            is_empty: true,
        }
    }

    fn push(&mut self, op: &'a SceneOp) {
        self.ops.push(op);
        self.is_empty = false;
    }

    fn flush_into(
        &mut self,
        master: &mut vello::Scene,
        cached_images: &HashMap<u64, peniko::ImageData>,
        overrides: &HashMap<u64, peniko::ImageData>,
    ) {
        if self.is_empty {
            return;
        }
        let sub = scene_to_vello_with_view(
            &self.view,
            self.ops.iter().copied(),
            cached_images,
            overrides,
        );
        master.append(&sub, None);
        self.ops.clear();
        self.is_empty = true;
    }
}

impl VelloTileRasterizer {
    pub(super) fn build_master_scene_fragments(
        &mut self,
        scene: &Scene,
        timings: &mut crate::profiling::FrameTimings,
    ) -> vello::Scene {
        use crate::profiling::Span;

        self.refresh_image_data(scene);

        let sig_span = Span::start("fragment_signature");
        let signature = frame_signature(scene, &self.retained);
        sig_span.stop_recording(timings);

        if let Some((cached_sig, cached)) = &self.retained.cached_master {
            if *cached_sig == signature {
                self.retained.master_hits += 1;
                self.last_dirty_count = 0;
                self.last_dirty_tiles.clear();
                let hit_span = Span::start("master_compose");
                let master = cached.clone();
                hit_span.stop_recording(timings);
                return master;
            }
        }

        let compose_span = Span::start("master_compose");
        let (master, relowered) = self.lower_scene_with_fragments(scene);
        compose_span.stop_recording(timings);

        self.last_dirty_count = relowered as usize;
        self.last_dirty_tiles.clear();
        self.retained.cached_master = Some((signature, master.clone()));
        master
    }

    pub(super) fn lower_scene_with_fragments(&mut self, scene: &Scene) -> (vello::Scene, u64) {
        let mut master = vello::Scene::new();

        let scene_alpha = scene.root_alpha.clamp(0.0, 1.0);
        let scene_blend = super::master::map_blend_mode(scene.root_blend_mode);
        let needs_root_layer = scene_alpha < 1.0 || scene_blend.mix != Mix::Normal;
        if needs_root_layer {
            let viewport = Rect::new(
                0.0,
                0.0,
                scene.viewport_width as f64,
                scene.viewport_height as f64,
            );
            master.push_layer(
                Fill::NonZero,
                scene_blend,
                scene_alpha,
                Affine::IDENTITY,
                &viewport,
            );
        }

        let mut run = Run::new(scene);
        let mut layer_depth: u32 = 0;
        let mut relowered: u64 = 0;

        for op in &scene.ops {
            match op {
                SceneOp::Fragment(f) => {
                    let Some(retained) = self.retained.fragments.get(&f.id) else {
                        log::warn!(
                            "fragment path: placed FragmentId {} is not registered; skipped",
                            f.id
                        );
                        continue;
                    };
                    run.flush_into(
                        &mut master,
                        self.image_data.entries(),
                        &self.image_overrides,
                    );
                    if retained.lowered.is_none() {
                        let view = SceneView::from_fragment(&retained.fragment);
                        let lowered = scene_to_vello_with_view(
                            &view,
                            retained.fragment.ops.iter(),
                            self.image_data.entries(),
                            &self.image_overrides,
                        );
                        let r = self.retained.fragments.get_mut(&f.id).unwrap();
                        r.lowered = Some(lowered);
                        self.retained.lower_count += 1;
                        relowered += 1;
                    }
                    let r = &self.retained.fragments[&f.id];
                    let affine = transform_to_affine(&scene.transforms[f.transform_id as usize]);
                    master.append(r.lowered.as_ref().unwrap(), Some(affine));
                }
                SceneOp::PushLayer(layer) => {
                    run.flush_into(
                        &mut master,
                        self.image_data.entries(),
                        &self.image_overrides,
                    );
                    emit_push_layer(
                        &mut master,
                        layer,
                        &scene.transforms,
                        scene.viewport_width,
                        scene.viewport_height,
                    );
                    layer_depth += 1;
                }
                SceneOp::PopLayer => {
                    debug_assert!(
                        layer_depth > 0,
                        "SceneOp::PopLayer with no matching PushLayer"
                    );
                    if layer_depth > 0 {
                        run.flush_into(
                            &mut master,
                            self.image_data.entries(),
                            &self.image_overrides,
                        );
                        master.pop_layer();
                        layer_depth -= 1;
                    }
                }
                other => run.push(other),
            }
        }
        run.flush_into(
            &mut master,
            self.image_data.entries(),
            &self.image_overrides,
        );

        debug_assert_eq!(layer_depth, 0, "Scene ended with unclosed PushLayer(s)");
        for _ in 0..layer_depth {
            master.pop_layer();
        }

        if needs_root_layer {
            master.pop_layer();
        }

        (master, relowered)
    }
}
