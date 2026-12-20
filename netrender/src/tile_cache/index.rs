use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;

use crate::scene::{Scene, SceneOp};

use super::hash::{
    hash_aabb, hash_glyph_run, hash_gradient, hash_image, hash_pattern, hash_push_layer, hash_rect,
    hash_shape, hash_stroke,
};
use super::{
    world_aabb, world_aabb_glyph_run, world_aabb_gradient, world_aabb_image, world_aabb_rect,
    world_aabb_shape, world_aabb_stroke,
};

#[derive(Clone, Copy, Default)]
pub(super) struct TileGrid {
    pub tile_size: f32,
    pub n_cols: i32,
    pub n_rows: i32,
}

impl TileGrid {
    pub(super) fn new(tile_size: u32, n_cols: u32, n_rows: u32) -> Self {
        Self {
            tile_size: tile_size as f32,
            n_cols: n_cols as i32,
            n_rows: n_rows as i32,
        }
    }

    fn tile_count(&self) -> usize {
        self.n_cols.max(0) as usize * self.n_rows.max(0) as usize
    }

    fn bin_index(&self, col: i32, row: i32) -> Option<usize> {
        if col < 0 || row < 0 || col >= self.n_cols || row >= self.n_rows {
            return None;
        }
        Some((row * self.n_cols + col) as usize)
    }

    fn cover(&self, aabb: [f32; 4]) -> Option<(i32, i32, i32, i32)> {
        if self.n_cols <= 0 || self.n_rows <= 0 {
            return None;
        }
        if !aabb.iter().all(|v| v.is_finite()) {
            return Some((0, 0, self.n_cols - 1, self.n_rows - 1));
        }
        let t = self.tile_size;
        let col0 = (aabb[0] / t).floor().max(0.0) as i32;
        let row0 = (aabb[1] / t).floor().max(0.0) as i32;
        let col1 = ((aabb[2] / t).ceil() - 1.0).min((self.n_cols - 1) as f32) as i32;
        let row1 = ((aabb[3] / t).ceil() - 1.0).min((self.n_rows - 1) as f32) as i32;
        if col0 > col1 || row0 > row1 {
            return None;
        }
        Some((col0, row0, col1, row1))
    }
}

type Entry = (u32, u64);

#[derive(Default)]
pub(super) struct FrameIndex {
    grid: TileGrid,
    bins: Vec<Vec<Entry>>,
    global: Vec<Entry>,
    prefix: u64,
}

fn digest(aabb: [f32; 4], fields: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut h = DefaultHasher::new();
    hash_aabb(&mut h, aabb);
    fields(&mut h);
    h.finish()
}

impl FrameIndex {
    pub(super) fn build(&mut self, scene: &Scene, grid: TileGrid, broad_glyphs: bool) {
        self.grid = grid;
        self.bins.resize_with(grid.tile_count(), Vec::new);
        for bin in &mut self.bins {
            bin.clear();
        }
        self.global.clear();

        let mut prefix = DefaultHasher::new();
        prefix.write_u32(scene.root_alpha.to_bits());
        prefix.write_u8(scene.root_blend_mode as u8);
        self.prefix = prefix.finish();

        for (idx, op) in scene.ops.iter().enumerate() {
            let idx = idx as u32;
            let placed: Option<([f32; 4], u64)> = match op {
                SceneOp::Rect(r) => {
                    let aabb = world_aabb_rect(r, scene);
                    Some((aabb, digest(aabb, |h| hash_rect(h, r))))
                }
                SceneOp::Image(i) => {
                    let aabb = world_aabb_image(i, scene);
                    Some((aabb, digest(aabb, |h| hash_image(h, i))))
                }
                SceneOp::Pattern(p) => {
                    let aabb = world_aabb(p.extent, p.transform_id, scene);
                    Some((aabb, digest(aabb, |h| hash_pattern(h, p))))
                }
                SceneOp::Gradient(g) => {
                    let aabb = world_aabb_gradient(g, scene);
                    Some((aabb, digest(aabb, |h| hash_gradient(h, g))))
                }
                SceneOp::Stroke(s) => {
                    let aabb = world_aabb_stroke(s, scene);
                    Some((aabb, digest(aabb, |h| hash_stroke(h, s))))
                }
                SceneOp::BoxShadow(shadow) => shadow.clip.local_aabb().map(|bounds| {
                    let aabb = world_aabb(bounds, shadow.transform_id, scene);
                    (aabb, digest(aabb, |h| {
                        super::hash::hash_box_shadow(h, shadow);
                        for value in scene.transforms[shadow.transform_id as usize].m {
                            h.write_u32(value.to_bits());
                        }
                    }))
                }),
                SceneOp::Shape(s) => world_aabb_shape(s, scene)
                    .map(|aabb| (aabb, digest(aabb, |h| hash_shape(h, s)))),
                SceneOp::GlyphRun(r) => world_aabb_glyph_run(r, scene).map(|aabb| {
                    let aabb = if broad_glyphs {
                        [
                            f32::NEG_INFINITY,
                            f32::NEG_INFINITY,
                            f32::INFINITY,
                            f32::INFINITY,
                        ]
                    } else {
                        aabb
                    };
                    (aabb, digest(aabb, |h| hash_glyph_run(h, r)))
                }),

                SceneOp::PushLayer(layer) => {
                    let mut h = DefaultHasher::new();
                    hash_push_layer(&mut h, layer);
                    self.global.push((idx, h.finish()));
                    continue;
                }
                SceneOp::PopLayer => {
                    let mut h = DefaultHasher::new();
                    h.write_u8(0xFF);
                    self.global.push((idx, h.finish()));
                    continue;
                }

                SceneOp::Fragment(f) => {
                    let mut h = DefaultHasher::new();
                    h.write_u64(f.id);
                    h.write_u32(f.transform_id);
                    for v in scene.transforms[f.transform_id as usize].m {
                        h.write_u32(v.to_bits());
                    }
                    self.global.push((idx, h.finish()));
                    continue;
                }
            };

            let Some((aabb, entry)) = placed else {
                continue;
            };
            let Some((col0, row0, col1, row1)) = grid.cover(aabb) else {
                continue;
            };
            let non_finite_aabb = !aabb.iter().all(|value| value.is_finite());
            for row in row0..=row1 {
                let base = (row * grid.n_cols) as usize;
                for col in col0..=col1 {
                    if non_finite_aabb {
                        let tile_rect = [
                            (col * grid.tile_size as i32) as f32,
                            (row * grid.tile_size as i32) as f32,
                            ((col + 1) * grid.tile_size as i32) as f32,
                            ((row + 1) * grid.tile_size as i32) as f32,
                        ];
                        if !super::aabb_intersects(aabb, tile_rect) {
                            continue;
                        }
                    }
                    self.bins[base + col as usize].push((idx, entry));
                }
            }
        }
    }

    #[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
    pub(super) fn op_indices(&self, col: i32, row: i32) -> impl Iterator<Item = usize> + '_ {
        self.merged_entries(col, row)
            .map(|(index, _)| index as usize)
    }

    fn merged_entries(&self, col: i32, row: i32) -> impl Iterator<Item = Entry> + '_ {
        let bin: &[Entry] = self
            .grid
            .bin_index(col, row)
            .and_then(|i| self.bins.get(i))
            .map_or(&[], |v| v.as_slice());
        let mut i = 0usize;
        let mut j = 0usize;
        std::iter::from_fn(move || {
            if i >= bin.len() && j >= self.global.len() {
                return None;
            }
            let take_bin = match (bin.get(i), self.global.get(j)) {
                (Some(b), Some(g)) => b.0 < g.0,
                (Some(_), None) => true,
                _ => false,
            };
            if take_bin {
                let entry = bin[i];
                i += 1;
                Some(entry)
            } else {
                let entry = self.global[j];
                j += 1;
                Some(entry)
            }
        })
    }

    pub(super) fn tile_hash(&self, col: i32, row: i32) -> u64 {
        let mut h = DefaultHasher::new();
        h.write_u64(self.prefix);

        for (_, digest) in self.merged_entries(col, row) {
            h.write_u64(digest);
        }
        h.finish()
    }
}

#[cfg(test)]
mod tests;
