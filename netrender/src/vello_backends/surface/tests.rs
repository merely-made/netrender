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

fn rect_draw(rect: Rect, color: Color) -> SurfaceItem {
    SurfaceItem::Draw(SurfaceDraw {
        shape: SurfaceShape::Rect(rect),
        paint: SurfacePaint::Solid(color),
        transform: Affine::IDENTITY,
        paint_transform: Affine::IDENTITY,
    })
}

fn pixel(surface: &CpuSurface, x: u32, y: u32) -> [u8; 4] {
    let mut out = [0; 4];
    surface.read([x, y, 1, 1], &mut out).unwrap();
    out
}

/// Red on the left 0..12, then `blend` draws blue on 8..20 of a 24-wide surface.
fn composite(blend: BlendMode, clip: Option<Rect>) -> CpuSurface {
    let mut surface = CpuSurface::new(24, 4).unwrap();
    let dst = SurfaceBatch {
        items: vec![rect_draw(
            Rect::new(0.0, 0.0, 12.0, 4.0),
            Color::from_rgb8(255, 0, 0),
        )],
    };
    assert!(!surface.apply(&dst).unwrap().backdrop);
    let mut layer = SurfaceLayer::new(blend);
    layer.clip = clip.map(|rect| (rect.to_path(0.1), Fill::NonZero));
    let src = SurfaceBatch {
        items: vec![
            SurfaceItem::PushLayer(layer),
            rect_draw(Rect::new(8.0, 0.0, 20.0, 4.0), Color::from_rgb8(0, 0, 255)),
            SurfaceItem::PopLayer,
        ],
    };
    assert_eq!(surface.apply(&src).unwrap().backdrop, reads_backdrop(blend));
    surface
}

#[test]
fn every_porter_duff_mode_composites_against_the_retained_pixels() {
    // (mode, dst only at x=2, both at x=10, src only at x=16, neither at x=22)
    let cases = [
        (Compose::Clear, NONE, NONE, NONE),
        (Compose::Copy, NONE, BLUE, BLUE),
        (Compose::Dest, RED, RED, NONE),
        (Compose::SrcOver, RED, BLUE, BLUE),
        (Compose::DestOver, RED, RED, BLUE),
        (Compose::SrcIn, NONE, BLUE, NONE),
        (Compose::DestIn, NONE, RED, NONE),
        (Compose::SrcOut, NONE, NONE, BLUE),
        (Compose::DestOut, RED, NONE, NONE),
        (Compose::SrcAtop, RED, BLUE, NONE),
        (Compose::DestAtop, NONE, RED, BLUE),
        (Compose::Xor, RED, NONE, BLUE),
        (Compose::Plus, RED, [255, 0, 255, 255], BLUE),
    ];
    for (compose, dst_only, both, src_only) in cases {
        let surface = composite(BlendMode::new(Mix::Normal, compose), None);
        let got = [
            pixel(&surface, 2, 1),
            pixel(&surface, 10, 1),
            pixel(&surface, 16, 1),
            pixel(&surface, 22, 1),
        ];
        assert_eq!(got, [dst_only, both, src_only, NONE], "{compose:?}");
    }
}

#[test]
fn blend_modes_read_the_retained_pixels() {
    let surface = composite(BlendMode::new(Mix::Multiply, Compose::SrcOver), None);
    assert_eq!(pixel(&surface, 10, 1), [0, 0, 0, 255]);
    assert_eq!(pixel(&surface, 2, 1), RED);
    assert_eq!(pixel(&surface, 16, 1), BLUE);
}

#[test]
fn clipped_unbounded_modes_keep_pixels_outside_the_clip() {
    let clip = Rect::new(0.0, 0.0, 24.0, 2.0);
    let surface = composite(BlendMode::new(Mix::Normal, Compose::Copy), Some(clip));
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
}

#[test]
fn the_backdrop_copy_is_bit_exact() {
    let mut surface = CpuSurface::new(37, 23).unwrap();
    let pixels: Vec<u8> = (0..37 * 23)
        .flat_map(|i: u32| {
            let a = (i * 7 % 256) as u8;
            [
                (i * 13) as u8 % a.max(1),
                (i * 29) as u8 % a.max(1),
                (i * 3) as u8 % a.max(1),
                a,
            ]
        })
        .collect();
    surface.write([0, 0, 37, 23], &pixels).unwrap();
    let empty = SurfaceBatch {
        items: vec![
            SurfaceItem::PushLayer(SurfaceLayer::new(BlendMode::new(
                Mix::Normal,
                Compose::DestOver,
            ))),
            SurfaceItem::PopLayer,
        ],
    };
    assert!(surface.apply(&empty).unwrap().backdrop);
    assert_eq!(surface.pixmap().data_as_u8_slice(), &pixels[..]);
}

#[test]
fn an_unflattenable_path_is_refused_alone() {
    // A curve beyond f32 range cannot be flattened.
    let mut zigzag = BezPath::new();
    zigzag.move_to((0.0, 0.0));
    zigzag.curve_to((1e300, 0.0), (0.0, 1e300), (8.0, 4.0));
    zigzag.close_path();
    let mut surface = CpuSurface::new(16, 4).unwrap();
    let batch = SurfaceBatch {
        items: vec![
            rect_draw(Rect::new(0.0, 0.0, 4.0, 4.0), Color::from_rgb8(255, 0, 0)),
            SurfaceItem::Draw(SurfaceDraw {
                shape: SurfaceShape::Fill {
                    path: zigzag,
                    rule: Fill::NonZero,
                },
                paint: SurfacePaint::Solid(Color::from_rgb8(0, 255, 0)),
                transform: Affine::IDENTITY,
                paint_transform: Affine::IDENTITY,
            }),
            rect_draw(Rect::new(12.0, 0.0, 16.0, 4.0), Color::from_rgb8(0, 0, 255)),
        ],
    };
    assert_eq!(surface.apply(&batch).unwrap().refused, vec![1]);
    assert_eq!([pixel(&surface, 1, 1), pixel(&surface, 14, 1)], [RED, BLUE]);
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
    let open = SurfaceBatch {
        items: vec![SurfaceItem::PushLayer(SurfaceLayer::new(
            BlendMode::default(),
        ))],
    };
    assert_eq!(surface.apply(&open), Err(SurfaceError::UnbalancedLayers));
    assert!(CpuSurface::new(0, 4).is_err());
    assert!(CpuSurface::new(70_000, 4).is_err());
    surface.write([1, 1, 1, 1], &BLUE).unwrap();
    assert_eq!(pixel(&surface, 1, 1), BLUE);
    surface.clear();
    assert_eq!(pixel(&surface, 1, 1), NONE);
}
