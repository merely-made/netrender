// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Phase G4 receipt — same-device WebGL canvas texture composition.
//!
//! The source texture intentionally does **not** have `COPY_SRC`
//! usage. That distinguishes the zero-copy external-texture overlay
//! from vello's `register_texture` path, which copies registered
//! textures into vello's image atlas at frame start.
#![cfg(feature = "classic-vello")]

use netrender::{
    ColorLoad, Compositor, CompositorSurface, ExternalTextureComposite, ExternalTexturePlacement,
    NetrenderOptions, OpaqueTenantInput, OpaqueTenantMetadata, PresentedFrame, Scene,
    SceneFragment, SurfaceKey, Transform, boot, create_netrender_instance,
};

const DIM: u32 = 64;
const SRC_DIM: u32 = 16;
const TILE_SIZE: u32 = 32;

fn make_target(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pg4 target"),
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
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("pg4 target view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, view)
}

fn make_canvas_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pg4 webgl canvas texture"),
        size: wgpu::Extent3d {
            width: SRC_DIM,
            height: SRC_DIM,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let half = SRC_DIM / 2;
    let mut bytes = Vec::with_capacity((SRC_DIM * SRC_DIM * 4) as usize);
    for y in 0..SRC_DIM {
        for x in 0..SRC_DIM {
            let pixel: [u8; 4] = match (x < half, y < half) {
                (true, true) => [0, 255, 0, 255],
                (false, true) => [0, 0, 255, 255],
                (true, false) => [255, 255, 0, 255],
                (false, false) => [255, 255, 255, 255],
            };
            bytes.extend_from_slice(&pixel);
        }
    }

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(SRC_DIM * 4),
            rows_per_image: Some(SRC_DIM),
        },
        wgpu::Extent3d {
            width: SRC_DIM,
            height: SRC_DIM,
            depth_or_array_layers: 1,
        },
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn read_pixel(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * DIM + x) * 4) as usize;
    [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
}

#[derive(Default)]
struct CaptureMaster {
    master: Option<wgpu::Texture>,
    surface_damage: Vec<bool>,
}

impl Compositor for CaptureMaster {
    fn declare_surface(&mut self, _key: netrender::SurfaceKey, _world_bounds: [f32; 4]) {}

    fn destroy_surface(&mut self, _key: netrender::SurfaceKey) {}

    fn present_frame(&mut self, frame: PresentedFrame<'_>) {
        self.master = Some(frame.master.clone());
        self.surface_damage = frame.layers.iter().map(|layer| layer.dirty).collect();
    }
}

#[track_caller]
fn assert_within_tol(actual: [u8; 4], expected: [u8; 4], tol: u8, where_: &str) {
    let max = (0..4)
        .map(|i| (actual[i] as i16 - expected[i] as i16).unsigned_abs() as u8)
        .max()
        .unwrap();
    assert!(
        max <= tol,
        "{}: actual {:?}, expected {:?} (max channel diff = {}, tol = {})",
        where_,
        actual,
        expected,
        max,
        tol
    );
}

#[test]
fn pg4_webgl_canvas_texture_composes_without_copy_src_usage() {
    let handles = boot().expect("wgpu boot");
    let device = handles.device.clone();
    let queue = handles.queue.clone();
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let (target, target_view) = make_target(&device);
    let (_canvas_texture, canvas_view) = make_canvas_texture(&device, &queue);

    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    renderer.render_vello(&scene, &target_view, ColorLoad::default());

    renderer.compose_external_texture(
        &canvas_view,
        &target_view,
        wgpu::TextureFormat::Rgba8Unorm,
        DIM,
        DIM,
        ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]),
    );

    let bytes = renderer.wgpu_device.read_rgba8_texture(&target, DIM, DIM);

    assert_within_tol(
        read_pixel(&bytes, 4, 4),
        [255, 0, 0, 255],
        1,
        "background red",
    );
    assert_within_tol(
        read_pixel(&bytes, 20, 20),
        [0, 255, 0, 255],
        1,
        "canvas TL green",
    );
    assert_within_tol(
        read_pixel(&bytes, 44, 20),
        [0, 0, 255, 255],
        1,
        "canvas TR blue",
    );
    assert_within_tol(
        read_pixel(&bytes, 20, 44),
        [255, 255, 0, 255],
        1,
        "canvas BL yellow",
    );
    assert_within_tol(
        read_pixel(&bytes, 44, 44),
        [255, 255, 255, 255],
        1,
        "canvas BR white",
    );
}

#[test]
fn pg4_webgl_canvas_texture_opacity_blends_over_vello_scene() {
    let handles = boot().expect("wgpu boot");
    let device = handles.device.clone();
    let queue = handles.queue.clone();
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let (target, target_view) = make_target(&device);
    let (_canvas_texture, canvas_view) = make_canvas_texture(&device, &queue);

    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    renderer.render_vello(&scene, &target_view, ColorLoad::default());

    renderer.compose_external_texture(
        &canvas_view,
        &target_view,
        wgpu::TextureFormat::Rgba8Unorm,
        DIM,
        DIM,
        ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]).with_opacity(0.5),
    );

    let bytes = renderer.wgpu_device.read_rgba8_texture(&target, DIM, DIM);
    assert_within_tol(
        read_pixel(&bytes, 20, 20),
        [128, 128, 0, 255],
        2,
        "50% green over red",
    );
}

#[test]
fn pg4_webgl_canvas_texture_preserves_scene_order() {
    let handles = boot().expect("wgpu boot");
    let device = handles.device.clone();
    let queue = handles.queue.clone();
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let (_canvas_texture, canvas_view) = make_canvas_texture(&device, &queue);
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.push_rect(24.0, 24.0, 40.0, 40.0, [0.0, 0.0, 1.0, 1.0]);

    let composites = [ExternalTextureComposite::new(
        &canvas_view,
        ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]),
    )
    .with_scene_op_boundary(1)];
    let mut compositor = CaptureMaster::default();

    renderer.render_with_compositor_and_external_textures(
        &scene,
        wgpu::TextureFormat::Rgba8Unorm,
        &mut compositor,
        vello::peniko::Color::new([0.0, 0.0, 0.0, 0.0]),
        &composites,
    );

    let master = compositor.master.expect("captured compositor master");
    let bytes = renderer.wgpu_device.read_rgba8_texture(&master, DIM, DIM);
    assert_within_tol(
        read_pixel(&bytes, 4, 4),
        [255, 0, 0, 255],
        1,
        "background red",
    );
    assert_within_tol(
        read_pixel(&bytes, 20, 20),
        [0, 255, 0, 255],
        1,
        "canvas remains visible between scene ops",
    );
    assert_within_tol(
        read_pixel(&bytes, 32, 32),
        [0, 0, 255, 255],
        1,
        "later scene rect remains above interleaved canvas",
    );
}

/// A translucent op above an interleaved external texture must paint once,
/// above the texture: not under a translucent texture, and not blended twice
/// outside its placement.
#[test]
fn pg4_translucent_foreground_paints_once_over_interleaved_canvas() {
    let handles = boot().expect("wgpu boot");
    let device = handles.device.clone();
    let queue = handles.queue.clone();
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let (_canvas_texture, canvas_view) = make_canvas_texture(&device, &queue);
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.push_rect(8.0, 8.0, 56.0, 56.0, [0.0, 0.0, 1.0, 0.5]);

    let composites = [ExternalTextureComposite::new(
        &canvas_view,
        ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]).with_opacity(0.5),
    )
    .with_scene_op_boundary(1)];
    let mut compositor = CaptureMaster::default();

    renderer.render_with_compositor_and_external_textures(
        &scene,
        wgpu::TextureFormat::Rgba8Unorm,
        &mut compositor,
        vello::peniko::Color::new([0.0, 0.0, 0.0, 0.0]),
        &composites,
    );

    let master = compositor.master.expect("captured compositor master");
    let bytes = renderer.wgpu_device.read_rgba8_texture(&master, DIM, DIM);
    assert_within_tol(
        read_pixel(&bytes, 4, 4),
        [255, 0, 0, 255],
        1,
        "background red",
    );
    // Red, then 50% blue once.
    assert_within_tol(
        read_pixel(&bytes, 10, 10),
        [128, 0, 128, 255],
        3,
        "translucent foreground outside the canvas paints once",
    );
    // Red, then 50% green canvas, then 50% blue once.
    assert_within_tol(
        read_pixel(&bytes, 20, 20),
        [64, 64, 128, 255],
        3,
        "translucent foreground over a translucent canvas paints only above it",
    );
}

#[test]
fn pg4_retained_foreground_paints_above_an_external_texture_or_tenant() {
    let handles = boot().expect("wgpu boot");
    let (texture, view) = make_canvas_texture(&handles.device, &handles.queue);
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let mut fragment = Scene::new(DIM, DIM);
    fragment.push_rect(8.0, 8.0, 56.0, 56.0, [0.0, 0.0, 1.0, 1.0]);
    let id = renderer
        .register_fragment(SceneFragment::from_scene(fragment))
        .unwrap();
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.place_fragment(id, Transform::IDENTITY);

    let placement = ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]);
    let composites = [ExternalTextureComposite::new(&view, placement).with_scene_op_boundary(1)];
    let tenant = OpaqueTenantInput::new(
        &texture,
        OpaqueTenantMetadata::new("test canvas", "test", 0, 1, placement),
    );
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let clear = vello::peniko::Color::new([0.0; 4]);
    let mut capture = CaptureMaster::default();
    renderer.render_with_compositor_and_external_textures(
        &scene,
        format,
        &mut capture,
        clear,
        &composites,
    );
    let external =
        renderer
            .wgpu_device
            .read_rgba8_texture(&capture.master.take().unwrap(), DIM, DIM);
    renderer.render_with_opaque_tenant(&scene, format, &mut capture, clear, &tenant);
    let opaque = renderer
        .wgpu_device
        .read_rgba8_texture(&capture.master.take().unwrap(), DIM, DIM);

    for bytes in [&external, &opaque] {
        assert_eq!(read_pixel(bytes, 10, 10), [0, 0, 255, 255]);
        assert_eq!(read_pixel(bytes, 20, 20), [0, 0, 255, 255]);
    }
    assert_eq!(renderer.remove_fragment(id), Some(true));
    renderer.render_with_compositor_and_external_textures(
        &scene,
        format,
        &mut capture,
        clear,
        &composites,
    );
    let bytes = renderer
        .wgpu_device
        .read_rgba8_texture(&capture.master.unwrap(), DIM, DIM);
    assert_eq!(read_pixel(&bytes, 10, 10), [255, 0, 0, 255]);
    assert_eq!(read_pixel(&bytes, 20, 20), [0, 255, 0, 255]);
}

#[test]
fn pg4_surface_damage_covers_segment_changes_and_removal() {
    let handles = boot().expect("wgpu boot");
    let (_, view) = make_canvas_texture(&handles.device, &handles.queue);
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");
    let mut scene = Scene::new(DIM, DIM);
    scene.declare_compositor_surface(CompositorSurface::new(
        SurfaceKey(1),
        [0.0, 0.0, 16.0, 16.0],
    ));
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.push_rect(8.0, 8.0, 56.0, 56.0, [0.0, 0.0, 1.0, 1.0]);
    let composites = [ExternalTextureComposite::new(
        &view,
        ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]),
    )
    .with_scene_op_boundary(1)];
    let mut capture = CaptureMaster::default();
    let render =
        |scene: &Scene, textures: &[ExternalTextureComposite<'_>], capture: &mut CaptureMaster| {
            renderer.render_with_compositor_and_external_textures(
                scene,
                wgpu::TextureFormat::Rgba8Unorm,
                capture,
                vello::peniko::Color::BLACK,
                textures,
            );
        };

    render(&scene, &composites, &mut capture);
    assert_eq!(capture.surface_damage, [true], "first frame");

    scene.ops.pop();
    scene.push_rect(8.0, 8.0, 56.0, 56.0, [0.0, 0.0, 1.0, 0.5]);
    render(&scene, &composites, &mut capture);
    assert_eq!(capture.surface_damage, [true], "only the suffix changed");
    let bytes = renderer
        .wgpu_device
        .read_rgba8_texture(&capture.master.take().unwrap(), DIM, DIM);
    assert_within_tol(
        read_pixel(&bytes, 10, 10),
        [128, 0, 128, 255],
        3,
        "updated foreground",
    );

    scene.ops.pop();
    render(&scene, &[], &mut capture);
    assert_eq!(capture.surface_damage, [true], "suffix and texture removed");
    render(&scene, &[], &mut capture);
    assert_eq!(capture.surface_damage, [false], "unchanged ordinary frame");
}

#[test]
#[ignore = "interleaving inside an opacity group requires group-aware composition"]
fn pg4_interleaving_preserves_opacity_group_outside_canvas() {
    let handles = boot().expect("wgpu boot");
    let (_, view) = make_canvas_texture(&handles.device, &handles.queue);
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.push_layer_alpha(0.5);
    scene.push_rect(8.0, 8.0, 56.0, 56.0, [0.0, 1.0, 0.0, 1.0]);
    let boundary = scene.ops.len();
    scene.push_rect(8.0, 8.0, 56.0, 56.0, [0.0, 0.0, 1.0, 1.0]);
    scene.pop_layer();
    let composites = [ExternalTextureComposite::new(
        &view,
        ExternalTexturePlacement::new([16.0, 16.0, 48.0, 48.0]),
    )
    .with_scene_op_boundary(boundary)];
    let mut capture = CaptureMaster::default();
    renderer.render_with_compositor_and_external_textures(
        &scene,
        wgpu::TextureFormat::Rgba8Unorm,
        &mut capture,
        vello::peniko::Color::BLACK,
        &composites,
    );
    let bytes = renderer
        .wgpu_device
        .read_rgba8_texture(&capture.master.unwrap(), DIM, DIM);
    assert_within_tol(
        read_pixel(&bytes, 10, 10),
        [128, 0, 128, 255],
        3,
        "group opacity",
    );
}
