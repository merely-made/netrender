#![cfg(feature = "classic-vello")]

use std::f32::consts::PI;
use std::path::{Path, PathBuf};

use netrender::{ColorLoad, NetrenderOptions, Scene, Transform, boot, create_netrender_instance};

const DIM: u32 = 256;
const TILE_SIZE: u32 = 64;

fn oracle_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("oracle")
        .join("p3")
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).expect("create oracle/p3 dir");
    let file = std::fs::File::create(path)
        .unwrap_or_else(|e| panic!("creating {}: {}", path.display(), e));
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png pixels");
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

fn should_regen() -> bool {
    std::env::var("NETRENDER_REGEN").is_ok_and(|v| v == "1")
}

fn oracle_path(name: &str, backend: wgpu::Backend) -> PathBuf {
    let backend_suffix = if backend == wgpu::Backend::Metal
        && matches!(name, "p3_04_rotate_45_diamond" | "p3_05_chain_trs")
    {
        ".metal"
    } else {
        ""
    };
    oracle_dir().join(format!("{name}{backend_suffix}.png"))
}

fn run_scene_golden(name: &str, scene: Scene) {
    let [vw, vh] = [scene.viewport_width, scene.viewport_height];

    let handles = boot().expect("wgpu boot");
    let backend = handles.adapter.get_info().backend;
    let device = handles.device.clone();
    let renderer = create_netrender_instance(
        handles,
        NetrenderOptions {
            tile_cache_size: Some(TILE_SIZE),
            enable_vello: true,
            ..Default::default()
        },
    )
    .expect("create_netrender_instance");

    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(name),
        size: wgpu::Extent3d {
            width: vw,
            height: vh,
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
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some(name),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });

    renderer.render_vello(&scene, &target_view, ColorLoad::default());

    let actual = renderer.wgpu_device.read_rgba8_texture(&target_tex, vw, vh);

    let oracle_path = oracle_path(name, backend);
    if should_regen() || !oracle_path.exists() {
        write_png(&oracle_path, vw, vh, &actual);
        println!("  captured oracle: {}", oracle_path.display());
        return;
    }

    let (ow, oh, oracle) = read_png(&oracle_path);
    assert_eq!((ow, oh), (vw, vh), "{name}: oracle size mismatch");
    assert_eq!(
        actual.len(),
        oracle.len(),
        "{name}: readback length mismatch"
    );

    const TOL: u8 = 2;
    let mut over_tol = 0usize;
    let mut max_diff: u8 = 0;
    for (actual, expected) in actual.chunks_exact(4).zip(oracle.chunks_exact(4)) {
        if actual[3] == 0 && expected[3] == 0 {
            continue;
        }
        for (&actual, &expected) in actual.iter().zip(expected) {
            let d = actual.abs_diff(expected);
            over_tol += usize::from(d > TOL);
            max_diff = max_diff.max(d);
        }
    }
    assert_eq!(
        over_tol, 0,
        "{name}: {over_tol} channel values differ from oracle by >{TOL} (max diff = {max_diff}); \
         re-run with NETRENDER_REGEN=1 to update oracle"
    );
}

#[test]
fn p3_00_p2_regression_solid_red() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, 256.0, 256.0, [1.0, 0.0, 0.0, 1.0]);
    run_scene_golden("p3_00_p2_regression_solid_red", scene);
}

#[test]
fn p3_01_translate_offset() {
    let mut scene = Scene::new(DIM, DIM);
    let tid = scene.push_transform(Transform::translate_2d(96.0, 96.0));
    scene.push_rect_transformed(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0], tid);
    run_scene_golden("p3_01_translate_offset", scene);
}

#[test]
fn p3_02_scale_up() {
    let mut scene = Scene::new(DIM, DIM);
    let tid = scene.push_transform(Transform::scale_2d(128.0, 128.0));
    scene.push_rect_transformed(0.0, 0.0, 1.0, 1.0, [0.0, 1.0, 0.0, 1.0], tid);
    run_scene_golden("p3_02_scale_up", scene);
}

#[test]
fn p3_03_clip_center() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect_clipped(
        0.0,
        0.0,
        256.0,
        256.0,
        [1.0, 0.0, 0.0, 1.0],
        0,
        [64.0, 64.0, 192.0, 192.0],
    );
    run_scene_golden("p3_03_clip_center", scene);
}

#[test]
fn p3_04_rotate_45_diamond() {
    let mut scene = Scene::new(DIM, DIM);
    let tid = scene.push_transform(
        Transform::translate_2d(-45.0, -45.0)
            .then(&Transform::rotate_2d(PI / 4.0))
            .then(&Transform::translate_2d(128.0, 128.0)),
    );
    scene.push_rect_transformed(0.0, 0.0, 90.0, 90.0, [1.0, 1.0, 1.0, 1.0], tid);
    run_scene_golden("p3_04_rotate_45_diamond", scene);
}

#[test]
fn p3_05_chain_trs() {
    let mut scene = Scene::new(DIM, DIM);
    let tid = scene.push_transform(
        Transform::scale_2d(64.0, 64.0)
            .then(&Transform::rotate_2d(PI / 6.0))
            .then(&Transform::translate_2d(128.0, 96.0)),
    );
    scene.push_rect_clipped(
        0.0,
        0.0,
        1.0,
        1.0,
        [1.0, 1.0, 0.0, 1.0],
        tid,
        [48.0, 48.0, 208.0, 208.0],
    );
    run_scene_golden("p3_05_chain_trs", scene);
}

#[test]
fn p3_06_two_layers() {
    let mut scene = Scene::new(DIM, DIM);
    scene.push_rect(0.0, 0.0, 256.0, 256.0, [0.0, 0.0, 1.0, 1.0]);
    let tid = scene.push_transform(Transform::translate_2d(96.0, 96.0));
    scene.push_rect_transformed(0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0], tid);
    run_scene_golden("p3_06_two_layers", scene);
}
