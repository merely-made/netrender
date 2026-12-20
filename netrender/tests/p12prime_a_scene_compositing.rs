#![cfg(feature = "classic-vello")]

use netrender::{ColorLoad, NetrenderOptions, Scene, SceneBlendMode, boot, create_netrender_instance};

const DIM: u32 = 64;
const TILE_SIZE: u32 = 32;

fn make_target(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p12a target"),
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
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("p12a view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, view)
}

fn read_pixel(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * DIM + x) * 4) as usize;
    [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
}

fn render_with_clear(scene: &Scene, clear: wgpu::Color) -> Vec<u8> {
    let handles = boot().expect("wgpu boot");
    let renderer = create_netrender_instance(
        handles.clone(),
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("renderer");
    let (target, view) = make_target(&handles.device);
    renderer.render_vello(scene, &view, ColorLoad::Clear(clear));
    renderer.wgpu_device.read_rgba8_texture(&target, DIM, DIM)
}

#[test]
fn p12a_01_root_alpha_fade() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.root_alpha = 0.5;

    let bytes = render_with_clear(&scene, wgpu::Color::TRANSPARENT);

    for &(x, y) in &[(8, 8), (32, 32), (56, 56)] {
        let p = read_pixel(&bytes, x, y);
        let max_diff = (0..4)
            .map(|i| (p[i] as i16 - [255, 0, 0, 128][i] as i16).unsigned_abs())
            .max()
            .unwrap();
        assert!(
            max_diff <= 2,
            "root_alpha=0.5 ({}, {}): {:?} not near (255, 0, 0, 128)",
            x,
            y,
            p
        );
    }
}

#[test]
fn p12a_02_root_alpha_one_noop() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);

    let bytes = render_with_clear(&scene, wgpu::Color::TRANSPARENT);

    for &(x, y) in &[(8, 8), (32, 32), (56, 56)] {
        assert_eq!(
            read_pixel(&bytes, x, y),
            [255, 0, 0, 255],
            "default scene state should produce byte-exact opaque red"
        );
    }
}

#[test]
fn p12a_03_root_blend_multiply() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [0.5, 0.5, 0.5, 1.0]);
    scene.root_blend_mode = SceneBlendMode::Multiply;

    let bytes = render_with_clear(
        &scene,
        wgpu::Color {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
    );

    for &(x, y) in &[(8, 8), (32, 32), (56, 56)] {
        let p = read_pixel(&bytes, x, y);
        assert!(
            p[0] >= 100 && p[0] <= 160 && p[1] < 30 && p[2] < 30 && p[3] >= 240,
            "multiply blend ({}, {}): {:?} expected near (128, 0, 0, 255)",
            x,
            y,
            p
        );
    }
}

#[test]
fn p12a_04_root_alpha_invalidates_tile_cache() {
    use netrender::TileCache;

    let mut s_a = Scene::new(DIM, DIM);
    s_a.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);

    let mut tc = TileCache::new(TILE_SIZE);
    let _ = tc.invalidate(&s_a);
    let dirty_unchanged = tc.invalidate(&s_a);
    assert!(
        dirty_unchanged.is_empty(),
        "unchanged scene: zero dirty tiles"
    );

    let mut s_b = s_a.clone();
    s_b.root_alpha = 0.5;
    let dirty_changed = tc.invalidate(&s_b);
    assert!(
        !dirty_changed.is_empty(),
        "root_alpha change should invalidate tiles"
    );
}
