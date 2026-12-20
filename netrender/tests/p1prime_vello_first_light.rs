#![cfg(feature = "classic-vello")]

use vello::{
    AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene,
    kurbo::{Affine, Point, Rect},
    peniko::{Color, ColorStop, Fill, Gradient, color::ColorSpaceTag},
};

use netrender::boot;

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
        label: Some("p1' vello target"),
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
        label: Some("p1' vello storage view"),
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

fn channel_diff(a: u8, b: u8) -> u8 {
    (a as i16 - b as i16).unsigned_abs() as u8
}

fn assert_within_tol(actual: [u8; 4], expected: [u8; 4], tol: u8, where_: &str) {
    let max = [0, 1, 2, 3]
        .iter()
        .map(|&i| channel_diff(actual[i], expected[i]))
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
fn p1prime_01_vello_renders_red_rect() {
    let handles = boot().expect("wgpu boot");
    let device = &handles.device;
    let queue = &handles.queue;

    let mut renderer = Renderer::new(
        device,
        RendererOptions {
            use_cpu: false,
            antialiasing_support: AaSupport::area_only(),
            num_init_threads: None,
            pipeline_cache: None,
        },
    )
    .expect("vello::Renderer::new");

    let mut scene = Scene::new();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(255, 0, 0, 255),
        None,
        &Rect::new(0.0, 0.0, DIM as f64, DIM as f64),
    );

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p1' vello target"),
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
    let storage_view = target.create_view(&wgpu::TextureViewDescriptor {
        label: Some("p1' vello storage view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });

    renderer
        .render_to_texture(
            device,
            queue,
            &scene,
            &storage_view,
            &RenderParams {
                base_color: Color::from_rgba8(0, 0, 0, 0),
                width: DIM,
                height: DIM,
                antialiasing_method: AaConfig::Area,
            },
        )
        .expect("vello render_to_texture");

    let wgpu_device = netrender_device::WgpuDevice::with_external(handles.clone())
        .expect("WgpuDevice::with_external");
    let bytes = wgpu_device.read_rgba8_texture(&target, DIM, DIM);

    assert_eq!(bytes.len(), (DIM * DIM * 4) as usize);

    let mut max_diff: u8 = 0;
    let mut diff_count = 0usize;
    for chunk in bytes.chunks_exact(4) {
        for (i, &expected) in [255u8, 0, 0, 255].iter().enumerate() {
            let d = (chunk[i] as i16 - expected as i16).unsigned_abs() as u8;
            if d > 2 {
                diff_count += 1;
            }
            max_diff = max_diff.max(d);
        }
    }
    assert_eq!(
        diff_count, 0,
        "p1' first-light: {} channel values differ from (255,0,0,255) by >2 (max diff = {})",
        diff_count, max_diff
    );
}

#[test]
fn p1prime_02_alpha_storage_is_straight() {
    let handles = boot().expect("wgpu boot");
    let device = &handles.device;
    let queue = &handles.queue;

    let mut renderer = make_renderer(device);

    let mut scene = Scene::new();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(255, 0, 0, 128),
        None,
        &Rect::new(0.0, 0.0, DIM as f64, DIM as f64),
    );

    let (target, view) = make_target(device);
    renderer
        .render_to_texture(device, queue, &scene, &view, &render_params())
        .expect("vello render_to_texture (half-alpha)");

    let wgpu_device = netrender_device::WgpuDevice::with_external(handles.clone())
        .expect("WgpuDevice::with_external");
    let bytes = wgpu_device.read_rgba8_texture(&target, DIM, DIM);

    for &(x, y) in &[(8, 8), (32, 32), (DIM - 8, DIM - 8)] {
        let actual = read_pixel(&bytes, x, y);
        assert_within_tol(
            actual,
            [255, 0, 0, 128],
            2,
            &format!("straight-alpha pixel ({}, {})", x, y),
        );
    }
}

#[test]
fn p1prime_03_gradient_default_is_srgb_encoded() {
    let handles = boot().expect("wgpu boot");
    let device = &handles.device;
    let queue = &handles.queue;

    let mut renderer = make_renderer(device);

    fn render_gradient(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cs: Option<ColorSpaceTag>,
    ) -> wgpu::Texture {
        let mut scene = Scene::new();
        let mut grad = Gradient::new_linear(
            Point::new(0.0, (DIM as f64) / 2.0),
            Point::new(DIM as f64, (DIM as f64) / 2.0),
        )
        .with_stops([
            ColorStop::from((0.0, Color::from_rgba8(255, 0, 0, 255))),
            ColorStop::from((1.0, Color::from_rgba8(0, 0, 255, 255))),
        ]);
        if let Some(cs) = cs {
            grad = grad.with_interpolation_cs(cs);
        }
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &grad,
            None,
            &Rect::new(0.0, 0.0, DIM as f64, DIM as f64),
        );
        let (target, view) = make_target(device);
        renderer
            .render_to_texture(device, queue, &scene, &view, &render_params())
            .expect("vello render_to_texture (gradient)");
        target
    }

    let wgpu_device = netrender_device::WgpuDevice::with_external(handles.clone())
        .expect("WgpuDevice::with_external");

    let target_default = render_gradient(&mut renderer, device, queue, None);
    let bytes_default = wgpu_device.read_rgba8_texture(&target_default, DIM, DIM);
    let mid_default = read_pixel(&bytes_default, DIM / 2, DIM / 2);
    assert_within_tol(
        mid_default,
        [128, 0, 128, 255],
        4,
        "default sRGB-encoded gradient midpoint",
    );

    let target_linear = render_gradient(
        &mut renderer,
        device,
        queue,
        Some(ColorSpaceTag::LinearSrgb),
    );
    let bytes_linear = wgpu_device.read_rgba8_texture(&target_linear, DIM, DIM);
    let mid_linear = read_pixel(&bytes_linear, DIM / 2, DIM / 2);
    assert_within_tol(
        mid_linear,
        mid_default,
        2,
        "LinearSrgb override should equal default (vello GPU path ignores interpolation_cs)",
    );
}

#[cfg(feature = "linear-light-canary")]
#[test]
fn p1prime_03_canary_linear_light_is_honored() {
    let handles = boot().expect("wgpu boot");
    let device = &handles.device;
    let queue = &handles.queue;

    let mut renderer = make_renderer(device);

    fn render_gradient(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cs: Option<ColorSpaceTag>,
    ) -> wgpu::Texture {
        let mut scene = Scene::new();
        let mut grad = Gradient::new_linear(
            Point::new(0.0, (DIM as f64) / 2.0),
            Point::new(DIM as f64, (DIM as f64) / 2.0),
        )
        .with_stops([
            ColorStop::from((0.0, Color::from_rgba8(255, 0, 0, 255))),
            ColorStop::from((1.0, Color::from_rgba8(0, 0, 255, 255))),
        ]);
        if let Some(cs) = cs {
            grad = grad.with_interpolation_cs(cs);
        }
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &grad,
            None,
            &Rect::new(0.0, 0.0, DIM as f64, DIM as f64),
        );
        let (target, view) = make_target(device);
        renderer
            .render_to_texture(device, queue, &scene, &view, &render_params())
            .expect("vello render_to_texture (gradient)");
        target
    }

    let wgpu_device = netrender_device::WgpuDevice::with_external(handles.clone())
        .expect("WgpuDevice::with_external");

    let target_default = render_gradient(&mut renderer, device, queue, None);
    let bytes_default = wgpu_device.read_rgba8_texture(&target_default, DIM, DIM);
    let mid_default = read_pixel(&bytes_default, DIM / 2, DIM / 2);

    let target_linear = render_gradient(
        &mut renderer,
        device,
        queue,
        Some(ColorSpaceTag::LinearSrgb),
    );
    let bytes_linear = wgpu_device.read_rgba8_texture(&target_linear, DIM, DIM);
    let mid_linear = read_pixel(&bytes_linear, DIM / 2, DIM / 2);

    let max_chan_diff = (0..3)
        .map(|i| (mid_default[i] as i32 - mid_linear[i] as i32).abs())
        .max()
        .unwrap_or(0);

    eprintln!(
        "R9-CANARY: mid_default={:?} mid_linear={:?} max_chan_diff={}",
        mid_default, mid_linear, max_chan_diff
    );

    assert!(
        max_chan_diff >= 16,
        "R9-CANARY RED: vello GPU compute path still ignores `interpolation_cs`. \
         mid_default={mid_default:?}, mid_linear={mid_linear:?}, \
         max_chan_diff={max_chan_diff}. R9 (Scene::interpolation_color_space wrap) \
         remains blocked. Re-run on the next vello bump."
    );

    eprintln!(
        "R9-CANARY GREEN: vello GPU path now honors interpolation_cs. \
         Ship the Scene::interpolation_color_space wrap (rasterizer \
         plan §3.3 + §6.3) and retire both this canary and \
         `p1prime_03_gradient_default_is_srgb_encoded`."
    );
}
