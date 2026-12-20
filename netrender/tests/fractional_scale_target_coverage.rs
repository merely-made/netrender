#![cfg(feature = "classic-vello")]

use netrender::{ColorLoad, NetrenderOptions, Scene, boot, create_netrender_instance};

const TILE_SIZE: u32 = 64;

fn legacy_render_size(physical: u32, scale: f32) -> u32 {
    let viewport = (physical as f32 / scale) as u32;
    ((viewport as f32) * scale).round().max(1.0) as u32
}

fn host_viewport(physical: u32, scale: f32) -> u32 {
    (physical as f32 / scale) as u32
}

#[test]
fn legacy_size_already_matched_the_target_where_the_scale_divides_it() {
    for physical in [63u32, 64, 256, 511, 800, 801, 900, 1120, 1281, 1800] {
        assert_eq!(
            legacy_render_size(physical, 1.0),
            physical,
            "scale 1.0 into a {physical}px target must be the identity"
        );
    }
    for (physical, scale) in [
        (1800u32, 2.0f32),
        (1280, 2.0),
        (1120, 2.0),
        (800, 2.0),
        (512, 2.0),
        (1024, 2.0),
        (768, 3.0),
        (900, 3.0),
    ] {
        assert_eq!(
            legacy_render_size(physical, scale),
            physical,
            "scale {scale} divides {physical}, so it was already exact"
        );
    }
}

#[test]
fn legacy_size_fell_one_short_where_the_scale_does_not_divide_the_target() {
    assert_eq!(host_viewport(800, 1.8), 444);
    assert_eq!(legacy_render_size(800, 1.8), 799);
    assert_eq!(legacy_render_size(1120, 1.8), 1120);
    assert_eq!(legacy_render_size(1000, 1.5), 999);
    assert_eq!(legacy_render_size(1281, 2.5), 1280);
    assert_eq!(legacy_render_size(801, 2.0), 800);
    assert_eq!(legacy_render_size(64, 3.0), 63);
}

fn make_target(device: &wgpu::Device, dim: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scaled target coverage"),
        size: wgpu::Extent3d {
            width: dim,
            height: dim,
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
        label: Some("scaled target coverage storage view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, view)
}

fn render_scaled_square(physical: u32, scale: f32) -> Vec<u8> {
    let viewport = host_viewport(physical, scale);
    let handles = boot().expect("wgpu boot");
    let device = handles.device.clone();
    let renderer = create_netrender_instance(
        handles.clone(),
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let mut scene = Scene::new(viewport, viewport);
    let quarter = (viewport / 2) as f32;
    scene.push_rect(0.0, 0.0, quarter, quarter, [1.0, 0.0, 0.0, 1.0]);

    let (target, view) = make_target(&device, physical);
    renderer.render_vello_scaled(&scene, &view, ColorLoad::Clear(wgpu::Color::BLUE), scale);

    renderer
        .wgpu_device
        .read_rgba8_texture(&target, physical, physical)
}

fn untouched(bytes: &[u8], dim: u32) -> (usize, Option<(u32, u32)>) {
    let mut count = 0usize;
    let mut first = None;
    for y in 0..dim {
        for x in 0..dim {
            if bytes[((y * dim + x) * 4 + 3) as usize] == 0 {
                count += 1;
                first.get_or_insert((x, y));
            }
        }
    }
    (count, first)
}

fn pixel(bytes: &[u8], dim: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * dim + x) * 4) as usize;
    [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
}

#[test]
fn scaled_render_fills_a_fractionally_scaled_target() {
    const PHYSICAL: u32 = 800;
    const SCALE: f32 = 1.8;

    assert_eq!(legacy_render_size(PHYSICAL, SCALE), PHYSICAL - 1);

    let bytes = render_scaled_square(PHYSICAL, SCALE);
    let (count, first) = untouched(&bytes, PHYSICAL);
    assert_eq!(
        count, 0,
        "{count} pixels of the {PHYSICAL}x{PHYSICAL} target were never written \
         (first at {first:?}); the render stopped short of the texture"
    );

    let last = PHYSICAL - 1;
    assert_ne!(
        pixel(&bytes, PHYSICAL, last / 2, last)[3],
        0,
        "the last ROW is unpainted"
    );
    assert_ne!(
        pixel(&bytes, PHYSICAL, last, last / 2)[3],
        0,
        "the last COLUMN is unpainted"
    );
}

#[test]
fn scaled_render_is_unchanged_at_an_integer_scale() {
    const PHYSICAL: u32 = 1024;
    const SCALE: f32 = 2.0;

    assert_eq!(legacy_render_size(PHYSICAL, SCALE), PHYSICAL);

    let bytes = render_scaled_square(PHYSICAL, SCALE);
    let (count, first) = untouched(&bytes, PHYSICAL);
    assert_eq!(
        count, 0,
        "{count} pixels were never written (first at {first:?})"
    );

    let row = 100;
    let inside = pixel(&bytes, PHYSICAL, 0, row);
    let outside = pixel(&bytes, PHYSICAL, PHYSICAL - 1, row);
    assert_eq!(
        pixel(&bytes, PHYSICAL, 511, row),
        inside,
        "column 511 is not fully inside the square — the content moved"
    );
    assert_eq!(
        pixel(&bytes, PHYSICAL, 512, row),
        outside,
        "column 512 is not fully outside the square — the content moved"
    );
    assert!(
        inside[0] > inside[2],
        "the square should be red, got {inside:?}"
    );
    assert!(
        outside[2] > outside[0],
        "the ground should be blue, got {outside:?}"
    );
}
