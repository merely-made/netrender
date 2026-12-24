use super::*;
use crate::tile_cache::TileCoord;

const TILE: u32 = 64;
const SIDE: u32 = 256;

pub(super) fn indexed(scene: &Scene) -> TileCache {
    let mut cache = TileCache::new(TILE);
    cache.invalidate(scene);
    cache
}

pub(super) fn lower_tile(
    scene: &Scene,
    cache: &TileCache,
    coord: TileCoord,
    scale: Option<f32>,
) -> vello::Scene {
    let ops = filter_scene_to_tile_indices(scene, cache.op_indices(coord));
    crate::vello_rasterizer::scene_to_vello_with_tile(
        &crate::vello_rasterizer::SceneView::from_scene(scene),
        ops.iter().copied(),
        &Default::default(),
        &Default::default(),
        cache.tile_world_rect(coord).zip(scale),
    )
}

pub(super) fn assert_near_parts_paint_every_pixel(scene: &Scene) {
    let handles = crate::boot().expect("wgpu boot");
    let mut renderer = vello::Renderer::new(
        &handles.device,
        vello::RendererOptions {
            use_cpu: false,
            antialiasing_support: vello::AaSupport::area_only(),
            num_init_threads: None,
            pipeline_cache: None,
        },
    )
    .unwrap();
    let cache = indexed(scene);
    for (label, background) in [
        ("opaque", Color::BLACK),
        ("transparent", Color::TRANSPARENT),
    ] {
        for scale in [1.0, 0.75, 1.5] {
            let [reference, actual] = [false, true].map(|near| {
                let tiles = lower_tiles(scene, &cache, scale, near);
                paint(&handles, &mut renderer, &tiles, background)
            });
            let differences: Vec<_> = reference
                .chunks_exact(4)
                .zip(actual.chunks_exact(4))
                .enumerate()
                .filter(|(_, (a, b))| a[3] != b[3] || (a[3] != 0 && a[..3] != b[..3]))
                .map(|(i, (a, b))| (i % SIDE as usize, i / SIDE as usize, a.to_vec(), b.to_vec()))
                .collect();
            assert!(
                differences.is_empty(),
                "{} pixels differ on {label} at scale {scale}: {:?}",
                differences.len(),
                &differences[..differences.len().min(12)]
            );
            assert!(
                actual
                    .chunks_exact(4)
                    .any(|p| p[3] != 0 && (p[0] != 0 || p[1] != 0 || p[2] != 0)),
                "the scene must paint"
            );
        }
    }
}

fn lower_tiles(scene: &Scene, cache: &TileCache, scale: f32, near: bool) -> vello::Scene {
    let mut master = vello::Scene::new();
    for row in 0..scene.viewport_height.div_ceil(TILE) as i32 {
        for col in 0..scene.viewport_width.div_ceil(TILE) as i32 {
            let [x0, y0, x1, y1] = cache.tile_world_rect((col, row)).unwrap().map(f64::from);
            let clip = Rect::new(x0, y0, x1, y1);
            master.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &clip);
            let tile = lower_tile(scene, cache, (col, row), near.then_some(scale));
            master.append(&tile, None);
            master.pop_layer();
        }
    }
    let mut scaled = vello::Scene::new();
    scaled.append(&master, Some(Affine::scale(scale as f64)));
    scaled
}

fn paint(
    handles: &netrender_device::WgpuHandles,
    renderer: &mut vello::Renderer,
    scene: &vello::Scene,
    background: Color,
) -> Vec<u8> {
    let texture = handles.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    renderer
        .render_to_texture(
            &handles.device,
            &handles.queue,
            scene,
            &texture.create_view(&wgpu::TextureViewDescriptor::default()),
            &vello::RenderParams {
                base_color: background,
                width: SIDE,
                height: SIDE,
                antialiasing_method: vello::AaConfig::Area,
            },
        )
        .unwrap();
    netrender_device::WgpuDevice::with_external(handles.clone())
        .unwrap()
        .read_rgba8_texture(&texture, SIDE, SIDE)
}
