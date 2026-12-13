// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0
#![cfg(any(feature = "vello-cpu", feature = "classic-vello"))]

use netrender::{Scene, SceneOp, SceneClip, SceneLayer, Transform, ImageData, FontBlob, Glyph, NO_CLIP};
use skrifa::MetadataProvider;
use std::sync::Arc;

const DIM: u32 = 128;
const FONT: &[u8] = include_bytes!("fixtures/vb3_fonts/Inter.var.subset.ttf");
fn transform() -> Transform {
    let mut t = Transform::IDENTITY;
    t.m[3] = 1. / 64.;
    t.then(&Transform::translate_2d(8., 10.))
}
fn scene(t: Transform) -> Scene {
    let mut s = Scene::new(DIM, DIM);
    let id = s.push_transform(t);
    s.push_rect_transformed(16., 12., 112., 64., [1., 0., 0., 1.], id);
    // Exercise a user image at the preferred transient key.
    let key = 0x4000_0000_0000_0000;
    s.set_image_source(key, ImageData::from_bytes(2, 2, [0, 255, 0, 255].repeat(4)));
    s.push_image_full(
        64.,
        12.,
        112.,
        56.,
        [0., 0., 1., 1.],
        [1.; 4],
        key,
        id,
        NO_CLIP,
    );
    s.push_rect(29., 23., 33., 27., [0., 0., 1., 1.]);
    s
}
fn glyph_scene() -> Scene {
    let mut s = Scene::new(DIM, DIM);
    let id = s.push_transform(transform());
    let glyph = skrifa::FontRef::new(FONT)
        .unwrap()
        .charmap()
        .map('a' as u32)
        .unwrap()
        .to_u32();
    let font = s.push_font(FontBlob {
        data: netrender::peniko::Blob::new(Arc::new(FONT.to_vec())),
        index: 0,
    });
    s.push_glyph_run(
        font,
        42.,
        vec![Glyph {
            id: glyph,
            x: 70.,
            y: 90.,
        }],
        [1.; 4],
    );
    let SceneOp::GlyphRun(run) = &mut s.ops[0] else {
        unreachable!()
    };
    run.transform_id = id;
    s
}

fn px(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    bytes[(y * DIM as usize + x) * 4..][..4].try_into().unwrap()
}
fn check(mut render: impl FnMut(&Scene) -> Vec<u8>) {
    let mut s = scene(transform());
    assert_eq!(
        netrender::hit_test_topmost(&s, [44., 24.])
            .unwrap()
            .op_index,
        1
    );
    assert!(netrender::hit_test_topmost(&s, [44., 45.]).is_none());
    let bytes = render(&s);
    let sample = |x, y| px(&bytes, x, y);
    assert!(sample(26, 30)[0] > 235, "rect {:?}", sample(26, 30));
    assert!(sample(44, 24)[1] > 235, "image {:?}", sample(44, 24));
    assert!(sample(31, 25)[2] > 235, "topmost {:?}", sample(31, 25));
    assert_eq!(sample(86, 32)[3], 0, "old affine location");
    assert_eq!(sample(44, 45)[3], 0, "below sloping edge");
    let mut layer = SceneLayer::clip(SceneClip::Rect {
        rect: [32., 10., 96., 60.],
        radii: [2.; 4],
    });
    layer.transform_id = 1;
    s.ops.insert(0, SceneOp::PushLayer(layer));
    s.pop_layer();
    let clipped = render(&s);
    assert_eq!(px(&clipped, 26, 30)[3], 0);
    assert!(px(&clipped, 44, 24)[1] > 235);
    // Two separate planes, each carrying a different device-space clip,
    // underneath a half-alpha layer. Exactly one application of alpha.
    let mut layers = scene(transform());
    layers.ops.pop();
    let SceneOp::Image(ref mut image) = layers.ops[1] else {
        unreachable!()
    };
    image.clip_rect = [42., 0., 80., 35.];
    layers
        .ops
        .insert(0, SceneOp::PushLayer(SceneLayer::alpha(0.5)));
    layers.pop_layer();
    let composite = render(&layers);
    assert!(
        (123..=132).contains(&px(&composite, 44, 24)[3]),
        "alpha {:?}",
        px(&composite, 44, 24)
    );
    assert!(px(&composite, 44, 24)[1] > 110);
    assert_eq!(px(&composite, 40, 24)[1], 0);
    let glyphs = render(&glyph_scene());
    let ink = |left, right| {
        (20..110)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .filter(|&(x, y)| px(&glyphs, x, y)[3] > 40)
            .count()
    };
    assert!(ink(38, 52) > 5, "glyph did not reach the projected box");
    assert_eq!(ink(60, 110), 0, "stale flat glyph");
    let mut behind = Transform::IDENTITY;
    behind.m[15] = -1.;
    let hidden = render(&scene(behind));
    assert_eq!(px(&hidden, 44, 24)[3], 0);
    assert!(px(&hidden, 31, 25)[2] > 235);
    let mut crossing = Transform::IDENTITY;
    crossing.m[3] = -1. / 64.;
    let horizon = render(&scene(crossing));
    assert!(
        px(&horizon, 100, 80)[0] > 235,
        "crossing must paint up to the viewport"
    );
    // The negative control also checks retained-frame invalidation.
    let flat = render(&scene(Transform::IDENTITY));
    assert!(px(&flat, 86, 32)[1] > 235);
    assert_eq!(px(&flat, 44, 24)[1], 0);
}

#[cfg(feature = "vello-cpu")]
#[test]
fn cpu() {
    let mut s = netrender::vello_backends::CpuSession::new(Default::default());
    check(|scene| s.render(scene).unwrap().data_as_u8_slice().to_vec());
    assert_eq!(s.stats().source_count, 1);
}

#[cfg(all(feature = "classic-vello", not(target_arch = "wasm32")))]
#[test]
fn same_device() {
    use netrender::{NetrenderOptions, ColorLoad};
    let handles = netrender::boot().unwrap();
    eprintln!("adapter {:?}", handles.adapter.get_info().name);
    let renderer = netrender::create_netrender_instance(
        handles.clone(),
        NetrenderOptions {
            tile_cache_size: Some(32),
            enable_vello: true,
            ..Default::default()
        },
    )
    .unwrap();
    let target = handles.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("perspective test"),
        size: wgpu::Extent3d {
            width: DIM,
            height: DIM,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let read = || renderer.wgpu_device.read_rgba8_texture(&target, DIM, DIM);
    let view = target.create_view(&Default::default());
    let live = renderer.vello_live_texture_registrations();
    check(|scene| {
        renderer
            .render_vello_checked(scene, &view, ColorLoad::Clear(wgpu::Color::TRANSPARENT))
            .unwrap();
        assert_eq!(renderer.vello_live_texture_registrations(), live);
        read()
    });
    #[cfg(feature = "vello-hybrid")]
    {
        let mut hybrid = netrender::vello_backends::HybridSession::new(
            &handles.device,
            &handles.queue,
            Default::default(),
        )
        .unwrap();
        check(|scene| {
            let mut encoder = handles.device.create_command_encoder(&Default::default());
            hybrid
                .render(
                    scene,
                    &handles.device,
                    &handles.queue,
                    &mut encoder,
                    &target,
                )
                .unwrap();
            handles.queue.submit([encoder.finish()]);
            read()
        });
        assert_eq!(hybrid.stats().source_count, 1);
    }
}
