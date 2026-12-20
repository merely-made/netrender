use std::collections::HashMap;

pub use netrender_device::GradientKind;
pub use netrender_device::SurfaceKey;

mod build;
mod debug;
mod elements;
mod fragment;
mod geometry;
pub(crate) mod path_geometry;

pub use elements::*;
pub use fragment::*;
pub use geometry::*;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Scene {
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub ops: Vec<SceneOp>,
    pub fonts: Vec<FontBlob>,
    pub root_alpha: f32,
    pub root_blend_mode: SceneBlendMode,
    pub transforms: Vec<Transform>,
    #[cfg_attr(feature = "serde", serde(with = "image_sources_serde"))]
    pub image_sources: HashMap<ImageKey, ImageData>,
    pub compositor_surfaces: Vec<CompositorSurface>,
}

const SENTINEL_FONT_BLOB_ID: u64 = u64::MAX;

fn sentinel_blob() -> peniko::Blob<u8> {
    use std::sync::Arc;
    let arc: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(Vec::<u8>::new());
    peniko::Blob::from_raw_parts(arc, SENTINEL_FONT_BLOB_ID)
}

#[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
pub(crate) fn is_sentinel_font(font: &FontBlob) -> bool {
    font.index == 0 && font.data.id() == SENTINEL_FONT_BLOB_ID && font.data.as_ref().is_empty()
}

#[cfg(feature = "serde")]
mod clip_rect_serde {
    use super::NO_CLIP;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(rect: &[f32; 4], ser: S) -> Result<S::Ok, S::Error> {
        if *rect == NO_CLIP {
            None::<[f32; 4]>.serialize(ser)
        } else {
            Some(*rect).serialize(ser)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<[f32; 4], D::Error> {
        let opt: Option<[f32; 4]> = Deserialize::deserialize(de)?;
        Ok(opt.unwrap_or(NO_CLIP))
    }
}

#[cfg(feature = "serde")]
mod blob_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;
    use peniko::Blob;

    pub fn serialize<S: Serializer>(blob: &Blob<u8>, ser: S) -> Result<S::Ok, S::Error> {
        let bytes: &[u8] = blob.data();
        let id: u64 = blob.id();
        (bytes, id).serialize(ser)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Blob<u8>, D::Error> {
        let (bytes, id): (Vec<u8>, u64) = Deserialize::deserialize(de)?;
        let arc: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes);
        Ok(Blob::from_raw_parts(arc, id))
    }
}

#[cfg(feature = "serde")]
mod image_sources_serde {
    use super::{ImageData, ImageKey};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::HashMap;

    pub fn serialize<S: Serializer>(
        map: &HashMap<ImageKey, ImageData>,
        ser: S,
    ) -> Result<S::Ok, S::Error> {
        let mut entries: Vec<(&ImageKey, &ImageData)> = map.iter().collect();
        entries.sort_by_key(|(k, _)| **k);
        entries.serialize(ser)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        de: D,
    ) -> Result<HashMap<ImageKey, ImageData>, D::Error> {
        let entries: Vec<(ImageKey, ImageData)> = Deserialize::deserialize(de)?;
        Ok(entries.into_iter().collect())
    }
}

#[cfg(feature = "serde")]
impl Scene {
    pub fn snapshot_postcard(&self) -> Vec<u8> {
        postcard::to_allocvec(self)
            .expect("Scene::snapshot_postcard: serialization should not fail on owned data")
    }

    pub fn replay_postcard(bytes: &[u8]) -> Result<Self, postcard::Error> {
        postcard::from_bytes(bytes)
    }

    pub fn snapshot_json(&self) -> String {
        serde_json::to_string(self)
            .expect("Scene::snapshot_json: serialization should not fail on owned data")
    }

    pub fn replay_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}

#[cfg(all(test, feature = "serde"))]
mod serialize_cost {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    fn page_band(runs: usize, glyphs_per_run: usize, font_bytes: usize, images: usize) -> Scene {
        let mut s = Scene::new(1200, 1600);
        let blob = peniko::Blob::new(Arc::new(vec![0xABu8; font_bytes]));
        let font = s.push_font(FontBlob {
            data: blob,
            index: 0,
        });
        s.push_rect(0.0, 0.0, 1200.0, 1600.0, [1.0, 1.0, 1.0, 1.0]);
        let line_h = 1600.0 / runs.max(1) as f32;
        for i in 0..runs {
            let y = i as f32 * line_h;
            if i % 3 == 0 {
                s.push_rect(0.0, y, 1200.0, y + 1.0, [0.9, 0.9, 0.9, 1.0]);
            }
            let glyphs: Vec<Glyph> = (0..glyphs_per_run)
                .map(|g| Glyph {
                    id: (g as u32 % 120) + 4,
                    x: g as f32 * 9.0,
                    y,
                })
                .collect();
            s.push_glyph_run(font, 16.0, glyphs, [0.1, 0.1, 0.1, 1.0]);
        }
        for k in 0..images {
            let data = ImageData::from_bytes(32, 32, vec![0x80u8; 32 * 32 * 4]);
            let (y0, y1) = (10.0 + k as f32 * 40.0, 42.0 + k as f32 * 40.0);
            s.push_image(10.0, y0, 42.0, y1, k as u64 + 1, data);
        }
        s
    }

    fn us_per<F: FnMut()>(iters: u32, mut f: F) -> f64 {
        f();
        let t = Instant::now();
        for _ in 0..iters {
            f();
        }
        t.elapsed().as_secs_f64() * 1e6 / iters as f64
    }

    #[test]
    fn serialize_cost_report() {
        let cases = [
            ("band, ops only", page_band(60, 70, 0, 0)),
            ("band +40KB font +4img", page_band(60, 70, 40 * 1024, 4)),
            ("heavy, ops only", page_band(300, 70, 0, 0)),
            ("heavy +40KB font +4img", page_band(300, 70, 40 * 1024, 4)),
        ];
        println!(
            "\n{:<26} {:>6} {:>9} {:>9} {:>9} {:>8} {:>8}",
            "scene", "ops", "clone us", "enc us", "dec us", "pc KB", "json KB"
        );
        for (name, scene) in &cases {
            let ops = scene.ops.len();
            let pc = scene.snapshot_postcard();
            let json = scene.snapshot_json();
            assert!(!pc.is_empty());
            let clone_us = us_per(200, || {
                let _ = std::hint::black_box(scene.clone());
            });
            let enc_us = us_per(200, || {
                let _ = std::hint::black_box(scene.snapshot_postcard());
            });
            let dec_us = us_per(200, || {
                let _ = std::hint::black_box(Scene::replay_postcard(&pc).unwrap());
            });
            println!(
                "{:<26} {:>6} {:>9.1} {:>9.1} {:>9.1} {:>8.1} {:>8.1}",
                name,
                ops,
                clone_us,
                enc_us,
                dec_us,
                pc.len() as f64 / 1024.0,
                json.len() as f64 / 1024.0
            );
        }
        println!();
    }
}
