use netrender::{ColorLoad, NetrenderOptions, Renderer, Scene, boot, create_netrender_instance};
use paint_list_api::{
    AlphaType, BorderRadius, BoxShadowClipMode, ClipKind, ClipSpec, ColorF, CommonPlacement,
    DeviceIntSize, EngineId, IdNamespace, ImageItem, ImageKey, ImageRendering, ImageResource,
    LayoutPoint, LayoutRect, LayoutSize, LayoutVector2D, PaintCmd, PaintEnvelope, RectItem,
    ShadowItem,
};
use paint_list_render::{translate_live_paint_list, translate_paint_cmds_to_fragment};
use std::sync::Arc;

const SIZE: u32 = 96;

fn renderer() -> Renderer {
    create_netrender_instance(
        boot().expect("wgpu device"),
        NetrenderOptions {
            enable_vello: true,
            tile_cache_size: Some(32),
            ..Default::default()
        },
    )
    .unwrap()
}

fn render(renderer: &Renderer, scene: &Scene) -> Vec<u8> {
    let texture = renderer
        .wgpu_device
        .core
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("live paint regression target"),
            size: wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    renderer.render_vello(scene, &view, ColorLoad::Clear(wgpu::Color::WHITE));
    renderer
        .wgpu_device
        .read_rgba8_texture(&texture, SIZE, SIZE)
}

fn pixel(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let start = ((y * SIZE + x) * 4) as usize;
    bytes[start..start + 4].try_into().unwrap()
}

fn bounds(x0: f32, y0: f32, x1: f32, y1: f32) -> LayoutRect {
    LayoutRect::new(LayoutPoint::new(x0, y0), LayoutPoint::new(x1, y1))
}

fn envelope(commands: Vec<PaintCmd>, images: Vec<ImageResource>) -> PaintEnvelope {
    PaintEnvelope {
        engine: EngineId::GENET,
        viewport: DeviceIntSize::new(SIZE as i32, SIZE as i32),
        generation: 0,
        commands,
        fonts: Vec::new(),
        images,
    }
}

#[test]
fn translated_images_reuse_tiles_and_redraw_on_replacement_and_removal() {
    let renderer = renderer();
    let key = ImageKey::new(IdNamespace(3), 6);
    let control = PaintCmd::DrawRect(RectItem {
        placement: CommonPlacement::new(bounds(68.0, 68.0, 84.0, 84.0)),
        color: ColorF::new(0.0, 1.0, 0.0, 1.0),
    });
    let image = PaintCmd::DrawImage(ImageItem {
        placement: CommonPlacement::new(bounds(8.0, 8.0, 24.0, 24.0)),
        image_key: key,
        image_rendering: ImageRendering::Auto,
        alpha_type: AlphaType::Alpha,
        color: ColorF::WHITE,
    });
    let frame = |data: Option<Arc<Vec<u8>>>| {
        let paint = match data {
            Some(data) => envelope(
                vec![control.clone(), image.clone()],
                vec![ImageResource {
                    key,
                    width: 1,
                    height: 1,
                    data,
                }],
            ),
            None => envelope(vec![control.clone()], vec![]),
        };
        let scene = translate_live_paint_list(&paint).unwrap().scene;
        render(&renderer, &scene)
    };

    let red = Arc::new(vec![255, 0, 0, 255]);
    assert_eq!(pixel(&frame(Some(red.clone())), 16, 16), [255, 0, 0, 255]);
    assert_eq!(pixel(&frame(Some(red)), 16, 16), [255, 0, 0, 255]);
    assert_eq!(renderer.vello_last_dirty_count(), Some(0));

    let replacement = frame(Some(Arc::new(vec![0, 0, 255, 255])));
    assert_eq!(pixel(&replacement, 16, 16), [0, 0, 255, 255]);
    assert_eq!(pixel(&replacement, 76, 76), [0, 255, 0, 255]);
    assert_eq!(renderer.vello_last_dirty_count(), Some(1));
    assert_eq!(pixel(&frame(None), 16, 16), [255; 4]);
    assert_eq!(renderer.vello_last_dirty_count(), Some(1));
}

#[test]
fn a_rounded_background_is_one_shape_that_looks_like_its_clip_layer() {
    let renderer = renderer();
    let corner = |radius| LayoutSize::new(radius, radius);
    let area = bounds(10.0, 14.0, 74.0, 62.0);
    let clip = PaintCmd::PushClip(ClipSpec {
        kind: ClipKind::RoundedRect {
            rect: area,
            radius: BorderRadius {
                top_left: corner(4.0),
                top_right: corner(0.0),
                bottom_right: corner(18.0),
                bottom_left: corner(200.0),
            },
            clip_out: false,
        },
    });
    let fill = |color| {
        PaintCmd::DrawRect(RectItem {
            placement: CommonPlacement::new(area),
            color,
        })
    };
    let blue = fill(ColorF::new(0.0, 0.0, 1.0, 0.75));
    let clear = fill(ColorF::new(0.0, 0.0, 0.0, 0.0));
    let scene = |commands| {
        translate_live_paint_list(&envelope(commands, vec![]))
            .unwrap()
            .scene
    };
    let shape = scene(vec![clip.clone(), blue.clone(), PaintCmd::PopClip]);
    let layer = scene(vec![clip, blue, clear, PaintCmd::PopClip]);
    assert_eq!((shape.ops.len(), layer.ops.len()), (1, 4));

    let (shape, layer) = (render(&renderer, &shape), render(&renderer, &layer));
    let furthest = shape.iter().zip(&layer).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(furthest <= Some(2), "channels differ by {furthest:?}");
    assert_eq!(
        pixel(&shape, 73, 15),
        pixel(&shape, 40, 40),
        "a sharp corner"
    );
    assert_eq!(pixel(&shape, 11, 61), [255; 4], "a round corner");
}

#[test]
fn blurred_shadows_draw_in_order_and_clip_to_the_correct_side() {
    let renderer = renderer();
    let make_shadow = |box_bounds, clip_mode, offset| {
        let radius = LayoutSize::new(6.0, 6.0);
        PaintCmd::DrawShadow(ShadowItem {
            placement: CommonPlacement::new(box_bounds),
            box_bounds,
            offset,
            color: ColorF::BLACK,
            blur_radius: 8.0,
            spread_radius: 0.0,
            border_radius: BorderRadius {
                top_left: radius,
                top_right: radius,
                bottom_right: radius,
                bottom_left: radius,
            },
            clip_mode,
        })
    };
    let paint = envelope(
        vec![
            make_shadow(
                bounds(16.0, 16.0, 40.0, 40.0),
                BoxShadowClipMode::Outset,
                LayoutVector2D::new(0.0, 0.0),
            ),
            make_shadow(
                bounds(52.0, 52.0, 80.0, 80.0),
                BoxShadowClipMode::Inset,
                LayoutVector2D::new(4.0, 4.0),
            ),
        ],
        vec![],
    );
    let frame = translate_live_paint_list(&paint).unwrap();
    assert!(frame.box_shadow_masks.is_empty());
    let bytes = render(&renderer, &frame.scene);
    let fragment_id = renderer
        .register_fragment(translate_paint_cmds_to_fragment(&paint.commands, &[], &[]).unwrap())
        .expect("register the shadow fragment");
    let mut placed = Scene::new(SIZE, SIZE);
    placed.place_fragment(fragment_id, netrender::Transform::IDENTITY);
    assert_eq!(render(&renderer, &placed), bytes);
    assert_eq!(
        pixel(&bytes, 28, 28),
        [255; 4],
        "outset shadow inside the element"
    );
    assert!(pixel(&bytes, 28, 14)[0] < 235, "missing outset halo");
    assert!(pixel(&bytes, 53, 66)[0] < 120, "missing inset edge");
    assert_eq!(
        pixel(&bytes, 51, 66),
        [255; 4],
        "inset shadow outside the element"
    );
    assert!(
        pixel(&bytes, 66, 66)[0] > 245,
        "inset shadow filled the opening"
    );
    assert_eq!(pixel(&bytes, 52, 52), [255; 4], "sharp inset clip corner");
}
