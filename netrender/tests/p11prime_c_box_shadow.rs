#![cfg(feature = "classic-vello")]

use netrender::{ColorLoad, NetrenderOptions, Scene, boot, create_netrender_instance};

const DIM: u32 = 64;
const TILE_SIZE: u32 = 64;

fn make_target(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p11c target"),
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
        label: Some("p11c view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, view)
}

fn read_pixel(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * DIM + x) * 4) as usize;
    [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
}

#[test]
fn p11c_01_card_with_drop_shadow() {
    let handles = boot().expect("wgpu boot");
    let renderer = create_netrender_instance(
        handles.clone(),
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    const SHADOW_KEY: u64 = 0xCAFE_C0DE;
    renderer.build_box_shadow_mask(
        SHADOW_KEY,
        DIM,
        [16.0, 16.0, 48.0, 48.0],
        4.0,
        2.0,
        false,
    );

    let mut scene = Scene::new(DIM, DIM);
    scene.push_image_full(
        18.0,
        18.0,
        50.0,
        50.0,
        [0.0, 0.0, 1.0, 1.0],
        [0.1, 0.1, 0.1, 0.5],
        SHADOW_KEY,
        0,
        netrender::NO_CLIP,
    );
    scene.push_rect(16.0, 16.0, 48.0, 48.0, [1.0, 1.0, 1.0, 1.0]);

    let (target, view) = make_target(&handles.device);
    renderer.render_vello(&scene, &view, ColorLoad::Clear(wgpu::Color::BLACK));

    let bytes = renderer.wgpu_device.read_rgba8_texture(&target, DIM, DIM);

    let bg = read_pixel(&bytes, 4, 4);
    assert!(
        bg[3] >= 240 && bg[0] < 16 && bg[1] < 16 && bg[2] < 16,
        "far background (4, 4): {:?} should be opaque black",
        bg
    );

    let halo = read_pixel(&bytes, 49, 49);
    assert!(
        halo[3] >= 240,
        "halo (49, 49): {:?} should be opaque (over black bg)",
        halo
    );
    assert!(
        halo[0] < 80 && halo[1] < 80 && halo[2] < 80,
        "halo (49, 49): {:?} should be dark gray (shadow over black)",
        halo
    );

    let far_halo = read_pixel(&bytes, 52, 52);
    assert!(
        far_halo[3] >= 240,
        "far halo (52, 52): {:?} should be opaque (over black bg)",
        far_halo
    );
}

#[test]
fn p11c_02_blur_radius_extends_halo() {
    const D: u32 = 128;
    const TILE: u32 = 64;

    fn make_target_d(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p11c_02 target"),
            size: wgpu::Extent3d {
                width: D,
                height: D,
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
            label: Some("p11c_02 view"),
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });
        (texture, view)
    }

    fn read_pixel_d(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * D + x) * 4) as usize;
        [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
    }

    fn render_shadow_only(blur_radius_px: f32) -> Vec<u8> {
        let handles = boot().expect("wgpu boot");
        let renderer = create_netrender_instance(
            handles.clone(),
            NetrenderOptions {
                tile_cache_size: Some(TILE),
                enable_vello: true,
                ..Default::default()
            },
        )
        .expect("create_netrender_instance");

        const KEY: u64 = 0xBEEF_BEEF;
        let bounds = [48.0_f32, 48.0, 80.0, 80.0];
        renderer.build_box_shadow_mask(KEY, D, bounds, 0.0, blur_radius_px, false);

        let mut scene = Scene::new(D, D);
        scene.push_image_full(
            0.0,
            0.0,
            D as f32,
            D as f32,
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
            KEY,
            0,
            netrender::NO_CLIP,
        );

        let (target, view) = make_target_d(&handles.device);
        renderer.render_vello(&scene, &view, ColorLoad::Clear(wgpu::Color::WHITE));
        renderer.wgpu_device.read_rgba8_texture(&target, D, D)
    }

    let small = render_shadow_only(2.0);
    let small_probe = read_pixel_d(&small, 88, 64);
    assert!(
        small_probe[0] > 240,
        "2px blur, 8 px outside card: {:?} should be near-white",
        small_probe,
    );

    let large = render_shadow_only(16.0);
    let large_probe = read_pixel_d(&large, 88, 64);
    assert!(
        large_probe[0] < 230,
        "16px blur, 8 px outside card: {:?} should be visibly shaded",
        large_probe,
    );
    let darkening = small_probe[0] as i16 - large_probe[0] as i16;
    assert!(
        darkening >= 25,
        "large blur should be ≥ 25 levels darker than small at probe; \
         small={:?} large={:?} (delta={})",
        small_probe,
        large_probe,
        darkening,
    );
}
