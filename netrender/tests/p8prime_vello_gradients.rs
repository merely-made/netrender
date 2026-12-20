#![cfg(feature = "classic-vello")]

use netrender::{Scene, boot, vello_rasterizer::scene_to_vello};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, peniko::Color};

const DIM: u32 = 64;

fn make_renderer(device: &wgpu::Device) -> Renderer {
    Renderer::new(
        device,
        RendererOptions {
            use_cpu: false,
            antialiasing_support: AaSupport::area_only(),
            num_init_threads: None,
            pipeline_cache: None,
        },
    )
    .expect("vello::Renderer::new")
}

fn make_target(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p8' gradient target"),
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
        label: Some("p8' gradient storage view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, view)
}

fn render_params() -> RenderParams {
    RenderParams {
        base_color: Color::from_rgba8(0, 0, 0, 0),
        width: DIM,
        height: DIM,
        antialiasing_method: AaConfig::Area,
    }
}

fn read_pixel(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * DIM + x) * 4) as usize;
    [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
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

fn render_scene(scene: &Scene) -> Vec<u8> {
    let handles = boot().expect("wgpu boot");
    let device = &handles.device;
    let queue = &handles.queue;
    let mut renderer = make_renderer(device);

    let vscene = scene_to_vello(scene);
    let (target, view) = make_target(device);
    renderer
        .render_to_texture(device, queue, &vscene, &view, &render_params())
        .expect("vello render_to_texture");

    let wgpu_device = netrender_device::WgpuDevice::with_external(handles.clone())
        .expect("WgpuDevice::with_external");
    wgpu_device.read_rgba8_texture(&target, DIM, DIM)
}

#[test]
fn p8prime_01_linear_red_to_blue() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_linear_gradient(
        0.0,
        0.0,
        DIM as f32,
        DIM as f32,
        [0.0, (DIM as f32) / 2.0],
        [DIM as f32, (DIM as f32) / 2.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    );

    let bytes = render_scene(&scene);

    let expected_at = |x: u32| -> [u8; 4] {
        let t = (x as f32 + 0.5) / DIM as f32;
        let r = ((1.0 - t) * 255.0).round() as u8;
        let b = (t * 255.0).round() as u8;
        [r, 0, b, 255]
    };

    for &x in &[1u32, 16, 32, 48, 62] {
        assert_within_tol(
            read_pixel(&bytes, x, 32),
            expected_at(x),
            4,
            &format!("linear lerp at x = {}", x),
        );
    }
}

#[test]
fn p8prime_02_radial_circular_red_to_transparent() {
    let mut scene = Scene::new(DIM, DIM);
    let r = (DIM as f32) / 2.0;
    scene.push_radial_gradient(
        0.0,
        0.0,
        DIM as f32,
        DIM as f32,
        [r, r],
        [r, r],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
    );

    let bytes = render_scene(&scene);

    let center = read_pixel(&bytes, 32, 32);
    assert!(
        center[0] >= 240 && center[3] >= 240 && center[1] < 16 && center[2] < 16,
        "radial center at (32, 32): {:?} not near (255, 0, 0, 255)",
        center
    );

    let corner = read_pixel(&bytes, 1, 1);
    assert!(
        corner[3] < 16,
        "radial corner at (1, 1): {:?} not near transparent",
        corner
    );
}

#[test]
fn p8prime_04_radial_elliptical() {
    let mut scene = Scene::new(DIM, DIM);
    let cx = (DIM as f32) / 2.0;
    let cy = (DIM as f32) / 2.0;
    let rx = (DIM as f32) / 2.0;
    let ry = (DIM as f32) / 4.0;
    scene.push_radial_gradient(
        0.0,
        0.0,
        DIM as f32,
        DIM as f32,
        [cx, cy],
        [rx, ry],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
    );

    let bytes = render_scene(&scene);

    let center = read_pixel(&bytes, 32, 32);
    assert!(
        center[0] >= 240 && center[3] >= 240,
        "elliptical center at (32, 32): {:?} not near (255, 0, 0, 255)",
        center
    );

    let near_y = read_pixel(&bytes, 32, 28);
    assert!(
        near_y[0] >= 240 && near_y[3] >= 170 && near_y[3] <= 210,
        "elliptical near-center along y at (32, 28): {:?} expected red ~191α",
        near_y
    );
    let mid_y = read_pixel(&bytes, 32, 20);
    assert!(
        mid_y[3] > 30 && mid_y[3] < 100,
        "elliptical at (32, 20): {:?} not partial alpha",
        mid_y
    );
    let edge_y = read_pixel(&bytes, 32, 16);
    assert!(
        edge_y[3] < 16,
        "elliptical y-edge at (32, 16): {:?} not transparent",
        edge_y
    );
    let outside = read_pixel(&bytes, DIM - 1, 16);
    assert!(
        outside[3] < 8,
        "outside ellipse at ({}, 16): {:?} not transparent",
        DIM - 1,
        outside
    );
}

#[test]
fn p8prime_03_conic_red_to_blue_seam_zero() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_conic_gradient(
        0.0,
        0.0,
        DIM as f32,
        DIM as f32,
        [(DIM as f32) / 2.0, (DIM as f32) / 2.0],
        0.0,
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    );

    let bytes = render_scene(&scene);

    let east = read_pixel(&bytes, 60, 32);
    assert!(
        east[0] >= 200 && east[2] < 50,
        "conic just-past-seam (east) at (60, 32): {:?} not red-dominant",
        east
    );

    let west = read_pixel(&bytes, 4, 32);
    assert_within_tol(west, [128, 0, 128, 255], 8, "conic midpoint (west)");
}

#[test]
fn p8prime_05_repeating_linear_tiles() {
    let grad = |repeat: bool| netrender::SceneGradient {
        x0: 0.0,
        y0: 0.0,
        x1: DIM as f32,
        y1: DIM as f32,
        kind: netrender::GradientKind::Linear,
        repeat,
        params: [
            0.0,
            (DIM as f32) / 2.0,
            (DIM as f32) / 2.0,
            (DIM as f32) / 2.0,
        ],
        stops: vec![
            netrender::GradientStop {
                offset: 0.0,
                color: [1.0, 0.0, 0.0, 1.0],
            },
            netrender::GradientStop {
                offset: 1.0,
                color: [0.0, 0.0, 1.0, 1.0],
            },
        ],
        transform_id: 0,
        clip_rect: netrender::NO_CLIP,
        clip_corner_radii: [0.0; 4],
    };
    let sx = (DIM as f32 * 0.75) as u32;

    let mut repeating = Scene::new(DIM, DIM);
    repeating.push_gradient(grad(true));
    let rep = read_pixel(&render_scene(&repeating), sx, DIM / 2);

    let mut clamped = Scene::new(DIM, DIM);
    clamped.push_gradient(grad(false));
    let pad = read_pixel(&render_scene(&clamped), sx, DIM / 2);

    assert!(
        rep[0] > 80 && rep[2] > 80,
        "repeating gradient shows the mid-pattern (purple) at 1.5 periods: {rep:?}"
    );
    assert!(
        pad[0] < 40 && pad[2] > 200,
        "non-repeating gradient clamps to blue past the last stop: {pad:?}"
    );
}
