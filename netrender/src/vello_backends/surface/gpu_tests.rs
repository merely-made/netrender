// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The GPU surface against the CPU reference, on the shared device.

use super::*;
use vello_sparse_common::{
    kurbo::Shape,
    peniko::{ColorStop, Compose},
};

const W: u32 = 40;
const H: u32 = 24;

fn renderer() -> Option<GpuSurfaceRenderer> {
    match crate::boot() {
        Ok(handles) => Some(GpuSurfaceRenderer::new(&handles.device, &handles.queue)),
        Err(error) => {
            eprintln!("no GPU device, skipped: {error:?}");
            None
        }
    }
}

fn draw(shape: SurfaceShape, paint: SurfacePaint, transform: Affine) -> SurfaceItem {
    SurfaceItem::Draw(SurfaceDraw {
        shape,
        paint,
        transform,
        paint_transform: transform,
    })
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64, color: Color) -> SurfaceItem {
    draw(
        SurfaceShape::Rect(Rect::new(x0, y0, x1, y1)),
        SurfacePaint::Solid(color),
        Affine::IDENTITY,
    )
}

fn layer(blend: BlendMode, clips: &[Rect]) -> SurfaceItem {
    let mut layer = SurfaceLayer::new(blend);
    layer.clips = clips
        .iter()
        .map(|r| SurfaceClip {
            path: r.to_path(0.1),
            rule: Fill::NonZero,
        })
        .collect();
    SurfaceItem::PushLayer(layer)
}

/// Deterministic premultiplied pixels.
fn pattern(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let mut seed = 0x2545_f491_u32;
    for _ in 0..w * h {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [a, r, g, b] = seed.to_le_bytes();
        let scale = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
        out.extend_from_slice(&[scale(r), scale(g), scale(b), a]);
    }
    out
}

fn cpu_pixels(surface: &CpuSurface) -> Vec<u8> {
    surface.pixmap().data_as_u8_slice().to_vec()
}

fn gpu_pixels(r: &GpuSurfaceRenderer, surface: &GpuSurface) -> Vec<u8> {
    let mut out = vec![0; (W * H * 4) as usize];
    surface.read(r, [0, 0, W, H], &mut out).unwrap();
    out
}

fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

/// Apply each batch to both surfaces and return the largest channel difference.
fn parity(r: &mut GpuSurfaceRenderer, batches: &[SurfaceBatch]) -> u8 {
    let mut cpu = CpuSurface::new(W, H).unwrap();
    let mut gpu = GpuSurface::new(r, W, H).unwrap();
    for batch in batches {
        let a = cpu.apply(batch).unwrap();
        let b = gpu.apply(r, batch).unwrap();
        assert_eq!(a, b);
    }
    max_diff(&cpu_pixels(&cpu), &gpu_pixels(r, &gpu))
}

#[test]
fn backdrop_identity_blit_is_bit_exact() {
    let Some(mut r) = renderer() else { return };
    let pixels = pattern(W, H);
    let mut cpu = CpuSurface::new(W, H).unwrap();
    let mut gpu = GpuSurface::new(&r, W, H).unwrap();
    cpu.write([0, 0, W, H], &pixels).unwrap();
    gpu.write(&r, [0, 0, W, H], &pixels).unwrap();
    // An empty multiply layer forces the backdrop copy and changes nothing.
    let batch = SurfaceBatch {
        items: vec![
            layer(BlendMode::new(Mix::Multiply, Compose::SrcOver), &[]),
            SurfaceItem::PopLayer,
        ],
    };
    assert!(cpu.apply(&batch).unwrap().backdrop);
    assert!(gpu.apply(&mut r, &batch).unwrap().backdrop);
    assert_eq!(cpu_pixels(&cpu), pixels);
    assert_eq!(gpu_pixels(&r, &gpu), pixels);
}

#[test]
fn promote_and_demote_keep_pixels() {
    let Some(r) = renderer() else { return };
    let pixels = pattern(W, H);
    let mut cpu = CpuSurface::new(W, H).unwrap();
    cpu.write([0, 0, W, H], &pixels).unwrap();
    let gpu = GpuSurface::upload(&r, &cpu).unwrap();
    assert_eq!(gpu.generation(), cpu.generation());
    let back = gpu.download(&r).unwrap();
    assert_eq!(cpu_pixels(&back), pixels);
}

#[test]
fn source_over_accumulates_across_batches() {
    let Some(mut r) = renderer() else { return };
    let first = SurfaceBatch {
        items: vec![rect(
            0.0,
            0.0,
            20.0,
            24.0,
            Color::from_rgba8(255, 0, 0, 255),
        )],
    };
    let second = SurfaceBatch {
        items: vec![rect(
            10.0,
            0.0,
            40.0,
            24.0,
            Color::from_rgba8(0, 0, 255, 128),
        )],
    };
    assert_eq!(parity(&mut r, &[first, second]), 0);
}

#[test]
fn composite_modes_match_the_cpu() {
    let Some(mut r) = renderer() else { return };
    let base = SurfaceBatch {
        items: vec![
            rect(0.0, 0.0, 40.0, 24.0, Color::from_rgba8(200, 120, 40, 255)),
            rect(8.0, 4.0, 32.0, 20.0, Color::from_rgba8(0, 80, 200, 160)),
        ],
    };
    for (mix, compose) in [
        (Mix::Normal, Compose::DestOut),
        (Mix::Normal, Compose::SrcIn),
        (Mix::Normal, Compose::Copy),
        (Mix::Multiply, Compose::SrcOver),
        (Mix::Screen, Compose::SrcOver),
        (Mix::Difference, Compose::SrcOver),
    ] {
        let mode = SurfaceBatch {
            items: vec![
                layer(
                    BlendMode::new(mix, compose),
                    &[Rect::new(4.0, 2.0, 36.0, 22.0)],
                ),
                rect(12.0, 0.0, 28.0, 24.0, Color::from_rgba8(30, 220, 90, 200)),
                SurfaceItem::PopLayer,
            ],
        };
        // The CPU blends in u8 and the GPU in f32; separable mixes round apart.
        let diff = parity(&mut r, &[base.clone(), mode]);
        eprintln!("{mix:?} {compose:?}: {diff}");
        assert!(
            diff <= 2,
            "{mix:?} {compose:?}: max channel difference {diff}"
        );
    }
}

#[test]
fn paths_gradients_images_and_clip_chains_match_the_cpu() {
    let Some(mut r) = renderer() else { return };
    let gradient = Gradient::new_linear((0.0, 0.0), (40.0, 0.0)).with_stops(
        [
            ColorStop::from((0.0, Color::from_rgba8(255, 0, 0, 255))),
            ColorStop::from((1.0, Color::from_rgba8(0, 0, 255, 128))),
        ]
        .as_slice(),
    );
    let image = Arc::new(premultiplied_pixmap(pattern(8, 8), 8, 8).unwrap());
    let circle = vello_sparse_common::kurbo::Circle::new((20.0, 12.0), 9.0).to_path(0.1);
    let batch = SurfaceBatch {
        items: vec![
            draw(
                SurfaceShape::Rect(Rect::new(0.0, 0.0, 40.0, 24.0)),
                SurfacePaint::Gradient(gradient),
                Affine::IDENTITY,
            ),
            draw(
                SurfaceShape::Fill {
                    path: circle,
                    rule: Fill::NonZero,
                },
                SurfacePaint::Image(SurfaceImage {
                    pixels: image,
                    extend_x: Extend::Repeat,
                    extend_y: Extend::Repeat,
                    quality: ImageQuality::Low,
                    alpha: 1.0,
                }),
                Affine::IDENTITY,
            ),
            layer(
                BlendMode::new(Mix::Normal, Compose::DestOut),
                &[
                    Rect::new(0.0, 0.0, 30.0, 24.0),
                    Rect::new(10.0, 0.0, 40.0, 24.0),
                ],
            ),
            rect(0.0, 8.0, 40.0, 16.0, Color::from_rgba8(0, 0, 0, 255)),
            SurfaceItem::PopLayer,
        ],
    };
    let diff = parity(&mut r, &[batch]);
    assert!(diff <= 2, "max channel difference {diff}");
}

#[test]
fn blur_layer_is_close_to_the_cpu() {
    let Some(mut r) = renderer() else { return };
    let mut blur = SurfaceLayer::new(BlendMode::default());
    blur.filter = Some(SurfaceFilter::Blur {
        std_dev_x: 2.0,
        std_dev_y: 2.0,
    });
    let batch = SurfaceBatch {
        items: vec![
            SurfaceItem::PushLayer(blur),
            rect(10.0, 6.0, 30.0, 18.0, Color::from_rgba8(0, 0, 0, 255)),
            SurfaceItem::PopLayer,
        ],
    };
    let diff = parity(&mut r, &[batch]);
    assert!(diff <= 3, "max channel difference {diff}");
}
