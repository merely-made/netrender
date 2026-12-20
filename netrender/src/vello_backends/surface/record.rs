use super::{
    SurfaceBatch, SurfaceDraw, SurfaceFilter, SurfaceItem, SurfaceLayer, SurfacePaint,
    SurfacePixmap, SurfaceShape, reads_backdrop, splits_batch,
};
use std::{ops::Range, sync::Arc};
use vello_sparse_common::{
    filter_effects::{EdgeMode, Filter, FilterPrimitive},
    kurbo::{Affine, BezPath, Rect, Stroke},
    paint::{Image, ImageSource, PaintType},
    peniko::{BlendMode, Compose, Extend, Fill, ImageQuality, ImageSampler, Mix},
};

pub(super) trait Recorder {
    fn reset(&mut self);
    fn set_transform(&mut self, transform: Affine);
    fn set_paint_transform(&mut self, transform: Affine);
    fn set_paint(&mut self, paint: PaintType);
    fn set_fill_rule(&mut self, rule: Fill);
    fn set_stroke(&mut self, stroke: Stroke);
    fn fill_path(&mut self, path: &BezPath);
    fn stroke_path(&mut self, path: &BezPath);
    fn fill_rect(&mut self, rect: &Rect);
    fn push_layer(
        &mut self,
        clip: Option<&BezPath>,
        blend: Option<BlendMode>,
        opacity: Option<f32>,
        filter: Option<Filter>,
    );
    fn pop_layer(&mut self);
    fn flush(&mut self);
    fn failed(&self) -> bool;
    fn size(&self) -> (u16, u16);
    fn filtered(&self, source: &Arc<super::graph::FilteredSource>) -> ImageSource;
    fn image_source(&mut self, pixels: &Arc<SurfacePixmap>) -> ImageSource;
    fn backdrop(&mut self) -> Option<ImageSource>;
}

pub(super) fn record(
    rec: &mut impl Recorder,
    items: &[SurfaceItem],
    skip: &[bool],
    backdrop: bool,
) {
    rec.reset();
    if backdrop {
        draw_backdrop(rec);
    }
    let mut pops: Vec<usize> = Vec::new();
    for (item, _) in items.iter().zip(skip).filter(|(_, skip)| !**skip) {
        match item {
            SurfaceItem::Draw(draw) => draw_item(rec, draw),
            SurfaceItem::PushLayer(layer) => {
                let root = backdrop && pops.is_empty();
                pops.push(push_layer(rec, layer, root));
            }
            SurfaceItem::PopLayer => pop_layers(rec, pops.pop().unwrap_or(1)),
        }
    }
    rec.flush();
}

pub(super) fn probe(
    rec: &mut impl Recorder,
    items: &[SurfaceItem],
    skip: &mut [bool],
) -> Vec<usize> {
    let mut refused = Vec::new();
    let mut stack: Vec<&SurfaceLayer> = Vec::new();
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        if matches!(item, SurfaceItem::PopLayer) {
            stack.pop();
        } else if refuses(rec, &stack, item) {
            refused.push(index);
            let end = subtree_end(items, index);
            skip[index..=end].fill(true);
            index = end;
        } else if let SurfaceItem::PushLayer(layer) = item {
            stack.push(layer);
        }
        index += 1;
    }
    refused
}

fn refuses(rec: &mut impl Recorder, stack: &[&SurfaceLayer], item: &SurfaceItem) -> bool {
    rec.reset();
    let mut pops = 0;
    for layer in stack {
        pops += push_layer(rec, layer, false);
    }
    match item {
        SurfaceItem::Draw(draw) => draw_item(rec, draw),
        SurfaceItem::PushLayer(layer) => {
            let count = push_layer(rec, layer, false);
            pop_layers(rec, count);
        }
        SurfaceItem::PopLayer => {}
    }
    pop_layers(rec, pops);
    rec.flush();
    rec.failed()
}

fn subtree_end(items: &[SurfaceItem], index: usize) -> usize {
    if !matches!(items[index], SurfaceItem::PushLayer(_)) {
        return index;
    }
    let mut depth = 0usize;
    for (offset, item) in items[index..].iter().enumerate() {
        match item {
            SurfaceItem::PushLayer(_) => depth += 1,
            SurfaceItem::PopLayer => {
                depth -= 1;
                if depth == 0 {
                    return index + offset;
                }
            }
            SurfaceItem::Draw(_) => {}
        }
    }
    unreachable!("check_balanced ran first")
}

fn draw_backdrop(rec: &mut impl Recorder) {
    let Some(source) = rec.backdrop() else {
        return;
    };
    let (w, h) = rec.size();
    rec.set_transform(Affine::IDENTITY);
    rec.set_paint_transform(Affine::IDENTITY);
    rec.set_paint(PaintType::Image(image(
        source,
        Extend::Pad,
        Extend::Pad,
        ImageQuality::Low,
        1.0,
    )));
    rec.fill_rect(&Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
}

fn draw_item(rec: &mut impl Recorder, draw: &SurfaceDraw) {
    rec.set_transform(draw.transform);
    rec.set_paint_transform(draw.paint_transform);
    let paint = match &draw.paint {
        SurfacePaint::Solid(color) => PaintType::Solid(*color),
        SurfacePaint::Gradient(gradient) => PaintType::Gradient(gradient.clone()),
        SurfacePaint::Filtered(source) => PaintType::Image(image(
            rec.filtered(source),
            Extend::Pad,
            Extend::Pad,
            ImageQuality::Low,
            1.,
        )),
        SurfacePaint::Image(img) => {
            let source = rec.image_source(&img.pixels);
            PaintType::Image(image(
                source,
                img.extend_x,
                img.extend_y,
                img.quality,
                img.alpha,
            ))
        }
    };
    rec.set_paint(paint);
    match &draw.shape {
        SurfaceShape::Fill { path, rule } => {
            rec.set_fill_rule(*rule);
            rec.fill_path(path);
        }
        SurfaceShape::Stroke { path, stroke } => {
            rec.set_stroke(stroke.clone());
            rec.stroke_path(path);
        }
        SurfaceShape::Rect(rect) => rec.fill_rect(rect),
    }
}

fn push_layer(rec: &mut impl Recorder, layer: &SurfaceLayer, root: bool) -> usize {
    let (inner, outer) = match layer.clips.split_last() {
        Some((inner, outer)) => (Some(inner), outer),
        None => (None, &[][..]),
    };
    let nested = root && reads_backdrop(layer.blend);
    for clip in outer {
        rec.set_transform(layer.transform);
        rec.set_fill_rule(clip.rule);
        if nested {
            let copy = BlendMode::new(Mix::Normal, Compose::Copy);
            rec.push_layer(Some(&clip.path), Some(copy), None, None);
            draw_backdrop(rec);
        } else {
            rec.push_layer(Some(&clip.path), None, None, None);
        }
    }
    rec.set_transform(layer.transform);
    if let Some(clip) = inner {
        rec.set_fill_rule(clip.rule);
    }
    let filter = layer.filter.map(|filter| {
        Filter::from_primitive(match filter {
            SurfaceFilter::Blur {
                std_dev_x,
                std_dev_y,
            } => FilterPrimitive::GaussianBlur {
                std_deviation_x: std_dev_x,
                std_deviation_y: std_dev_y,
                edge_mode: EdgeMode::None,
            },
            SurfaceFilter::DropShadowOnly {
                dx,
                dy,
                std_dev,
                color,
            } => FilterPrimitive::DropShadowOnly {
                dx,
                dy,
                std_deviation: std_dev,
                color,
                edge_mode: EdgeMode::None,
            },
        })
    });
    rec.push_layer(
        inner.map(|clip| &clip.path),
        Some(layer.blend),
        Some(layer.opacity),
        filter,
    );
    outer.len() + 1
}

fn pop_layers(rec: &mut impl Recorder, count: usize) {
    for _ in 0..count {
        rec.pop_layer();
    }
}

pub(super) fn segments(batch: &SurfaceBatch) -> Vec<Range<usize>> {
    let mut depth = 0usize;
    let mut bounds = vec![0];
    for (index, item) in batch.items.iter().enumerate() {
        match item {
            SurfaceItem::PushLayer(layer) => {
                if depth == 0 && index > 0 && splits_batch(layer) {
                    bounds.push(index);
                }
                depth += 1;
            }
            SurfaceItem::PopLayer => depth = depth.saturating_sub(1),
            SurfaceItem::Draw(_) => {}
        }
    }
    bounds.push(batch.items.len());
    bounds
        .windows(2)
        .filter(|w| w[0] < w[1])
        .map(|w| w[0]..w[1])
        .collect()
}

fn image(
    source: ImageSource,
    extend_x: Extend,
    extend_y: Extend,
    quality: ImageQuality,
    alpha: f32,
) -> Image {
    Image {
        image: source,
        sampler: ImageSampler {
            x_extend: extend_x,
            y_extend: extend_y,
            quality,
            alpha,
        },
    }
}

pub(super) fn prepare<T>(
    items: &[SurfaceItem],
    mut render: impl FnMut(&super::graph::FilteredSource, usize) -> Result<T, super::SurfaceError>,
) -> Result<std::collections::HashMap<usize, T>, super::SurfaceError> {
    let mut ready = std::collections::HashMap::new();
    for item in items {
        if let SurfaceItem::Draw(SurfaceDraw {
            paint: SurfacePaint::Filtered(source),
            ..
        }) = item
        {
            let index = ready.len();
            if let std::collections::hash_map::Entry::Vacant(e) =
                ready.entry(Arc::as_ptr(source) as usize)
            {
                e.insert(render(source, index)?);
            }
        }
    }
    Ok(ready)
}
