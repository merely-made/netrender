#![cfg(feature = "classic-vello")]

use std::sync::Arc;

use netrender::peniko::Blob;
use netrender::scene::{ImageData as NetImageData, ImageKey, Scene};
use netrender::vello_rasterizer::VelloRasterizer;

fn img(seed: u8) -> NetImageData {
    NetImageData::from_bytes(2, 2, vec![seed; 16])
}

#[test]
fn pr4_cache_starts_empty() {
    let r = VelloRasterizer::new();
    assert_eq!(r.cached_image_count(), 0);
}

#[test]
fn pr4_first_call_populates_cache_from_scene_image_sources() {
    let mut scene = Scene::new(64, 64);
    scene.image_sources.insert(1 as ImageKey, img(10));
    scene.image_sources.insert(2 as ImageKey, img(20));

    let mut r = VelloRasterizer::new();
    let _vscene = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_count(), 2);
}

#[test]
fn pr4_repeated_calls_keep_cache_size_stable() {
    let mut scene = Scene::new(64, 64);
    scene.image_sources.insert(1, img(10));
    scene.image_sources.insert(2, img(20));

    let mut r = VelloRasterizer::new();
    let _ = r.scene_to_vello(&scene);
    let _ = r.scene_to_vello(&scene);
    let _ = r.scene_to_vello(&scene);
    assert_eq!(
        r.cached_image_count(),
        2,
        "cache stable across N identical calls"
    );
}

#[test]
fn pr4_blob_id_preserved_across_calls() {
    let mut scene = Scene::new(64, 64);
    let blob = Blob::new(Arc::new(vec![5u8; 16]));
    scene
        .image_sources
        .insert(1, NetImageData::from_blob(2, 2, blob.clone()));

    let mut r = VelloRasterizer::new();
    let _ = r.scene_to_vello(&scene);
    let _ = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_count(), 1);
}

#[test]
fn replaced_blob_under_reused_key_replaces_the_cache_entry() {
    let first = Blob::new(Arc::new(vec![1u8; 16]));
    let second = Blob::new(Arc::new(vec![1u8; 16]));
    assert_ne!(first.id(), second.id());

    let mut scene = Scene::new(64, 64);
    scene.set_image_source(1, NetImageData::from_blob(2, 2, first.clone()));
    let mut r = VelloRasterizer::new();
    let _ = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_blob_id(1), Some(first.id()));

    let mut same = Scene::new(64, 64);
    same.set_image_source(1, NetImageData::from_blob(2, 2, first.clone()));
    let _ = r.scene_to_vello(&same);
    assert_eq!(r.cached_image_blob_id(1), Some(first.id()));

    let mut next = Scene::new(64, 64);
    next.set_image_source(1, NetImageData::from_blob(2, 2, second.clone()));
    let _ = r.scene_to_vello(&next);
    assert_eq!(r.cached_image_blob_id(1), Some(second.id()));
    assert_eq!(r.cached_image_count(), 1);
}

#[test]
fn replacement_may_change_dimensions_without_tripping_the_cache() {
    let mut scene = Scene::new(64, 64);
    scene.set_image_source(1, NetImageData::from_bytes(2, 2, vec![9; 16]));
    let mut r = VelloRasterizer::new();
    let _ = r.scene_to_vello(&scene);
    let mut next = Scene::new(64, 64);
    next.set_image_source(1, NetImageData::from_bytes(4, 1, vec![7; 16]));
    let _ = r.scene_to_vello(&next);
    assert_eq!(r.cached_image_count(), 1);
}

#[test]
fn pr4_new_image_grows_cache() {
    let mut scene = Scene::new(64, 64);
    scene.image_sources.insert(1, img(10));

    let mut r = VelloRasterizer::new();
    let _ = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_count(), 1);

    scene.image_sources.insert(2, img(20));
    let _ = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_count(), 2);
}

#[test]
fn pr4_dropped_image_evicts_cache_entry() {
    let mut scene = Scene::new(64, 64);
    scene.image_sources.insert(1, img(10));
    scene.image_sources.insert(2, img(20));

    let mut r = VelloRasterizer::new();
    let _ = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_count(), 2);

    scene.image_sources.remove(&1);
    let _ = r.scene_to_vello(&scene);
    assert_eq!(r.cached_image_count(), 1, "key 1 evicted");
}

#[test]
fn retired_source_releases_its_pixel_allocation() {
    let bytes = Arc::new(vec![255; 16]);
    let weak = Arc::downgrade(&bytes);
    let mut scene = Scene::new(64, 64);
    scene.set_image_source(1, NetImageData::from_blob(2, 2, Blob::new(bytes)));
    let mut rasterizer = VelloRasterizer::new();
    let _ = rasterizer.scene_to_vello(&scene);
    scene.image_sources.clear();
    assert!(
        weak.upgrade().is_some(),
        "source remains owned until refresh"
    );
    let _ = rasterizer.scene_to_vello(&scene);
    assert!(
        weak.upgrade().is_none(),
        "retirement releases the cached bytes"
    );
}

#[test]
fn pr4_register_unregister_texture_round_trips() {
    let mut r = VelloRasterizer::new();

    let blob = Blob::new(Arc::new(vec![0u8; 16]));
    let peniko_image = vello::peniko::ImageData {
        data: blob,
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width: 2,
        height: 2,
    };

    r.register_texture(99, peniko_image.clone());
    assert!(
        r.unregister_texture(99).is_some(),
        "registered key returns the entry"
    );
    assert!(
        r.unregister_texture(99).is_none(),
        "unregistering twice is None"
    );
    assert!(
        r.unregister_texture(12345).is_none(),
        "unregistering an unknown key is None"
    );
}
