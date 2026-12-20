use std::collections::HashMap;
use std::hash::Hash;

use crate::scene::{FontBlob, FontId, ImageData, ImageKey, Scene};

#[derive(Debug, Default)]
pub struct FontRegistry {
    by_id: HashMap<(u64, u32), FontId>,
}

impl FontRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, scene: &mut Scene, font: FontBlob) -> FontId {
        let key = (font.data.id(), font.index);
        *self
            .by_id
            .entry(key)
            .or_insert_with(|| scene.push_font(font))
    }

    pub fn get(&self, blob_id: u64, index: u32) -> Option<FontId> {
        self.by_id.get(&(blob_id, index)).copied()
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn clear(&mut self) {
        self.by_id.clear();
    }
}

#[derive(Debug)]
pub struct ImageRegistry<K> {
    by_consumer_key: HashMap<K, ImageKey>,
    next_key: ImageKey,
}

impl<K: Eq + Hash> Default for ImageRegistry<K> {
    fn default() -> Self {
        Self {
            by_consumer_key: HashMap::new(),
            next_key: 1,
        }
    }
}

impl<K: Eq + Hash> ImageRegistry<K> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, scene: &mut Scene, consumer_key: K, data: ImageData) -> ImageKey {
        if let Some(&ik) = self.by_consumer_key.get(&consumer_key) {
            return ik;
        }
        let ik = self.next_key;
        self.next_key = self
            .next_key
            .checked_add(1)
            .expect("ImageRegistry key counter overflow");
        scene.set_image_source(ik, data);
        self.by_consumer_key.insert(consumer_key, ik);
        ik
    }

    pub fn get(&self, consumer_key: &K) -> Option<ImageKey> {
        self.by_consumer_key.get(consumer_key).copied()
    }

    pub fn len(&self) -> usize {
        self.by_consumer_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_consumer_key.is_empty()
    }

    pub fn clear(&mut self) {
        self.by_consumer_key.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{ImageData, Scene};
    use std::sync::Arc;
    use peniko::Blob;

    fn dummy_font(payload: u8) -> FontBlob {
        FontBlob {
            data: Blob::new(Arc::new(vec![payload; 4])),
            index: 0,
        }
    }

    #[test]
    fn font_registry_dedups_within_call() {
        let mut scene = Scene::new(64, 64);
        let mut reg = FontRegistry::new();

        let font = dummy_font(1);
        let id1 = reg.intern(&mut scene, font.clone());
        let id2 = reg.intern(&mut scene, font.clone());
        assert_eq!(id1, id2);
        assert_eq!(scene.fonts.len(), 2);
        assert_eq!(reg.len(), 1);
    }

    #[test]
    fn font_registry_separates_distinct_blobs() {
        let mut scene = Scene::new(64, 64);
        let mut reg = FontRegistry::new();

        let id1 = reg.intern(&mut scene, dummy_font(1));
        let id2 = reg.intern(&mut scene, dummy_font(2));
        assert_ne!(id1, id2, "different blob ids should get different FontIds");
        assert_eq!(scene.fonts.len(), 3);
        assert_eq!(reg.len(), 2);
    }

    #[test]
    fn font_registry_separates_distinct_indices() {
        let mut scene = Scene::new(64, 64);
        let mut reg = FontRegistry::new();

        let blob = Blob::new(Arc::new(vec![1u8, 2, 3]));
        let id1 = reg.intern(
            &mut scene,
            FontBlob {
                data: blob.clone(),
                index: 0,
            },
        );
        let id2 = reg.intern(
            &mut scene,
            FontBlob {
                data: blob.clone(),
                index: 1,
            },
        );
        assert_ne!(id1, id2);
    }

    #[test]
    fn image_registry_dedups_by_consumer_key() {
        let mut scene = Scene::new(64, 64);
        let mut reg: ImageRegistry<String> = ImageRegistry::new();

        let img = ImageData::from_bytes(1, 1, vec![0xff, 0, 0, 0xff]);
        let k1 = reg.intern(&mut scene, "favicon.png".into(), img.clone());
        let k2 = reg.intern(&mut scene, "favicon.png".into(), img.clone());
        assert_eq!(k1, k2);
        assert_eq!(scene.image_sources.len(), 1);
        assert_eq!(reg.len(), 1);
    }

    #[test]
    fn image_registry_allocates_distinct_keys_for_distinct_consumer_keys() {
        let mut scene = Scene::new(64, 64);
        let mut reg: ImageRegistry<&'static str> = ImageRegistry::new();

        let red = ImageData::from_bytes(1, 1, vec![0xff, 0, 0, 0xff]);
        let blue = ImageData::from_bytes(1, 1, vec![0, 0, 0xff, 0xff]);
        let k_red = reg.intern(&mut scene, "red", red);
        let k_blue = reg.intern(&mut scene, "blue", blue);
        assert_ne!(k_red, k_blue);
        assert_eq!(scene.image_sources.len(), 2);
        assert_eq!(reg.len(), 2);
    }

    #[test]
    fn image_registry_get_does_not_insert() {
        let reg: ImageRegistry<u64> = ImageRegistry::new();
        assert!(reg.get(&7).is_none());
        assert!(reg.is_empty());
    }
}
