#![cfg(feature = "replay-cpu")]

//! Shadows as every renderer draws them, against the picture CSS defines.

use netrender::vello_backends::{CpuSession, SparseResourceLimits};
use netrender::Scene;
use paint_list_api::*;
use paint_list_render::translate_paint_cmd_stream;

const WIDTH: usize = 110;
const HEIGHT: usize = 90;

fn around(
    [width, height]: [f32; 2],
    clip_mode: BoxShadowClipMode,
    corner: f32,
    blur: f32,
    spread: f32,
) -> ShadowItem {
    let (x, y) = (WIDTH as f32 / 2.0, HEIGHT as f32 / 2.0);
    let bounds = LayoutRect::new(
        LayoutPoint::new(x - width / 2.0, y - height / 2.0),
        LayoutPoint::new(x + width / 2.0, y + height / 2.0),
    );
    let corner = LayoutSize::new(corner, corner);
    ShadowItem {
        placement: CommonPlacement::new(bounds),
        box_bounds: bounds,
        offset: LayoutVector2D::new(3.0, 5.0),
        color: ColorF::new(0.0, 0.0, 0.0, 0.8),
        blur_radius: blur,
        spread_radius: spread,
        border_radius: BorderRadius {
            top_left: corner,
            top_right: corner,
            bottom_right: corner,
            bottom_left: corner,
        },
        clip_mode,
    }
}

fn scene(commands: &[PaintCmd]) -> Scene {
    let size = DeviceIntSize::new(WIDTH as i32, HEIGHT as i32);
    let translated = translate_paint_cmd_stream(size, commands, &[], &[]).expect("translated");
    assert!(translated.box_shadow_masks.is_empty(), "no picture is asked of the host");
    translated.scene
}

/// How opaque each pixel is, from 0 to 1.
fn drawn(commands: &[PaintCmd]) -> Vec<f32> {
    let mut session = CpuSession::new(SparseResourceLimits::default());
    let frame = session.render(&scene(commands)).expect("drawn");
    opacity(frame.data_as_u8_slice())
}

fn opacity(pixels: &[u8]) -> Vec<f32> {
    pixels
        .chunks_exact(4)
        .map(|pixel| f32::from(pixel[3]) / 255.0)
        .collect()
}

#[derive(Clone, Copy)]
struct Outline {
    edges: [f32; 4],
    corner: f32,
}

/// How much of each pixel lies inside a rounded box.
fn covered(outline: Option<Outline>) -> Vec<f32> {
    let Some(Outline { edges: [left, top, right, bottom], corner }) = outline else {
        return vec![0.0; WIDTH * HEIGHT];
    };
    let inside = |x: f32, y: f32| {
        let (across, down) = ((x - left).min(right - x), (y - top).min(bottom - y));
        across >= 0.0
            && down >= 0.0
            && (across >= corner || down >= corner || (corner - across).hypot(corner - down) <= corner)
    };
    (0..WIDTH * HEIGHT)
        .map(|index| {
            let (x, y) = ((index % WIDTH) as f32, (index / WIDTH) as f32);
            let hits = (0..25)
                .filter(|part| {
                    let (across, down) = ((part % 5) as f32, (part / 5) as f32);
                    inside(x + (across + 0.5) / 5.0, y + (down + 0.5) / 5.0)
                })
                .count();
            hits as f32 / 25.0
        })
        .collect()
}

/// A Gaussian blur, one axis after the other.
fn blurred(picture: Vec<f32>, deviation: f32) -> Vec<f32> {
    if deviation <= 0.0 {
        return picture;
    }
    let reach = (deviation * 4.0).ceil() as isize;
    let weights: Vec<f32> = (-reach..=reach)
        .map(|at| (-(at as f32).powi(2) / (2.0 * deviation * deviation)).exp())
        .collect();
    let whole: f32 = weights.iter().sum();
    let along = |picture: &[f32], across: bool| -> Vec<f32> {
        (0..WIDTH * HEIGHT)
            .map(|index| {
                let (x, y) = ((index % WIDTH) as isize, (index / WIDTH) as isize);
                let sum: f32 = weights
                    .iter()
                    .zip(-reach..=reach)
                    .map(|(weight, by)| {
                        let (x, y) = if across { (x + by, y) } else { (x, y + by) };
                        let here =
                            (0..WIDTH as isize).contains(&x) && (0..HEIGHT as isize).contains(&y);
                        if here {
                            weight * picture[y as usize * WIDTH + x as usize]
                        } else {
                            0.0
                        }
                    })
                    .sum();
                sum / whole
            })
            .collect()
    };
    along(&along(&picture, true), false)
}

/// The shadow as CSS defines it, computed pixel by pixel, for corners that are all alike.
fn defined(shadow: &ShadowItem) -> Vec<f32> {
    let inset = shadow.clip_mode == BoxShadowClipMode::Inset;
    let spread = if inset { -shadow.spread_radius } else { shadow.spread_radius };
    let LayoutRect { min, max, .. } = shadow.box_bounds;
    let corner = shadow.border_radius.top_left.width;
    let edge = Outline { edges: [min.x, min.y, max.x, max.y], corner };
    let cast = [
        min.x + shadow.offset.x - spread,
        min.y + shadow.offset.y - spread,
        max.x + shadow.offset.x + spread,
        max.y + shadow.offset.y + spread,
    ];
    let size = (cast[2] - cast[0]).min(cast[3] - cast[1]);
    let corner = if corner < spread {
        corner + spread * (1.0 + (corner / spread - 1.0).powi(3))
    } else {
        (corner + spread).max(0.0)
    };
    let shape = (size > 0.0).then(|| Outline { edges: cast, corner: corner.min(size / 2.0) });
    covered(Some(edge))
        .into_iter()
        .zip(blurred(covered(shape), shadow.blur_radius * 0.5))
        .map(|(edge, shape)| {
            shadow.color.a * if inset { edge * (1.0 - shape) } else { (1.0 - edge) * shape }
        })
        .collect()
}

/// The largest difference in any pixel, as a share of the shadow's own opacity.
fn apart(one: &[f32], other: &[f32], full: f32) -> f32 {
    one.iter()
        .zip(other)
        .map(|(one, other)| (one - other).abs() / full)
        .fold(0.0, f32::max)
}

fn mostly_apart(one: &[f32], other: &[f32], full: f32) -> f32 {
    let all: f32 = one.iter().zip(other).map(|(one, other)| (one - other).abs()).sum();
    all / full / one.len() as f32
}

const BOXES: [([f32; 2], f32); 5] = [
    ([60.0, 40.0], 0.0),
    ([60.0, 40.0], 6.0),
    ([60.0, 40.0], 20.0),
    ([60.0, 10.0], 0.0),
    ([12.0, 12.0], 6.0),
];

/// Without a blur they are exact but for the edges. Vello's blur is an approximation, which is
/// furthest off in the corners and in boxes that are narrower than the blur.
#[test]
fn shadows_look_as_css_defines_them() {
    let mut wrong = Vec::new();
    for clip_mode in [BoxShadowClipMode::Outset, BoxShadowClipMode::Inset] {
        for (size, corner) in BOXES {
            for (blur, spread) in [(0.0, 3.0), (0.0, 0.0), (4.0, 0.0), (16.0, -2.0), (16.0, 4.0)] {
                let shadow = around(size, clip_mode, corner, blur, spread);
                let picture = drawn(&[PaintCmd::DrawShadow(shadow.clone())]);
                let defined = defined(&shadow);
                let most = apart(&picture, &defined, shadow.color.a);
                let mean = mostly_apart(&picture, &defined, shadow.color.a);
                let allowed = if blur > 0.0 { 0.26 } else { 0.07 };
                if most >= allowed || mean >= 0.03 {
                    let case = format!("{clip_mode:?} {size:?} {corner} {blur} {spread}");
                    wrong.push(format!("{most} and {mean}: {case}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_spread_that_leaves_nothing_fills_or_vanishes() {
    for blur in [0.0, 6.0] {
        let shadow = |clip_mode, spread| {
            drawn(&[PaintCmd::DrawShadow(around([60.0, 40.0], clip_mode, 6.0, blur, spread))])
        };
        let full = shadow(BoxShadowClipMode::Inset, 60.0);
        assert!((full[HEIGHT / 2 * WIDTH + WIDTH / 2] - 0.8).abs() < 0.01);
        let gone = shadow(BoxShadowClipMode::Outset, -60.0);
        assert!(gone.iter().all(|pixel| *pixel == 0.0));
    }
}

#[test]
fn numbers_that_are_none_draw_nothing() {
    let mut odd = around([60.0, 40.0], BoxShadowClipMode::Outset, 0.0, 4.0, 0.0);
    odd.offset.x = f32::NAN;
    assert!(scene(&[PaintCmd::DrawShadow(odd)]).ops.is_empty());
}

/// The blur and the clip both follow the transform: half the size, drawn twice as large,
/// is the same picture.
#[test]
fn a_shadow_scales_with_its_box() {
    let whole = around([60.0, 40.0], BoxShadowClipMode::Outset, 6.0, 12.0, 2.0);
    let half = |by: f32| by / 2.0;
    let mut small = whole.clone();
    let LayoutRect { min, max, .. } = whole.box_bounds;
    small.box_bounds = LayoutRect::new(
        LayoutPoint::new(half(min.x), half(min.y)),
        LayoutPoint::new(half(max.x), half(max.y)),
    );
    small.placement = CommonPlacement::new(small.box_bounds);
    small.offset = LayoutVector2D::new(half(whole.offset.x), half(whole.offset.y));
    small.blur_radius = half(whole.blur_radius);
    small.spread_radius = half(whole.spread_radius);
    let corner = LayoutSize::new(3.0, 3.0);
    small.border_radius = BorderRadius {
        top_left: corner,
        top_right: corner,
        bottom_right: corner,
        bottom_left: corner,
    };
    let scaled = drawn(&[
        PaintCmd::PushTransform(TransformSpec {
            origin: LayoutPoint::new(0.0, 0.0),
            transform: LayoutTransform::scale(2.0, 2.0, 1.0),
            kind: TransformKind::Standard,
        }),
        PaintCmd::DrawShadow(small),
        PaintCmd::PopTransform,
    ]);
    let whole = drawn(&[PaintCmd::DrawShadow(whole)]);
    assert!(apart(&scaled, &whole, 0.8) < 0.01);
}

/// The desktop renderer and the portable one on the same graphics card.
#[cfg(feature = "replay-hybrid")]
#[test]
fn every_renderer_draws_the_same_shadows() {
    use netrender::vello_backends::HybridSession;
    use netrender::{ColorLoad, NetrenderOptions};

    let handles = netrender::boot().expect("a graphics card");
    let desktop = netrender::create_netrender_instance(
        handles.clone(),
        NetrenderOptions { tile_cache_size: Some(32), enable_vello: true, ..Default::default() },
    )
    .expect("a renderer");
    let target = handles.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadows"),
        size: wgpu::Extent3d {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let read = || {
        opacity(&desktop.wgpu_device.read_rgba8_texture(&target, WIDTH as u32, HEIGHT as u32))
    };
    let mut portable = HybridSession::new(&handles.device, &handles.queue, Default::default())
        .expect("a session");
    let mut wrong = Vec::new();
    for clip_mode in [BoxShadowClipMode::Outset, BoxShadowClipMode::Inset] {
        for (size, corner) in BOXES {
            for (blur, spread) in [(0.0, 3.0), (16.0, 4.0)] {
                let shadow = around(size, clip_mode, corner, blur, spread);
                let commands = [PaintCmd::DrawShadow(shadow)];
                let scene = scene(&commands);
                let expected = drawn(&commands);
                let mut check = |by: &str| {
                    let off = apart(&read(), &expected, 0.8);
                    if off >= 0.06 {
                        let case = format!("{clip_mode:?} {size:?} {corner} {blur} {spread}");
                        wrong.push(format!("{off}: {by} {case}"));
                    }
                };
                desktop
                    .render_vello_checked(&scene, &view, ColorLoad::Clear(wgpu::Color::TRANSPARENT))
                    .expect("drawn on the desktop");
                check("desktop");
                let mut encoder = handles.device.create_command_encoder(&Default::default());
                portable
                    .render(&scene, &handles.device, &handles.queue, &mut encoder, &target)
                    .expect("drawn portably");
                handles.queue.submit([encoder.finish()]);
                check("portable");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
