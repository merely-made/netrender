#![cfg(feature = "classic-vello")]

use std::path::{Path, PathBuf};

use netrender::{ColorLoad, NetrenderOptions, Scene, boot, create_netrender_instance};

const DIM: u32 = 256;
const TILE_SIZE: u32 = 64;

fn oracle_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("oracle")
        .join("p2")
}

fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let file =
        std::fs::File::open(path).unwrap_or_else(|e| panic!("opening {}: {}", path.display(), e));
    let dec = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = dec.read_info().expect("png read_info");
    let info = reader.info();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    let (w, h) = (info.width, info.height);
    let mut buf = vec![0u8; reader.output_buffer_size()];
    reader.next_frame(&mut buf).expect("png decode");
    (w, h, buf)
}

fn make_target(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p7' integration target"),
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
        label: Some("p7' integration storage view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, view)
}

fn assert_matches_oracle(name: &str, actual: &[u8]) {
    let oracle_path = oracle_dir().join(format!("{name}.png"));
    let (ow, oh, oracle) = read_png(&oracle_path);
    assert_eq!((ow, oh), (DIM, DIM), "{name}: oracle size mismatch");
    assert_eq!(
        actual.len(),
        oracle.len(),
        "{name}: readback length mismatch"
    );
    let mut diff_count = 0usize;
    let mut max_diff = 0u8;
    for (i, (a, b)) in actual.iter().zip(oracle.iter()).enumerate() {
        let d = (*a as i16 - *b as i16).unsigned_abs() as u8;
        if d > 0 {
            diff_count += 1;
            if diff_count < 4 {
                let pi = i / 4;
                let (x, y) = (pi as u32 % ow, pi as u32 / ow);
                let chan = ['R', 'G', 'B', 'A'][i % 4];
                eprintln!(
                    "  {} ({}, {}): {} actual {} oracle {}",
                    name, x, y, chan, *a, *b
                );
            }
        }
        max_diff = max_diff.max(d);
    }
    assert_eq!(
        diff_count, 0,
        "{name}: {diff_count} channel values differ from oracle (max diff = {max_diff})"
    );
}

fn render_through_renderer(scene: &Scene) -> Vec<u8> {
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

    let (target, view) = make_target(&device);
    renderer.render_vello(scene, &view, ColorLoad::default());

    renderer.wgpu_device.read_rgba8_texture(&target, DIM, DIM)
}

#[test]
fn p7prime_renderer_p2_01_solid_red() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    let actual = render_through_renderer(&scene);
    assert_matches_oracle("p2_01_solid_red", &actual);
}

#[test]
fn p7prime_renderer_p2_04_blue_over_red() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [1.0, 0.0, 0.0, 1.0]);
    scene.push_rect(0.0, 0.0, 128.0, 128.0, [0.0, 0.0, 1.0, 1.0]);
    let actual = render_through_renderer(&scene);
    assert_matches_oracle("p2_04_blue_over_red", &actual);
}

#[test]
fn p7prime_renderer_p2_05_four_quadrants() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, 128.0, 128.0, [1.0, 0.0, 0.0, 1.0]);
    scene.push_rect(128.0, 0.0, 256.0, 128.0, [0.0, 1.0, 0.0, 1.0]);
    scene.push_rect(0.0, 128.0, 128.0, 256.0, [0.0, 0.0, 1.0, 1.0]);
    scene.push_rect(128.0, 128.0, 256.0, 256.0, [1.0, 1.0, 0.0, 1.0]);
    let actual = render_through_renderer(&scene);
    assert_matches_oracle("p2_05_four_quadrants", &actual);
}

#[test]
fn p7prime_renderer_two_frames_share_state() {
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

    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, DIM as f32, DIM as f32, [0.0, 1.0, 0.0, 1.0]);

    let (tex_a, view_a) = make_target(&device);
    renderer.render_vello(&scene, &view_a, ColorLoad::default());
    let bytes_a = renderer.wgpu_device.read_rgba8_texture(&tex_a, DIM, DIM);

    let (tex_b, view_b) = make_target(&device);
    renderer.render_vello(&scene, &view_b, ColorLoad::default());
    let bytes_b = renderer.wgpu_device.read_rgba8_texture(&tex_b, DIM, DIM);

    assert_eq!(bytes_a, bytes_b, "second-frame output must match first");

    assert_eq!(
        renderer.vello_last_dirty_count(),
        Some(0),
        "second frame: zero dirty tiles"
    );
}
