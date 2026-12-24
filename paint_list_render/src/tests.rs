use crate::composite::merge_layers;

use paint_list_api::{
    BorderDetails, BorderItem, BorderSide, BorderStyle, ColorF, CommonPlacement, DeviceIntSize,
    EngineId, LayoutPoint, LayoutRect, LayoutSideOffsets, NormalBorder, PaintCmd, PaintList,
    PrimitiveFlags, RectItem,
};
use serde::{Deserialize, Serialize};

use super::*;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct StubPaintList {
    viewport: DeviceIntSize,
    commands: Vec<PaintCmd>,
}

impl PaintList for StubPaintList {
    fn engine_id(&self) -> EngineId {
        EngineId::GENET
    }
    fn viewport(&self) -> DeviceIntSize {
        self.viewport
    }
    fn generation_id(&self) -> u64 {
        0
    }
    fn commands(&self) -> &[PaintCmd] {
        &self.commands
    }
}

fn box2d(x: f32, y: f32, w: f32, h: f32) -> LayoutRect {
    LayoutRect::new(LayoutPoint::new(x, y), LayoutPoint::new(x + w, y + h))
}

fn placement_at(bounds: LayoutRect) -> CommonPlacement {
    CommonPlacement {
        bounds,
        flags: PrimitiveFlags::empty(),
    }
}

fn list_with(viewport: DeviceIntSize, cmds: Vec<PaintCmd>) -> StubPaintList {
    StubPaintList {
        viewport,
        commands: cmds,
    }
}

fn test_border(style: BorderStyle) -> BorderItem {
    BorderItem {
        placement: placement_at(box2d(2.0, 2.0, 24.0, 18.0)),
        widths: LayoutSideOffsets::new(2.0, 2.0, 2.0, 2.0),
        details: BorderDetails::Normal(NormalBorder {
            top: BorderSide {
                color: ColorF::BLACK,
                style,
            },
            right: BorderSide {
                color: ColorF::BLACK,
                style,
            },
            bottom: BorderSide {
                color: ColorF::BLACK,
                style,
            },
            left: BorderSide {
                color: ColorF::BLACK,
                style,
            },
            ..NormalBorder::default()
        }),
    }
}

#[test]
fn unsupported_border_refuses_entire_stream_with_command_index() {
    let list = list_with(
        DeviceIntSize::new(32, 24),
        vec![
            PaintCmd::DrawRect(RectItem {
                placement: placement_at(box2d(0.0, 0.0, 1.0, 1.0)),
                color: ColorF::WHITE,
            }),
            PaintCmd::DrawBorder(test_border(BorderStyle::Double)),
        ],
    );
    let error = translate_paint_list(&list).expect_err("double border must refuse");
    assert_eq!(error.command, 1);
    assert_eq!(error.reason, "border style or geometry is not lowered");

    let fragment_error = translate_paint_cmds_to_fragment(&list.commands, &[], &[])
        .expect_err("retained translation must refuse the same border");
    assert_eq!(fragment_error, error);
}

#[test]
fn only_borders_that_would_be_refused_are_made_solid() {
    use BorderStyle::{Dashed, Dotted, Double, Groove, Hidden, Inset, None, Outset, Ridge, Solid};
    let border = |styles: [BorderStyle; 4]| {
        let mut border = test_border(Solid);
        let BorderDetails::Normal(sides) = &mut border.details else {
            unreachable!();
        };
        [sides.top.style, sides.right.style, sides.bottom.style, sides.left.style] = styles;
        border
    };
    let made_solid = |border: BorderItem| {
        let mut list = list_with(DeviceIntSize::new(32, 24), vec![PaintCmd::DrawBorder(border)]);
        let refused = translate_paint_list(&list).is_err();
        let changed = draw_unsupported_borders_solid(&mut list.commands);
        assert_eq!(changed, usize::from(refused));
        assert!(translate_paint_list(&list).is_ok());
        let [PaintCmd::DrawBorder(border)] = list.commands.as_slice() else {
            unreachable!();
        };
        let BorderDetails::Normal(sides) = &border.details else {
            unreachable!();
        };
        [sides.top, sides.right, sides.bottom, sides.left].map(|side| side.style)
    };

    for style in [Double, Ridge, Inset, Outset] {
        assert_eq!(made_solid(border([style; 4])), [Solid; 4], "{style:?}");
    }
    assert_eq!(
        made_solid(border([Dashed, None, Hidden, Groove])),
        [Solid, None, Hidden, Groove]
    );
    for style in [Solid, Groove, Dotted, Dashed, None, Hidden] {
        assert_eq!(made_solid(border([style; 4])), [style; 4], "{style:?}");
    }

    let mut broken = border([Double; 4]);
    broken.widths.top = f32::NAN;
    let mut list = list_with(DeviceIntSize::new(32, 24), vec![PaintCmd::DrawBorder(broken)]);
    assert_eq!(draw_unsupported_borders_solid(&mut list.commands), 0);
    assert_eq!(
        translate_paint_list(&list).unwrap_err().reason,
        "non-finite border width"
    );
}

#[test]
fn mixed_patterned_border_refuses_instead_of_painting_solid_rects() {
    let mut border = test_border(BorderStyle::Dashed);
    let BorderDetails::Normal(sides) = &mut border.details else {
        unreachable!()
    };
    sides.right.style = BorderStyle::Solid;
    let error = translate_paint_cmd_stream(
        DeviceIntSize::new(32, 24),
        &[PaintCmd::DrawBorder(border)],
        &[],
        &[],
    )
    .expect_err("mixed dashed border must refuse");
    assert_eq!(error.command, 0);
    assert_eq!(error.reason, "border style or geometry is not lowered");
}

#[test]
fn nonfinite_normal_border_inputs_refuse_before_emission() {
    let cases: [(&str, fn(&mut BorderItem)); 4] = [
        ("non-finite border bounds", |border| {
            border.placement.bounds.min.x = f32::INFINITY;
        }),
        ("non-finite border width", |border| {
            border.widths.left = f32::NAN;
        }),
        ("non-finite border radius", |border| {
            let BorderDetails::Normal(sides) = &mut border.details else {
                unreachable!()
            };
            sides.radius.top_left.width = f32::NAN;
        }),
        ("non-finite border color", |border| {
            let BorderDetails::Normal(sides) = &mut border.details else {
                unreachable!()
            };
            sides.top.color.a = f32::NAN;
        }),
    ];
    for (reason, mutate) in cases {
        let mut border = test_border(BorderStyle::Solid);
        mutate(&mut border);
        let error = translate_paint_cmd_stream(
            DeviceIntSize::new(32, 24),
            &[PaintCmd::DrawBorder(border)],
            &[],
            &[],
        )
        .expect_err("non-finite border must refuse");
        assert_eq!(error, TranslationError { command: 0, reason });
    }
}

#[test]
fn nine_patch_slice_offsets_stay_within_each_source_axis() {
    use std::sync::Arc;
    use paint_list_api::{
        DeviceIntSideOffsets, IdNamespace, ImageKey, ImageRendering, ImageResource,
        NinePatchBorder, NinePatchSource, RepeatMode,
    };

    let key = ImageKey::new(IdNamespace(1), 20);
    let image = ImageResource {
        key,
        width: 4,
        height: 4,
        data: Arc::new(vec![255; 4 * 4 * 4]),
    };
    let make_border = |slice| {
        PaintCmd::DrawBorder(BorderItem {
            placement: placement_at(box2d(2.0, 2.0, 24.0, 18.0)),
            widths: LayoutSideOffsets::new(2.0, 2.0, 2.0, 2.0),
            details: BorderDetails::NinePatch(NinePatchBorder {
                source: NinePatchSource::Image(key, ImageRendering::Auto),
                width: 4,
                height: 4,
                slice,
                fill: false,
                repeat_horizontal: RepeatMode::Stretch,
                repeat_vertical: RepeatMode::Stretch,
            }),
        })
    };
    let translated = translate_paint_cmd_stream(
        DeviceIntSize::new(32, 24),
        &[make_border(DeviceIntSideOffsets::new(1, 1, 1, 1))],
        &[],
        &[image.clone()],
    )
    .expect("in-source slices admitted");
    assert!(
        translated
            .scene
            .ops
            .iter()
            .any(|op| matches!(op, netrender::SceneOp::Image(_)))
    );

    translate_paint_cmd_stream(
        DeviceIntSize::new(32, 24),
        &[make_border(DeviceIntSideOffsets::new(3, 3, 3, 3))],
        &[],
        &[image.clone()],
    )
    .expect("overlapping but in-source slices admitted");

    for (slice, reason) in [
        (
            DeviceIntSideOffsets::new(-1, 1, 1, 1),
            "negative nine-patch source slice",
        ),
        (
            DeviceIntSideOffsets::new(1, 1, 1, -1),
            "negative nine-patch source slice",
        ),
        (
            DeviceIntSideOffsets::new(5, 1, 1, 1),
            "nine-patch source slice exceeds its axis extent",
        ),
        (
            DeviceIntSideOffsets::new(1, 5, 1, 1),
            "nine-patch source slice exceeds its axis extent",
        ),
        (
            DeviceIntSideOffsets::new(1, 1, 5, 1),
            "nine-patch source slice exceeds its axis extent",
        ),
        (
            DeviceIntSideOffsets::new(1, 1, 1, 5),
            "nine-patch source slice exceeds its axis extent",
        ),
    ] {
        let error = translate_paint_cmd_stream(
            DeviceIntSize::new(32, 24),
            &[make_border(slice)],
            &[],
            &[image.clone()],
        )
        .expect_err("out-of-source slice must refuse");
        assert_eq!(error, TranslationError { command: 0, reason });
    }
}

#[test]
fn uniform_patterned_border_keeps_stroke_path() {
    for style in [BorderStyle::Dashed, BorderStyle::Dotted] {
        let translated = translate_paint_cmd_stream(
            DeviceIntSize::new(32, 24),
            &[PaintCmd::DrawBorder(test_border(style))],
            &[],
            &[],
        )
        .expect("uniform patterned border admitted");
        let [netrender::SceneOp::Stroke(stroke)] = translated.scene.ops.as_slice() else {
            panic!("patterned border must remain one stroke");
        };
        assert!(!stroke.dash_pattern.is_empty());
    }
}

#[test]
#[cfg(feature = "replay-cpu")]
fn uniform_patterned_border_keeps_painted_segments_and_gaps_on_cpu() {
    for style in [BorderStyle::Dashed, BorderStyle::Dotted] {
        let translated = translate_paint_cmd_stream(
            DeviceIntSize::new(32, 24),
            &[PaintCmd::DrawBorder(test_border(style))],
            &[],
            &[],
        )
        .expect("uniform patterned border admitted");
        let mut cpu = netrender::vello_backends::CpuSession::new(
            netrender::vello_backends::SparseResourceLimits::default(),
        );
        let image = cpu
            .render(&translated.scene)
            .expect("rasterize patterned border");
        let rgba = image.data_as_u8_slice();
        let alpha = |x: usize, y: usize| rgba[(y * 32 + x) * 4 + 3];
        let top: Vec<_> = (5..23).map(|x| alpha(x, 3)).collect();
        assert!(
            top.iter().any(|a| *a > 200),
            "painted {style:?} segment: {top:?}"
        );
        assert!(top.contains(&0), "transparent {style:?} gap: {top:?}");
        assert_eq!(alpha(14, 10), 0, "border center stays transparent");
    }
}

#[test]
fn translucent_colors_premultiply_at_lowering() {
    let list = list_with(
        DeviceIntSize::new(64, 64),
        vec![PaintCmd::DrawRect(RectItem {
            placement: placement_at(box2d(0.0, 0.0, 32.0, 32.0)),
            color: ColorF::new(1.0, 0.0, 0.0, 0.5),
        })],
    );
    let scene = translate_paint_list(&list).expect("translate paint list");
    let rect_color = scene
        .ops
        .iter()
        .find_map(|op| match op {
            netrender::SceneOp::Rect(r) => Some(r.color),
            _ => None,
        })
        .expect("one rect");

    assert_eq!(
        rect_color,
        [0.5, 0.0, 0.0, 0.5],
        "premultiplied, alpha intact"
    );
}

#[test]
fn empty_list_translates_to_empty_scene() {
    let list = list_with(DeviceIntSize::new(800, 600), Vec::new());
    let scene = translate_paint_list(&list).expect("translate paint list");
    assert_eq!(scene.viewport_width, 800);
    assert_eq!(scene.viewport_height, 600);
    assert_eq!(scene.ops.len(), 0);
}

#[test]
fn draw_rect_emits_scene_rect() {
    let list = list_with(
        DeviceIntSize::new(800, 600),
        vec![PaintCmd::DrawRect(RectItem {
            placement: placement_at(box2d(10.0, 20.0, 100.0, 50.0)),
            color: ColorF {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
        })],
    );
    let scene = translate_paint_list(&list).expect("translate paint list");
    assert_eq!(scene.ops.len(), 1);
    assert!(matches!(scene.ops[0], netrender::SceneOp::Rect(_)));
}

#[test]
fn placement_origin_follows_the_perspective_divide() {
    use paint_list_api::{LayoutTransform, TransformKind, TransformSpec};
    let mut transform = LayoutTransform::identity();
    transform.m14 = 0.125;
    let scene = translate_paint_list(&list_with(
        DeviceIntSize::new(100, 100),
        vec![
            PaintCmd::PushTransform(TransformSpec {
                origin: LayoutPoint::new(12., 16.),
                transform,
                kind: TransformKind::Standard,
            }),
            PaintCmd::DrawRect(RectItem {
                placement: placement_at(box2d(8., 8., 12., 16.)),
                color: ColorF::BLACK,
            }),
            PaintCmd::PopTransform,
        ],
    ))
    .unwrap();
    let netrender::SceneOp::Rect(r) = &scene.ops[0] else {
        panic!("missing transformed rectangle")
    };
    assert_eq!(
        scene.transforms[r.transform_id as usize].project_point([8., 8.]),
        Some([16., 20.])
    );
}

mod resources;

mod layers;

#[test]
fn scene_only_translation_carries_inset_and_outset_blur() {
    use paint_list_api::{BoxShadowClipMode, LayoutVector2D, ShadowItem};

    for clip_mode in [BoxShadowClipMode::Inset, BoxShadowClipMode::Outset] {
        let bounds = box2d(8.0, 8.0, 16.0, 16.0);
        let list = list_with(
            DeviceIntSize::new(32, 32),
            vec![PaintCmd::DrawShadow(ShadowItem {
                placement: placement_at(bounds),
                box_bounds: bounds,
                offset: LayoutVector2D::new(2.0, 2.0),
                color: ColorF::BLACK,
                blur_radius: 4.0,
                spread_radius: 0.0,
                border_radius: Default::default(),
                clip_mode,
            })],
        );
        let scene = translate_paint_list(&list).unwrap();
        assert!(!scene.ops.is_empty());
        assert_eq!(scene.iter_images().count(), 0, "{clip_mode:?} requires a host mask");
    }
}

#[test]
fn live_border_fallback_preserves_inactive_sides_and_rejects_invalid_geometry() {
    let mut border = test_border(BorderStyle::Inset);
    let BorderDetails::Normal(sides) = &mut border.details else {
        unreachable!();
    };
    sides.top.style = BorderStyle::Hidden;
    sides.right.style = BorderStyle::None;
    sides.bottom.style = BorderStyle::Dashed;
    sides.left.style = BorderStyle::None;
    let list = |border| {
        list_with(DeviceIntSize::new(32, 24), vec![PaintCmd::DrawBorder(border)])
    };

    let out = translate_live_paint_list(&list(border.clone())).unwrap();
    assert!(matches!(out.scene.ops.as_slice(), [SceneOp::Shape(_)]));
    let hit = |point| netrender::hit_test::hit_test_topmost(&out.scene, point).is_some();
    assert!(hit([12.0, 19.0]));
    assert!(!hit([12.0, 3.0]), "hidden top");
    assert!(!hit([3.0, 12.0]), "absent left");
    assert!(!hit([25.0, 12.0]), "absent right");
    assert!(translate_paint_list(&list(border.clone())).is_err());

    border.widths.bottom = f32::NAN;
    let error = translate_live_paint_list(&list(border)).unwrap_err();
    assert_eq!(error.reason, "non-finite border width");

    let unbalanced = list_with(DeviceIntSize::new(32, 24), vec![PaintCmd::PopClip]);
    assert_eq!(translate_live_paint_list(&unbalanced).unwrap_err().reason, "unbalanced clip");
}
