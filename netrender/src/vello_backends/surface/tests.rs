// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

use super::*;
use vello_sparse_common::{kurbo::Shape, peniko::Compose};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const NONE: [u8; 4] = [0; 4];
// 24 wide, 12 tall: three tile rows, so unbounded modes are seen in rows
// the source never touches.
const W: u32 = 24;
const H: u32 = 12;

fn draw(shape: SurfaceShape, paint: SurfacePaint) -> SurfaceItem {
    SurfaceItem::Draw(SurfaceDraw {
        shape,
        paint,
        transform: Affine::IDENTITY,
        paint_transform: Affine::IDENTITY,
    })
}

fn rect_draw(rect: Rect, color: Color) -> SurfaceItem {
    draw(SurfaceShape::Rect(rect), SurfacePaint::Solid(color))
}

fn batch(items: Vec<SurfaceItem>) -> SurfaceBatch {
    SurfaceBatch { items }
}

fn layer(blend: BlendMode, clip: Option<Rect>) -> SurfaceItem {
    let mut layer = SurfaceLayer::new(blend);
    layer.clips = clip.into_iter().map(clip_of).collect();
    SurfaceItem::PushLayer(layer)
}

fn clip_of(rect: Rect) -> SurfaceClip {
    SurfaceClip {
        path: rect.to_path(0.1),
        rule: Fill::NonZero,
    }
}

fn pixel(surface: &CpuSurface, x: u32, y: u32) -> [u8; 4] {
    let mut out = [0; 4];
    surface.read([x, y, 1, 1], &mut out).unwrap();
    out
}

fn mode(compose: Compose) -> BlendMode {
    BlendMode::new(Mix::Normal, compose)
}

/// A non-finite curve: the flattener refuses it at any size.
fn unflattenable() -> BezPath {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.curve_to((1e300, 0.0), (0.0, 1e300), (8.0, 4.0));
    path.close_path();
    path
}

const DST_RECT: Rect = Rect::new(0.0, 0.0, 12.0, H as f64);
const SRC_RECT: Rect = Rect::new(8.0, 0.0, 20.0, 4.0);

/// `dst` fills columns 0..12 of every row; `blend` then draws `src` on
/// columns 8..20 of rows 0..4.
fn composite(blend: BlendMode, dst: Color, src: Color, clip: Option<Rect>) -> CpuSurface {
    let mut surface = CpuSurface::new(W, H).unwrap();
    assert!(
        !surface
            .apply(&batch(vec![rect_draw(DST_RECT, dst)]))
            .unwrap()
            .backdrop
    );
    let items = vec![
        layer(blend, clip),
        rect_draw(SRC_RECT, src),
        SurfaceItem::PopLayer,
    ];
    assert_eq!(
        surface.apply(&batch(items)).unwrap().backdrop,
        reads_backdrop(blend)
    );
    surface
}

/// Porter-Duff factors (Fa for source, Fb for destination).
fn factors(compose: Compose, a_src: f32, a_dst: f32) -> (f32, f32) {
    match compose {
        Compose::Clear => (0.0, 0.0),
        Compose::Copy => (1.0, 0.0),
        Compose::Dest => (0.0, 1.0),
        Compose::SrcOver => (1.0, 1.0 - a_src),
        Compose::DestOver => (1.0 - a_dst, 1.0),
        Compose::SrcIn => (a_dst, 0.0),
        Compose::DestIn => (0.0, a_src),
        Compose::SrcOut => (1.0 - a_dst, 0.0),
        Compose::DestOut => (0.0, 1.0 - a_src),
        Compose::SrcAtop => (a_dst, 1.0 - a_src),
        Compose::DestAtop => (1.0 - a_dst, a_src),
        Compose::Xor => (1.0 - a_dst, 1.0 - a_src),
        Compose::Plus | Compose::PlusLighter => (1.0, 1.0),
    }
}

fn expected(compose: Compose, src: [u8; 4], dst: [u8; 4]) -> [f32; 4] {
    let (fa, fb) = factors(
        compose,
        f32::from(src[3]) / 255.0,
        f32::from(dst[3]) / 255.0,
    );
    std::array::from_fn(|i| (f32::from(src[i]) * fa + f32::from(dst[i]) * fb).min(255.0))
}

#[test]
fn every_porter_duff_mode_composites_against_the_retained_pixels() {
    let colours = [
        (Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 0, 255)),
        (
            Color::from_rgba8(255, 0, 0, 128),
            Color::from_rgba8(0, 0, 255, 96),
        ),
    ];
    let composes = [
        Compose::Clear,
        Compose::Copy,
        Compose::Dest,
        Compose::SrcOver,
        Compose::DestOver,
        Compose::SrcIn,
        Compose::DestIn,
        Compose::SrcOut,
        Compose::DestOut,
        Compose::SrcAtop,
        Compose::DestAtop,
        Compose::Xor,
        Compose::Plus,
    ];
    for (dst_colour, src_colour) in colours {
        // Measure the premultiplied inputs as the renderer stores them.
        let dst = pixel(
            &composite(mode(Compose::SrcOver), dst_colour, Color::TRANSPARENT, None),
            2,
            1,
        );
        let mut alone = CpuSurface::new(W, H).unwrap();
        alone
            .apply(&batch(vec![rect_draw(SRC_RECT, src_colour)]))
            .unwrap();
        let src = pixel(&alone, 16, 1);
        for compose in composes {
            let surface = composite(mode(compose), dst_colour, src_colour, None);
            // (x, y, source present, destination present)
            for (x, y, s, d) in [
                (2, 1, false, true),
                (10, 1, true, true),
                (16, 1, true, false),
                (22, 1, false, false),
                (2, 9, false, true),
                (10, 9, false, true),
                (16, 9, false, false),
            ] {
                let want = expected(
                    compose,
                    if s { src } else { NONE },
                    if d { dst } else { NONE },
                );
                let got = pixel(&surface, x, y);
                let close = got
                    .iter()
                    .zip(want)
                    .all(|(&g, w)| (f32::from(g) - w).abs() <= 2.0);
                assert!(
                    close,
                    "{compose:?} at ({x},{y}): got {got:?}, want {want:?}"
                );
            }
        }
    }
}

#[test]
fn blend_modes_read_the_retained_pixels() {
    let cases = [
        (Mix::Multiply, [0, 0, 0, 255]),
        (Mix::Screen, [255, 0, 255, 255]),
        (Mix::Darken, [0, 0, 0, 255]),
        (Mix::Lighten, [255, 0, 255, 255]),
        (Mix::Difference, [255, 0, 255, 255]),
    ];
    for (mix, both) in cases {
        let blend = BlendMode::new(mix, Compose::SrcOver);
        let red = Color::from_rgb8(255, 0, 0);
        let surface = composite(blend, red, Color::from_rgb8(0, 0, 255), None);
        let got = [
            pixel(&surface, 2, 1),
            pixel(&surface, 10, 1),
            pixel(&surface, 16, 1),
        ];
        assert_eq!(got, [RED, both, BLUE], "{mix:?}");
    }
}

#[test]
fn clipped_unbounded_modes_keep_pixels_outside_the_clip() {
    let clip = Rect::new(0.0, 0.0, f64::from(W), 2.0);
    let red = Color::from_rgb8(255, 0, 0);
    let surface = composite(
        mode(Compose::Copy),
        red,
        Color::from_rgb8(0, 0, 255),
        Some(clip),
    );
    assert_eq!(
        [
            pixel(&surface, 2, 0),
            pixel(&surface, 10, 0),
            pixel(&surface, 22, 0)
        ],
        [NONE, BLUE, NONE]
    );
    assert_eq!(
        [
            pixel(&surface, 2, 3),
            pixel(&surface, 10, 3),
            pixel(&surface, 16, 3)
        ],
        [RED, RED, NONE]
    );
    assert_eq!([pixel(&surface, 2, 9), pixel(&surface, 10, 9)], [RED, RED]);
}

#[test]
fn a_nested_mode_composites_against_its_parent_not_the_surface() {
    let mut surface = CpuSurface::new(W, H).unwrap();
    surface
        .apply(&batch(vec![rect_draw(
            DST_RECT,
            Color::from_rgb8(255, 0, 0),
        )]))
        .unwrap();
    let items = vec![
        layer(
            mode(Compose::SrcOver),
            Some(Rect::new(0.0, 0.0, f64::from(W), 2.0)),
        ),
        layer(mode(Compose::DestOut), None),
        rect_draw(SRC_RECT, Color::from_rgb8(0, 0, 255)),
        SurfaceItem::PopLayer,
        SurfaceItem::PopLayer,
    ];
    assert!(!surface.apply(&batch(items)).unwrap().backdrop);
    assert_eq!(pixel(&surface, 10, 0), RED);
}

#[test]
fn the_backdrop_copy_is_bit_exact() {
    let (w, h) = (300, 23);
    let translucent: Vec<u8> = (0..w * h)
        .flat_map(|i: u32| {
            let a = (i * 7 % 256) as u8;
            let m = u32::from(a) + 1;
            [(i * 13 % m) as u8, (i * 29 % m) as u8, (i * 3 % m) as u8, a]
        })
        .collect();
    let opaque: Vec<u8> = (0..w * h)
        .flat_map(|i: u32| [i as u8, (i >> 3) as u8, (i * 5) as u8, 255])
        .collect();
    for pixels in [translucent, opaque] {
        let mut surface = CpuSurface::new(w, h).unwrap();
        surface.write([0, 0, w, h], &pixels).unwrap();
        let generation = surface.generation();
        let empty = batch(vec![
            layer(mode(Compose::DestOver), None),
            SurfaceItem::PopLayer,
        ]);
        assert!(surface.apply(&empty).unwrap().backdrop);
        assert_eq!(surface.pixmap().data_as_u8_slice(), &pixels[..]);
        // The source-over path leaves untouched pixels exact too.
        let nothing = batch(vec![rect_draw(
            Rect::new(0.0, 0.0, 4.0, 4.0),
            Color::TRANSPARENT,
        )]);
        assert!(!surface.apply(&nothing).unwrap().backdrop);
        assert_eq!(surface.pixmap().data_as_u8_slice(), &pixels[..]);
        assert_eq!(surface.generation(), generation + 2);
    }
}

#[test]
fn unflattenable_items_are_refused_alone() {
    let mut surface = CpuSurface::new(16, 4).unwrap();
    let green = SurfacePaint::Solid(Color::from_rgb8(0, 255, 0));
    let bad = || SurfaceShape::Fill {
        path: unflattenable(),
        rule: Fill::NonZero,
    };
    let mut bad_clip = SurfaceLayer::new(BlendMode::default());
    bad_clip.clips = vec![SurfaceClip {
        path: unflattenable(),
        rule: Fill::NonZero,
    }];
    let mut blur = SurfaceLayer::new(BlendMode::default());
    blur.filter = Some(SurfaceFilter::Blur {
        std_dev_x: 1.0,
        std_dev_y: 1.0,
    });
    let items = vec![
        rect_draw(Rect::new(0.0, 0.0, 4.0, 4.0), Color::from_rgb8(255, 0, 0)),
        draw(bad(), green.clone()),
        // A refused clip takes its layer's contents with it.
        SurfaceItem::PushLayer(bad_clip),
        rect_draw(Rect::new(4.0, 0.0, 8.0, 4.0), Color::from_rgb8(0, 255, 0)),
        SurfaceItem::PopLayer,
        // Inside a filter layer, only the bad draw goes.
        SurfaceItem::PushLayer(blur),
        draw(bad(), green),
        SurfaceItem::PopLayer,
        rect_draw(Rect::new(12.0, 0.0, 16.0, 4.0), Color::from_rgb8(0, 0, 255)),
    ];
    assert_eq!(surface.apply(&batch(items)).unwrap().refused, vec![1, 2, 6]);
    let got = [
        pixel(&surface, 1, 1),
        pixel(&surface, 6, 1),
        pixel(&surface, 14, 1),
    ];
    assert_eq!(got, [RED, NONE, BLUE]);
}

#[test]
fn paints_strokes_filters_and_opacity_draw() {
    let mut surface = CpuSurface::new(W, H).unwrap();
    let mut texture = SurfacePixmap::new(1, 1);
    texture.data_as_u8_slice_mut().copy_from_slice(&BLUE);
    let image = SurfacePaint::Image(SurfaceImage {
        pixels: Arc::new(texture),
        extend_x: Extend::Repeat,
        extend_y: Extend::Repeat,
        quality: ImageQuality::Low,
        alpha: 1.0,
    });
    let mut line = BezPath::new();
    line.move_to((0.0, 10.5));
    line.line_to((f64::from(W), 10.5));
    let stroke = SurfaceShape::Stroke {
        path: line,
        stroke: Stroke::new(1.0),
    };
    let mut half = SurfaceLayer::new(BlendMode::default());
    half.opacity = 0.5;
    let mut blur = SurfaceLayer::new(BlendMode::default());
    blur.filter = Some(SurfaceFilter::Blur {
        std_dev_x: 2.0,
        std_dev_y: 2.0,
    });
    let items = vec![
        draw(SurfaceShape::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)), image),
        draw(stroke, SurfacePaint::Solid(Color::from_rgb8(255, 0, 0))),
        SurfaceItem::PushLayer(half),
        rect_draw(Rect::new(8.0, 0.0, 12.0, 4.0), Color::from_rgb8(255, 0, 0)),
        SurfaceItem::PopLayer,
        SurfaceItem::PushLayer(blur),
        rect_draw(Rect::new(16.0, 0.0, 20.0, 4.0), Color::from_rgb8(255, 0, 0)),
        SurfaceItem::PopLayer,
    ];
    surface.apply(&batch(items)).unwrap();
    assert_eq!(pixel(&surface, 1, 1), BLUE);
    assert_eq!(pixel(&surface, 5, 10), RED);
    assert!((i16::from(pixel(&surface, 10, 1)[3]) - 128).abs() <= 1);
    let spill = pixel(&surface, 21, 1)[3];
    assert!(
        spill > 0 && spill < 255,
        "blur spills past the rect: {spill}"
    );
}

#[test]
fn regions_and_layers_are_checked() {
    let mut surface = CpuSurface::new(4, 4).unwrap();
    assert_eq!(
        surface.read([3, 3, 2, 1], &mut [0; 8]),
        Err(SurfaceError::Region)
    );
    assert_eq!(
        surface.write([0, 0, 1, 1], &[0; 3]),
        Err(SurfaceError::Region)
    );
    assert_eq!(
        surface.write([0, 0, 1, 1], &[9, 0, 0, 8]),
        Err(SurfaceError::NotPremultiplied)
    );
    let open = batch(vec![layer(BlendMode::default(), None)]);
    assert_eq!(surface.apply(&open), Err(SurfaceError::UnbalancedLayers));
    assert!(CpuSurface::new(0, 4).is_err());
    assert!(CpuSurface::new(70_000, 4).is_err());
    surface.write([1, 1, 1, 1], &BLUE).unwrap();
    assert_eq!(pixel(&surface, 1, 1), BLUE);
    surface.clear();
    assert_eq!(pixel(&surface, 1, 1), NONE);
}

/// Red everywhere, green on columns 16..24, then `blend` draws blue on
/// columns 8..20 of rows 0..2 inside clips rows 0..6 and columns 0..16.
fn two_clips(blend: BlendMode) -> CpuSurface {
    let mut surface = CpuSurface::new(W, H).unwrap();
    let full = Rect::new(0.0, 0.0, f64::from(W), f64::from(H));
    surface
        .apply(&batch(vec![rect_draw(full, Color::from_rgb8(255, 0, 0))]))
        .unwrap();
    let mut clipped = SurfaceLayer::new(blend);
    clipped.clips = vec![
        clip_of(Rect::new(0.0, 0.0, f64::from(W), 6.0)),
        clip_of(Rect::new(0.0, 0.0, 16.0, f64::from(H))),
    ];
    let items = vec![
        // Drawn in the same batch, before the layer: the split keeps it.
        rect_draw(
            Rect::new(16.0, 0.0, f64::from(W), f64::from(H)),
            Color::from_rgb8(0, 255, 0),
        ),
        SurfaceItem::PushLayer(clipped),
        rect_draw(Rect::new(8.0, 0.0, 20.0, 2.0), Color::from_rgb8(0, 0, 255)),
        SurfaceItem::PopLayer,
    ];
    surface.apply(&batch(items)).unwrap();
    surface
}

const GREEN: [u8; 4] = [0, 255, 0, 255];

#[test]
fn a_mode_reaches_exactly_the_intersection_of_its_clips() {
    let copy = two_clips(mode(Compose::Copy));
    // Inside both clips: the source, or cleared where it has none.
    assert_eq!(
        [pixel(&copy, 10, 1), pixel(&copy, 2, 1), pixel(&copy, 10, 4)],
        [BLUE, NONE, NONE]
    );
    // Outside either clip, including what the batch drew first: kept.
    assert_eq!(
        [pixel(&copy, 18, 1), pixel(&copy, 2, 8), pixel(&copy, 18, 8)],
        [GREEN, RED, GREEN]
    );

    let over = two_clips(mode(Compose::SrcOver));
    assert_eq!(
        [pixel(&over, 10, 1), pixel(&over, 2, 1), pixel(&over, 18, 1)],
        [BLUE, RED, GREEN]
    );

    let dest_out = two_clips(mode(Compose::DestOut));
    assert_eq!(
        [
            pixel(&dest_out, 10, 1),
            pixel(&dest_out, 2, 1),
            pixel(&dest_out, 18, 1)
        ],
        [NONE, RED, GREEN]
    );
}
