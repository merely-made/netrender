use std::fs;
use std::path::Path;

use paint_list_api::items::{PathCommand, PathData, PathItem, RectItem};
use paint_list_api::specs::{ClipKind, ClipSpec, FilterOp, LayerSpec, TransformKind, TransformSpec};
use paint_list_api::{
    ColorF, CommonPlacement, DeviceIntSize, EngineId, LayoutPoint, LayoutRect, LayoutTransform,
    PaintCmd, PaintEnvelope,
};

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> LayoutRect {
    LayoutRect::new(LayoutPoint::new(x0, y0), LayoutPoint::new(x1, y1))
}

fn fill(x0: f32, y0: f32, x1: f32, y1: f32, color: ColorF) -> PaintCmd {
    PaintCmd::DrawRect(RectItem {
        placement: CommonPlacement::new(rect(x0, y0, x1, y1)),
        color,
    })
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> ColorF {
    ColorF::new(r, g, b, a)
}

fn scale_transform(scale: f32) -> PaintCmd {
    PaintCmd::PushTransform(TransformSpec {
        origin: LayoutPoint::new(0.0, 0.0),
        transform: LayoutTransform::new(
            scale, 0.0, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ),
        kind: TransformKind::Standard,
    })
}

fn wpt_reftest_page() -> PaintEnvelope {
    let mut commands = vec![
        fill(0.0, 0.0, 800.0, 600.0, ColorF::WHITE),
        scale_transform(2.0),
    ];

    commands.push(fill(16.0, 16.0, 384.0, 48.0, rgba(0.13, 0.13, 0.15, 1.0)));
    for col in 0..2 {
        let x0 = 16.0 + col as f32 * 192.0;
        for line in 0..8 {
            let y0 = 64.0 + line as f32 * 18.0;
            let width = if line % 3 == 2 { 120.0 } else { 176.0 };
            commands.push(fill(
                x0,
                y0,
                x0 + width,
                y0 + 10.0,
                rgba(0.35, 0.35, 0.4, 1.0),
            ));
        }
    }

    commands.push(PaintCmd::PushLayer(LayerSpec {
        opacity: 0.8,
        ..Default::default()
    }));
    commands.push(fill(48.0, 96.0, 336.0, 168.0, rgba(0.9, 0.95, 1.0, 1.0)));
    commands.push(fill(48.0, 96.0, 336.0, 100.0, rgba(0.2, 0.45, 0.85, 1.0)));
    commands.push(PaintCmd::PopLayer);

    commands.push(PaintCmd::PopTransform);

    PaintEnvelope {
        engine: EngineId::GENET,
        viewport: DeviceIntSize::new(800, 600),
        generation: 1,
        commands,
        fonts: Vec::new(),
        images: Vec::new(),
    }
}

fn cambium_panel() -> PaintEnvelope {
    let mut commands = vec![fill(0.0, 0.0, 480.0, 320.0, rgba(0.11, 0.11, 0.13, 1.0))];

    commands.push(fill(0.0, 0.0, 480.0, 32.0, rgba(0.16, 0.16, 0.19, 1.0)));

    commands.push(PaintCmd::DrawPath(PathItem {
        placement: CommonPlacement::new(rect(12.0, 10.0, 24.0, 22.0)),
        path: PathData {
            commands: vec![
                PathCommand::MoveTo(LayoutPoint::new(14.0, 12.0)),
                PathCommand::LineTo(LayoutPoint::new(22.0, 16.0)),
                PathCommand::LineTo(LayoutPoint::new(14.0, 20.0)),
                PathCommand::Close,
            ],
        },
        fill: Some(rgba(0.85, 0.85, 0.9, 1.0)),
        stroke: None,
    }));

    commands.push(PaintCmd::PushClip(ClipSpec {
        kind: ClipKind::Rect(rect(0.0, 32.0, 480.0, 280.0)),
    }));
    for row in 0..14 {
        let y0 = 40.0 + row as f32 * 22.0;
        let shade = if row % 2 == 0 { 0.15 } else { 0.13 };
        commands.push(fill(
            8.0,
            y0,
            472.0,
            y0 + 20.0,
            rgba(shade, shade, shade + 0.02, 1.0),
        ));
        commands.push(fill(
            16.0,
            y0 + 6.0,
            240.0,
            y0 + 14.0,
            rgba(0.6, 0.6, 0.66, 1.0),
        ));
    }
    commands.push(PaintCmd::PopClip);

    commands.push(PaintCmd::PushLayer(LayerSpec {
        opacity: 0.94,
        filters: vec![FilterOp::Blur(6.0)],
        ..Default::default()
    }));
    commands.push(fill(0.0, 280.0, 480.0, 320.0, rgba(0.2, 0.2, 0.24, 0.85)));
    commands.push(PaintCmd::PopLayer);

    PaintEnvelope {
        engine: EngineId::GENET,
        viewport: DeviceIntSize::new(480, 320),
        generation: 7,
        commands,
        fonts: Vec::new(),
        images: Vec::new(),
    }
}

fn nested_stacks() -> PaintEnvelope {
    let mut commands = vec![fill(0.0, 0.0, 256.0, 256.0, rgba(0.05, 0.05, 0.08, 1.0))];

    for depth in 0..4 {
        let inset = 8.0 + depth as f32 * 12.0;
        commands.push(PaintCmd::PushClip(ClipSpec {
            kind: ClipKind::Rect(rect(inset, inset, 256.0 - inset, 256.0 - inset)),
        }));
        commands.push(scale_transform(1.0 + depth as f32 * 0.05));
        commands.push(PaintCmd::PushLayer(LayerSpec {
            opacity: 0.9 - depth as f32 * 0.1,
            ..Default::default()
        }));
        let c = 0.2 + depth as f32 * 0.2;
        commands.push(fill(
            inset,
            inset,
            256.0 - inset,
            256.0 - inset,
            rgba(c, 0.4, 1.0 - c, 1.0),
        ));
    }
    for _ in 0..4 {
        commands.push(PaintCmd::PopLayer);
        commands.push(PaintCmd::PopTransform);
        commands.push(PaintCmd::PopClip);
    }

    PaintEnvelope {
        engine: EngineId::GENET,
        viewport: DeviceIntSize::new(256, 256),
        generation: 3,
        commands,
        fonts: Vec::new(),
        images: Vec::new(),
    }
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("corpus");
    fs::create_dir_all(&dir).expect("create corpus dir");

    let seeds: Vec<(&str, PaintEnvelope)> = vec![
        ("wpt_reftest_page", wpt_reftest_page()),
        ("cambium_panel", cambium_panel()),
        ("nested_stacks", nested_stacks()),
    ];

    for (name, envelope) in seeds {
        let bytes = postcard::to_allocvec(&envelope).expect("encode envelope");
        let path = dir.join(format!("{name}.paintlist"));
        fs::write(&path, &bytes).expect("write fixture");
        println!(
            "{name}.paintlist  {} commands, {} bytes",
            envelope.commands.len(),
            bytes.len()
        );
    }
}
