use std::collections::HashMap;
use std::sync::Arc;

use netrender::{FontBlob, FontId, ImageData, ImageKey as NrImageKey, Scene, peniko};
use paint_list_api::{FontInstanceKey, FontResource, IdNamespace, ImageKey, ImageResource, PaintCmd};
use crate::stream::translate_stream;
use crate::{TranslatedDisplayList, TranslationError, TranslationMode};

const COMPOSITE_NAMESPACE_BASE: u32 = 0xC000_0000;

#[derive(Clone, Copy)]
pub struct CompositeLayer<'a> {
    pub commands: &'a [PaintCmd],
    pub fonts: &'a [FontResource],
    pub images: &'a [ImageResource],
}

impl<'a> CompositeLayer<'a> {
    pub fn commands_only(commands: &'a [PaintCmd]) -> Self {
        Self {
            commands,
            fonts: &[],
            images: &[],
        }
    }
}

pub fn composite_paint_layers(
    viewport: paint_list_api::DeviceIntSize,
    layers: &[CompositeLayer<'_>],
) -> Result<TranslatedDisplayList, TranslationError> {
    let merged = merge_layers(layers);
    translate_stream(
        viewport,
        &merged.commands(),
        &merged.fonts,
        &merged.images,
        TranslationMode::Portable,
    )
}

/// Layers read as one list. Only a command whose font or image needs a new key is copied.
pub(crate) struct MergedLayers<'a> {
    order: Vec<Merged<'a>>,
    rekeyed: Vec<PaintCmd>,
    pub(crate) fonts: Vec<FontResource>,
    pub(crate) images: Vec<ImageResource>,
}

enum Merged<'a> {
    AsGiven(&'a PaintCmd),
    Rekeyed(usize),
}

impl MergedLayers<'_> {
    pub(crate) fn commands(&self) -> Vec<&PaintCmd> {
        self.order
            .iter()
            .map(|command| match command {
                Merged::AsGiven(command) => *command,
                Merged::Rekeyed(index) => &self.rekeyed[*index],
            })
            .collect()
    }
}

pub(crate) fn merge_layers<'a>(layers: &[CompositeLayer<'a>]) -> MergedLayers<'a> {
    let mut order = Vec::with_capacity(layers.iter().map(|layer| layer.commands.len()).sum());
    let mut rekeyed: Vec<PaintCmd> = Vec::new();
    let mut fonts: Vec<FontResource> = Vec::new();
    let mut images: Vec<ImageResource> = Vec::new();

    for (i, layer) in layers.iter().enumerate() {
        let ns = IdNamespace(COMPOSITE_NAMESPACE_BASE.wrapping_add(i as u32));

        let mut font_remap: HashMap<FontInstanceKey, FontInstanceKey> = HashMap::new();
        for (j, fr) in layer.fonts.iter().enumerate() {
            let new_key = FontInstanceKey(ns, j as u32);
            font_remap.insert(fr.key, new_key);
            fonts.push(FontResource {
                key: new_key,
                data: fr.data.clone(),
                index: fr.index,
                axes: fr.axes.clone(),
            });
        }
        let mut image_remap: HashMap<ImageKey, ImageKey> = HashMap::new();
        for (j, ir) in layer.images.iter().enumerate() {
            let new_key = ImageKey(ns, j as u32);
            image_remap.insert(ir.key, new_key);
            images.push(ImageResource {
                key: new_key,
                width: ir.width,
                height: ir.height,
                data: ir.data.clone(),
            });
        }

        for command in layer.commands {
            match rekey(command, &font_remap, &image_remap) {
                Some(command) => {
                    order.push(Merged::Rekeyed(rekeyed.len()));
                    rekeyed.push(command);
                }
                None => order.push(Merged::AsGiven(command)),
            }
        }
    }

    MergedLayers {
        order,
        rekeyed,
        fonts,
        images,
    }
}

fn rekey(
    command: &PaintCmd,
    fonts: &HashMap<FontInstanceKey, FontInstanceKey>,
    images: &HashMap<ImageKey, ImageKey>,
) -> Option<PaintCmd> {
    Some(match command {
        PaintCmd::DrawText(text) => {
            let font_instance = *fonts.get(&text.font_instance)?;
            let mut text = text.clone();
            text.font_instance = font_instance;
            PaintCmd::DrawText(text)
        }
        PaintCmd::DrawImage(image) => {
            let image_key = *images.get(&image.image_key)?;
            let mut image = image.clone();
            image.image_key = image_key;
            PaintCmd::DrawImage(image)
        }
        PaintCmd::DrawRepeatingImage(image) => {
            let image_key = *images.get(&image.image_key)?;
            let mut image = image.clone();
            image.image_key = image_key;
            PaintCmd::DrawRepeatingImage(image)
        }
        _ => return None,
    })
}

pub(crate) fn register_fonts<'a>(
    scene: &mut Scene,
    fonts: &'a [FontResource],
) -> HashMap<FontInstanceKey, (FontId, &'a [([u8; 4], f32)])> {
    static BLOB_CACHE: std::sync::Mutex<
        Option<HashMap<(usize, usize, u32), (FontBlob, Arc<Vec<u8>>)>>,
    > = std::sync::Mutex::new(None);
    let mut map = HashMap::new();
    for fr in fonts {
        let identity = (
            Arc::as_ptr(&fr.data) as *const u8 as usize,
            fr.data.len(),
            fr.index,
        );
        let blob = {
            let mut cache = BLOB_CACHE.lock().expect("font blob cache poisoned");
            let cache = cache.get_or_insert_with(HashMap::new);
            if cache.len() > 256 {
                cache.clear();
            }
            let (blob, _pin) = cache.entry(identity).or_insert_with(|| {
                (
                    FontBlob {
                        data: peniko::Blob::new(fr.data.clone()),
                        index: fr.index,
                    },
                    fr.data.clone(),
                )
            });
            blob.clone()
        };
        let font_id = scene.push_font(blob);
        map.insert(fr.key, (font_id, fr.axes.as_slice()));
    }
    map
}

pub(crate) fn register_images(
    scene: &mut Scene,
    images: &[ImageResource],
) -> HashMap<ImageKey, NrImageKey> {
    type ImageIdentity = (usize, u32, u32);
    static BLOBS: std::sync::Mutex<Option<HashMap<ImageIdentity, peniko::WeakBlob<u8>>>> =
        std::sync::Mutex::new(None);

    if images.is_empty() {
        return HashMap::new();
    }
    let mut blobs = BLOBS.lock().expect("image blob cache poisoned");
    let blobs = blobs.get_or_insert_with(HashMap::new);
    blobs.retain(|_, blob| blob.upgrade().is_some());
    let mut map = HashMap::with_capacity(images.len());
    for ir in images {
        let nr_key = ((ir.key.0 .0 as u64) << 32) | (ir.key.1 as u64) | (1 << 63);
        let identity = (Arc::as_ptr(&ir.data) as usize, ir.width, ir.height);
        let blob = blobs
            .get(&identity)
            .and_then(peniko::WeakBlob::upgrade)
            .unwrap_or_else(|| {
                let blob = peniko::Blob::new(ir.data.clone());
                blobs.insert(identity, blob.downgrade());
                blob
            });
        scene.set_image_source(nr_key, ImageData::from_blob(ir.width, ir.height, blob));
        map.insert(ir.key, nr_key);
    }
    map
}
