use std::path::{Path, PathBuf};
use std::sync::Arc;

use netrender::{ColorLoad, ImageData, NetrenderOptions, Scene, boot, create_netrender_instance};
use netrender_text::parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, Layout, LayoutContext, StyleProperty,
    fontique,
};

const VW: u32 = 720;
const VH: u32 = 420;
const TILE: u32 = 64;

const CARD_W: f32 = 200.0;
const CARD_H: f32 = 180.0;
const GUTTER: f32 = 20.0;
const MARGIN_X: f32 = 20.0;
const MARGIN_Y: f32 = 20.0;
const RADIUS: f32 = 14.0;

fn rgba(r: f32, g: f32, b: f32, a: f32) -> [f32; 4] {
    [r * a, g * a, b * a, a]
}

fn opaque(r: f32, g: f32, b: f32) -> [f32; 4] {
    [r, g, b, 1.0]
}

fn card_origin(col: u32, row: u32) -> (f32, f32) {
    let x = MARGIN_X + (CARD_W + GUTTER) * col as f32;
    let y = MARGIN_Y + (CARD_H + GUTTER) * row as f32;
    (x, y)
}

fn card_rect(col: u32, row: u32) -> [f32; 4] {
    let (x, y) = card_origin(col, row);
    [x, y, x + CARD_W, y + CARD_H]
}

fn checker_image() -> ImageData {
    const SZ: u32 = 64;
    let mut bytes = Vec::with_capacity((SZ * SZ * 4) as usize);
    for y in 0..SZ {
        for x in 0..SZ {
            let on = ((x / 8) + (y / 8)) % 2 == 0;
            let pixel = if on {
                [80, 130, 200, 255]
            } else {
                [40, 60, 110, 255]
            };
            bytes.extend_from_slice(&pixel);
        }
    }
    ImageData::from_bytes(SZ, SZ, bytes)
}

struct TextShaper {
    font_cx: FontContext,
    layout_cx: LayoutContext<[f32; 4]>,
    family_name: String,
    font_registry: netrender::FontRegistry,
}

impl TextShaper {
    fn try_setup() -> Option<Self> {
        let candidates = [
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/Library/Fonts/Arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                eprintln!("demo_card_grid: loaded {} ({} bytes)", path, bytes.len());
                let mut font_cx = FontContext::new();
                let blob = fontique::Blob::new(Arc::new(bytes));
                let (family_id, _) = font_cx
                    .collection
                    .register_fonts(blob, None)
                    .into_iter()
                    .next()
                    .expect("register_fonts on a real TTF returns at least one family");
                let family_name = font_cx
                    .collection
                    .family_name(family_id)
                    .expect("registered family has a name")
                    .to_owned();
                return Some(Self {
                    font_cx,
                    layout_cx: LayoutContext::new(),
                    family_name,
                    font_registry: netrender::FontRegistry::new(),
                });
            }
        }
        eprintln!("demo_card_grid: no system font found, labels will be skipped");
        None
    }

    fn push_label(
        &mut self,
        scene: &mut Scene,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        color: [f32; 4],
    ) {
        let mut builder = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, text, 1.0, true);
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::Brush(color));
        builder.push_default(StyleProperty::FontFamily(FontFamily::named(
            &self.family_name,
        )));
        let mut layout: Layout<[f32; 4]> = builder.build(text);
        layout.set_alignment(Alignment::Start, AlignmentOptions::default());
        layout.break_all_lines(Some(CARD_W));
        netrender_text::push_layout_with_registry(scene, &mut self.font_registry, &layout, [x, y]);
    }
}

const LABEL_COLOR: [f32; 4] = [0.95, 0.95, 0.95, 1.0];
const LABEL_SIZE: f32 = 16.0;

struct ShadowDef {
    image_key: u64,
    mask_dim: u32,
    target_rect: [f32; 4],
    color: [f32; 4],
}

fn build_cards(
    scene: &mut Scene,
    shaper: &mut Option<TextShaper>,
    image_key: u64,
    shadow: &ShadowDef,
) {
    scene.push_rect(0.0, 0.0, VW as f32, VH as f32, opaque(0.10, 0.11, 0.13));

    {
        let r = card_rect(0, 0);
        scene.push_rect_clipped_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(0.22, 0.30, 0.45),
            0,
            r,
            [RADIUS; 4],
        );
        if let Some(s) = shaper.as_mut() {
            s.push_label(
                scene,
                "Rounded",
                r[0] + 14.0,
                r[3] - 32.0,
                LABEL_SIZE,
                LABEL_COLOR,
            );
        }
    }

    {
        let r = card_rect(1, 0);
        scene.push_rect_clipped_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(0.18, 0.36, 0.30),
            0,
            r,
            [RADIUS; 4],
        );
        scene.push_stroke_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(0.55, 0.85, 0.75),
            2.0,
            [RADIUS; 4],
        );
        if let Some(s) = shaper.as_mut() {
            s.push_label(
                scene,
                "Border",
                r[0] + 14.0,
                r[3] - 32.0,
                LABEL_SIZE,
                LABEL_COLOR,
            );
        }
    }

    {
        let r = card_rect(2, 0);
        scene.push_linear_gradient_full(
            r[0],
            r[1],
            r[2],
            r[3],
            [r[0], r[1]],
            [r[2], r[3]],
            opaque(0.45, 0.20, 0.55),
            opaque(0.95, 0.55, 0.85),
            0,
            r,
        );
        scene.push_stroke_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(0.95, 0.85, 0.95),
            2.0,
            [RADIUS; 4],
        );
        if let Some(s) = shaper.as_mut() {
            s.push_label(
                scene,
                "Gradient",
                r[0] + 14.0,
                r[3] - 32.0,
                LABEL_SIZE,
                LABEL_COLOR,
            );
        }
    }

    {
        let r = card_rect(0, 1);
        scene.push_rect_clipped_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(0.05, 0.05, 0.06),
            0,
            r,
            [RADIUS; 4],
        );
        scene.push_image_full_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            [0.0, 0.0, 1.0, 1.0],
            opaque(0.85, 0.85, 0.85),
            image_key,
            0,
            r,
            [RADIUS; 4],
        );
        if let Some(s) = shaper.as_mut() {
            s.push_label(
                scene,
                "Image",
                r[0] + 14.0,
                r[3] - 32.0,
                LABEL_SIZE,
                LABEL_COLOR,
            );
        }
    }

    {
        let r = card_rect(1, 1);

        let s_rect = shadow.target_rect;
        let dim_f = shadow.mask_dim as f32;
        scene.push_image_full(
            s_rect[0],
            s_rect[1],
            s_rect[2],
            s_rect[3],
            [
                s_rect[0] / dim_f,
                s_rect[1] / dim_f,
                s_rect[2] / dim_f,
                s_rect[3] / dim_f,
            ],
            shadow.color,
            shadow.image_key,
            0,
            netrender::NO_CLIP,
        );

        scene.push_radial_gradient_full(
            r[0],
            r[1],
            r[2],
            r[3],
            [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5],
            [CARD_W * 0.6, CARD_H * 0.6],
            opaque(0.95, 0.65, 0.30),
            opaque(0.40, 0.10, 0.05),
            0,
            r,
        );
        scene.push_stroke_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(1.0, 0.85, 0.55),
            2.0,
            [RADIUS; 4],
        );
        if let Some(s) = shaper.as_mut() {
            s.push_label(
                scene,
                "Radial + shadow",
                r[0] + 14.0,
                r[3] - 32.0,
                LABEL_SIZE,
                LABEL_COLOR,
            );
        }
    }

    {
        let r = card_rect(2, 1);
        scene.push_rect_clipped_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            opaque(0.05, 0.05, 0.06),
            0,
            r,
            [RADIUS; 4],
        );
        scene.push_image_full_rounded(
            r[0],
            r[1],
            r[2],
            r[3],
            [0.0, 0.0, 1.0, 1.0],
            opaque(0.85, 0.85, 0.85),
            image_key,
            0,
            r,
            [RADIUS; 4],
        );
        let badge = [r[2] - 80.0, r[3] - 48.0, r[2] - 16.0, r[3] - 16.0];
        scene.push_rect_clipped_rounded(
            badge[0],
            badge[1],
            badge[2],
            badge[3],
            rgba(0.95, 0.20, 0.55, 1.0),
            0,
            r,
            [6.0, 6.0, 6.0, 6.0],
        );
        if let Some(s) = shaper.as_mut() {
            s.push_label(
                scene,
                "Z-order probe",
                r[0] + 14.0,
                r[3] - 32.0,
                LABEL_SIZE,
                LABEL_COLOR,
            );
        }
    }
}

fn output_path() -> PathBuf {
    if let Ok(custom) = std::env::var("NETRENDER_DEMO_OUT") {
        return PathBuf::from(custom);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("output")
        .join("demo_card_grid.png")
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create output dir");
    }
    let file = std::fs::File::create(path)
        .unwrap_or_else(|e| panic!("creating {}: {}", path.display(), e));
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png pixels");
}

fn main() {
    let handles = boot().expect("wgpu boot");
    let renderer = create_netrender_instance(
        handles.clone(),
        NetrenderOptions {
            apply_limit_buckets: false,
            tile_cache_size: Some(TILE),
            enable_vello: true,
            enable_tile_dirty_overlay: false,
            tile_dirty_overlay_window_frames: 0,
            backends: None,
            optional_features: wgpu::Features::empty(),
        },
    )
    .expect("create_netrender_instance");

    const IMAGE_KEY: u64 = 0x00DE_C0DE_CA4D;
    const SHADOW_KEY: u64 = 0x000D_1205_DAD0;

    let r5 = card_rect(1, 1);
    let shadow_dim = VH;
    renderer.build_box_shadow_mask(
        SHADOW_KEY,
        shadow_dim,
        [r5[0], r5[1], r5[2], r5[3]],
        RADIUS,
        12.0,
        false,
    );

    let mut shaper = TextShaper::try_setup();
    let mut scene = Scene::new(VW, VH);
    scene.set_image_source(IMAGE_KEY, checker_image());

    let shadow = ShadowDef {
        image_key: SHADOW_KEY,
        mask_dim: shadow_dim,
        target_rect: [r5[0] - 6.0, r5[1] + 4.0, r5[2] + 6.0, r5[3] + 14.0],
        color: rgba(0.0, 0.0, 0.0, 0.55),
    };
    build_cards(&mut scene, &mut shaper, IMAGE_KEY, &shadow);

    let target = handles.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("demo_card_grid target"),
        size: wgpu::Extent3d {
            width: VW,
            height: VH,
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
    let view = target.create_view(&wgpu::TextureViewDescriptor {
        label: Some("demo_card_grid view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });

    renderer.render_vello(&scene, &view, ColorLoad::Clear(wgpu::Color::BLACK));
    let bytes = renderer.wgpu_device.read_rgba8_texture(&target, VW, VH);

    let out = output_path();
    write_png(&out, VW, VH, &bytes);
    println!("demo_card_grid: wrote {}", out.display());
}
