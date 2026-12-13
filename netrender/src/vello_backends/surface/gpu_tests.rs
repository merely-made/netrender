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

#[test]
fn filter_graph_fanout_composites_on_device() {
    use graph::*;
    let Some(mut r) = renderer() else {
        return;
    };
    let full = [0, 0, W, H];
    let mut g = FilterGraph::new(W, H);
    assert_eq!(g.push([1, 1], full, false, Effect::Alpha), None);
    let alpha = g.push([0, 0], full, false, Effect::Alpha).unwrap();
    let moved = g
        .push([alpha, alpha], full, false, Effect::Offset([4., 0.]))
        .unwrap();
    let flood = g
        .push([0, 0], full, false, Effect::Flood([0., 1., 0., 1.]))
        .unwrap();
    let green = g
        .push(
            [flood, moved],
            full,
            false,
            Effect::Composite(Composite::In),
        )
        .unwrap();
    g.push(
        [0, green],
        [0, 0, 5, H],
        false,
        Effect::Composite(Composite::Over),
    )
    .unwrap();
    let source = SurfaceBatch {
        items: vec![rect(0., 0., 2., 4., Color::new([1., 0., 0., 1.]))],
    };
    let paint = SurfacePaint::Filtered(Arc::new(FilteredSource { source, graph: g }));
    let batch = SurfaceBatch {
        items: vec![draw(
            SurfaceShape::Rect(Rect::new(0., 0., W.into(), H.into())),
            paint,
            Affine::IDENTITY,
        )],
    };
    let mut gpu = GpuSurface::new(&r, W, H).unwrap();
    gpu.apply(&mut r, &batch).unwrap();
    let bytes = gpu_pixels(&r, &gpu);
    assert_eq!(&bytes[..4], &[255, 0, 0, 255]);
    assert_eq!(&bytes[16..24], &[0, 255, 0, 255, 0, 0, 0, 0]);
    assert_eq!(parity(&mut r, &[batch]), 0);
}

#[test]
fn filter_graph_programs_match_cpu() {
    use graph::*;
    use graph::Blend::*;
    use graph::Composite::*;
    let Some(mut r) = renderer() else { return };
    let full = [0, 0, W, H];
    let mut effects = vec![
        Effect::Copy,
        Effect::Alpha,
        Effect::Offset([2.5, -1.5]),
        Effect::Blur([1.5, 2.1]),
        Effect::DropShadow {
            offset: [-3., 1.],
            sigma: [1., 2.],
            color: [0.2, 0.8, 0.1, 0.6],
        },
        Effect::Matrix(Arc::new([
            0., 0., 1., 0., 0., 1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 0., 0., 0.5, 0.,
        ])),
        Effect::Transfer(Arc::new([
            Transfer::Table {
                values: vec![0.2, 0.7, 1.],
                discrete: false,
            },
            Transfer::Gamma(1., 2., 0.1),
            Transfer::Linear(0.6, 0.1),
            Transfer::Identity,
        ])),
        Effect::Convolve(Arc::new(Kernel {
            size: [3, 1],
            target: [1, 0],
            weights: vec![1., 2., 3.],
            divisor: 6.,
            bias: 0.1,
            edge: 1,
            preserve_alpha: false,
        })),
        Effect::Noise(Noise {
            frequency: [0.11, 0.17],
            seed: 3,
            octaves: 4,
            stitch: true,
            fractal: true,
        }),
        Effect::Morphology {
            dilate: true,
            radius: [1., 2.],
        },
        Effect::Morphology {
            dilate: false,
            radius: [2., 1.],
        },
        Effect::Displace {
            scale: [5., 3.],
            channels: [1, 3],
        },
        Effect::Tile,
    ];
    effects.extend(
        [
            Normal, Multiply, Screen, Darken, Lighten, Overlay, ColorDodge, ColorBurn, HardLight,
            SoftLight, Difference, Exclusion, Hue, Saturation, Color, Luminosity,
        ]
        .map(Effect::Blend),
    );
    effects.extend(
        [
            Over,
            In,
            Out,
            Atop,
            Xor,
            Arithmetic([0.1, 0.2, 0.3, 0.4]),
            Lighter,
        ]
        .map(Effect::Composite),
    );
    for light in [
        Light::Distant([15., 55.]),
        Light::Point([5., 2., 6.]),
        Light::Spot([4., 3., 10., 8., 6., 1., 2., 80.]),
    ] {
        for specular in [true, false] {
            effects.push(Effect::Lighting(Lighting {
                specular,
                scale: 2.,
                constant: 1.,
                exponent: 8.,
                color: [0.8, 0.6, 0.4],
                light: light.clone(),
            }));
        }
    }
    for linear in [false, true] {
        for effect in &effects {
            let mut graph = FilterGraph::new(W, H);
            let a = graph
                .push([0, 0], [1, 1, 20, 18], false, Effect::Copy)
                .unwrap();
            let b = graph
                .push([0, 0], full, false, Effect::Flood([0.8, 0.1, 0.3, 0.7]))
                .unwrap();
            graph.push([a, b], full, linear, effect.clone()).unwrap();
            let source = SurfaceBatch {
                items: vec![rect(
                    3.,
                    2.,
                    18.,
                    16.,
                    super::Color::new([0.2, 0.6, 0.1, 0.8]),
                )],
            };
            let paint = SurfacePaint::Filtered(Arc::new(FilteredSource { source, graph }));
            let batch = SurfaceBatch {
                items: vec![draw(
                    SurfaceShape::Rect(Rect::new(0., 0., W.into(), H.into())),
                    paint,
                    Affine::IDENTITY,
                )],
            };
            let d = parity(&mut r, &[batch]);
            assert!(
                d <= 2,
                "{effect:?} linear={linear}: max channel difference {d}"
            );
        }
    }
}

#[test]
fn filter_graph_keeps_nested_bitmap_and_clip_on_device() {
    use graph::*;
    let Some(mut r) = renderer() else { return };
    let full = [0, 0, W, H];
    let image = premultiplied_pixmap(vec![255, 0, 0, 255], 1, 1).unwrap();
    let batch = |source, graph| {
        let paint = SurfacePaint::Filtered(Arc::new(FilteredSource { source, graph }));
        SurfaceBatch {
            items: vec![draw(
                SurfaceShape::Rect(Rect::new(0., 0., W.into(), H.into())),
                paint,
                Affine::IDENTITY,
            )],
        }
    };
    let mut inner = FilterGraph::new(W, H);
    let input = inner
        .bitmap(image.into(), [0., 0., 10., 10.], [0, 0, 3, 3])
        .unwrap();
    inner
        .push([input; 2], full, false, Effect::Offset([4., 1.]))
        .unwrap();
    let mut outer = FilterGraph::new(W, H);
    outer
        .push([0; 2], full, false, Effect::Offset([1., 1.]))
        .unwrap();
    let nested = batch(batch(SurfaceBatch::default(), inner), outer);
    let mut target = GpuSurface::new(&r, W, H).unwrap();
    target.apply(&mut r, &nested).unwrap();
    let data = gpu_pixels(&r, &target);
    for y in 0..H {
        for x in 0..W {
            let at = ((y * W + x) * 4) as usize;
            let expected = if (5..8).contains(&x) && (2..5).contains(&y) {
                [255, 0, 0, 255]
            } else {
                [0; 4]
            };
            assert_eq!(&data[at..at + 4], &expected, "{x},{y}");
        }
    }
    assert_eq!(parity(&mut r, &[nested]), 0);
}

#[test]
fn padded_graph_samples_outside_destination_and_preserves_device_coordinates() {
    use graph::*;
    let Some(mut r) = renderer() else { return };
    let run = |r: &mut GpuSurfaceRenderer, pad: u32, op: Effect| {
        let mut graph = FilterGraph::at(W + pad, H, [-(pad as i32), 0]);
        graph.push([0; 2], [0, 0, W + pad, H], false, op).unwrap();
        let source = SurfaceBatch {
            items: vec![rect(0., 0., 3., 3., Color::new([1., 0., 0., 1.]))],
        };
        let paint = SurfacePaint::Filtered(Arc::new(FilteredSource { source, graph }));
        let batch = SurfaceBatch {
            items: vec![SurfaceItem::Draw(SurfaceDraw {
                shape: SurfaceShape::Rect(Rect::new(0., 0., W.into(), H.into())),
                transform: Affine::IDENTITY,
                paint_transform: Affine::translate((-f64::from(pad), 0.)),
                paint,
            })],
        };
        assert!(parity(r, std::slice::from_ref(&batch)) <= 2);
        let mut gpu = GpuSurface::new(r, W, H).unwrap();
        gpu.apply(r, &batch).unwrap();
        gpu_pixels(r, &gpu)
    };
    let moved = run(&mut r, 7, Effect::Offset([9., 0.]));
    assert_eq!(&moved[4..12], &[0, 0, 0, 0, 255, 0, 0, 255]);
    let noise = Effect::Noise(Noise {
        frequency: [0.2, 0.35],
        seed: 12,
        octaves: 3,
        stitch: false,
        fractal: true,
    });
    let direct = run(&mut r, 0, noise.clone());
    assert_eq!(run(&mut r, 7, noise), direct);
}
