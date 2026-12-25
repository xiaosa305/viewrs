use crate::platform;
use eframe::egui::{self, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, epaint};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};
use viewrs_annotate::{AnnotateError, PositionedGlyph, RasterFontRef, layout_annotation_text};
use viewrs_annotate::{
    Annotation, AnnotationDocument, AnnotationId, AnnotationKind, AnnotationStyle, handles,
};
use viewrs_core::CancelToken;
use viewrs_core::{ImagePoint, ImageRect, ImageSize, ViewportTransform};

fn screen(canvas: Rect, transform: ViewportTransform, point: ImagePoint) -> Option<Pos2> {
    let p = transform.image_to_screen(point)?;
    let pos = canvas.min + egui::vec2(p.x as f32, p.y as f32);
    pos.is_finite().then_some(pos)
}

pub(super) fn paint_document(
    ui: &egui::Ui,
    canvas: Rect,
    transform: ViewportTransform,
    size: ImageSize,
    doc: &AnnotationDocument,
    selected: Option<AnnotationId>,
    editing: bool,
) {
    let Some(bounds) = transform.image_bounds_in_screen(size) else {
        return;
    };
    let image = Rect::from_min_max(
        canvas.min + egui::vec2(bounds.min.x as f32, bounds.min.y as f32),
        canvas.min + egui::vec2(bounds.max.x as f32, bounds.max.y as f32),
    );
    let painter = ui.painter_at(canvas.intersect(image));
    let mut selection = None;
    for annotation in doc.annotations() {
        if Some(annotation.id) == selected {
            if editing {
                continue;
            }
            selection = Some(annotation);
        }
        paint_annotation(
            &painter,
            canvas,
            transform,
            &annotation.kind,
            annotation.style,
        );
    }
    if let Some(item) = selection {
        paint_selection(&ui.painter_at(canvas), canvas, transform, item);
    }
}

fn paint_selection(
    painter: &Painter,
    canvas: Rect,
    transform: ViewportTransform,
    item: &Annotation,
) {
    let points: Vec<_> = handles(item)
        .iter()
        .filter_map(|h| screen(canvas, transform, h.point))
        .collect();
    let mut bounds = Rect::from_points(&points);
    if let AnnotationKind::Callout { radius, .. } = item.kind
        && let Some(&center) = points.first()
    {
        bounds = Rect::from_center_size(
            center,
            egui::Vec2::splat((2.0 * radius * transform.scale()) as f32),
        );
    }
    let accent = Color32::from_rgb(43, 154, 244);
    painter.rect_stroke(
        bounds.expand(2.0),
        0,
        Stroke::new(1.5, accent),
        StrokeKind::Middle,
    );
    for point in points {
        painter.circle(point, 4.0, Color32::WHITE, Stroke::new(1.5, accent));
    }
}

pub(super) fn paint_annotation(
    painter: &Painter,
    canvas: Rect,
    transform: ViewportTransform,
    kind: &AnnotationKind,
    style: AnnotationStyle,
) {
    use AnnotationKind::{
        Arrow, Callout, Ellipse, Freehand, Highlighter, Line, Rect as BoxRect, RoundedRect, TextBox,
    };
    let scale = transform.scale();
    let project = |point| screen(canvas, transform, point);
    let rect = |bounds: ImageRect| {
        Some(Rect::from_min_max(
            project(bounds.min)?,
            project(bounds.max)?,
        ))
    };
    let color = |[r, g, b, a]: [u8; 4]| {
        Color32::from_rgba_unmultiplied(r, g, b, (f64::from(a) * style.opacity).round() as u8)
    };
    let mut ink = style.stroke;
    if matches!(kind, Highlighter { .. }) {
        ink[3] = ink[3].min(128);
    }
    let stroke = Stroke::new((style.stroke_width * scale) as f32, color(ink));
    let fill = style.fill.map_or(Color32::TRANSPARENT, color);
    match kind {
        BoxRect(bounds) => {
            if let Some(rect) = rect(*bounds) {
                painter.rect(rect, 0, fill, stroke, StrokeKind::Middle);
            }
        }
        RoundedRect {
            rect: bounds,
            corner_radius,
        } => {
            if let Some(rect) = rect(*bounds) {
                let mut points = Vec::new();
                epaint::tessellator::path::rounded_rectangle(
                    &mut points,
                    epaint::RoundedRect::new(rect, (*corner_radius * scale) as f32),
                );
                painter.add(Shape::convex_polygon(points, fill, stroke));
            }
        }
        Ellipse(bounds) => {
            if let Some(rect) = rect(*bounds) {
                let radius = rect.size() * 0.5;
                painter.add(Shape::ellipse_filled(rect.center(), radius, fill));
                painter.add(Shape::ellipse_stroke(rect.center(), radius, stroke));
            }
        }
        Arrow { start, end } | Line { start, end } => {
            if let (Some(a), Some(b)) = (project(*start), project(*end)) {
                painter.line_segment([a, b], stroke);
                let delta = b - a;
                if matches!(kind, Arrow { .. }) && delta.length() > 0.0 {
                    let depth = (stroke.width * 4.0)
                        .max(6.0 * scale as f32)
                        .min(delta.length());
                    let axis = delta.normalized() * depth;
                    let wing = axis.rot90() * 0.5;
                    painter.add(Shape::line(
                        vec![b - axis - wing, b, b - axis + wing],
                        stroke,
                    ));
                }
            }
        }
        Freehand { points } | Highlighter { points } => {
            let mut path: Vec<_> = points.iter().copied().filter_map(project).collect();
            path.dedup();
            if let [point] = path.as_slice() {
                painter.circle_filled(*point, stroke.width * 0.5, stroke.color);
            } else if path.len() > 1 {
                painter.add(Shape::line(path, stroke));
            }
        }
        TextBox {
            rect: bounds, text, ..
        } => {
            if let Some(rect) = rect(*bounds) {
                painter.rect_filled(rect, 0, fill);
                if !text.is_empty() && painter.clip_rect().intersects(rect) {
                    paint_text(
                        &painter.with_clip_rect(rect),
                        canvas,
                        transform,
                        kind,
                        stroke.color,
                    );
                }
            }
        }
        Callout { center, radius, .. } => {
            if let Some(center) = project(*center) {
                let radius = (*radius * scale) as f32;
                painter.circle(center, radius, fill, stroke);
                let clip = Rect::from_center_size(center, egui::Vec2::splat(radius * 2.0));
                paint_text(
                    &painter.with_clip_rect(clip),
                    canvas,
                    transform,
                    kind,
                    stroke.color,
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
struct LayoutKey<'a> {
    kind: &'a AnnotationKind,
    fonts: &'a [RasterFontRef],
}

impl Hash for LayoutKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.fonts.as_ptr().hash(state);
        std::mem::discriminant(self.kind).hash(state);
        match self.kind {
            AnnotationKind::TextBox {
                rect,
                text,
                font_size,
            } => {
                [rect.min.x, rect.min.y, rect.max.x, rect.max.y, *font_size]
                    .map(f64::to_bits)
                    .hash(state);
                text.hash(state);
            }
            AnnotationKind::Callout {
                center,
                radius,
                number,
            } => {
                [center.x, center.y, *radius].map(f64::to_bits).hash(state);
                number.hash(state);
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Layout;

type Glyphs = Result<Arc<[PositionedGlyph]>, AnnotateError>;

impl egui::cache::ComputerMut<LayoutKey<'_>, Glyphs> for Layout {
    fn compute(&mut self, key: LayoutKey<'_>) -> Glyphs {
        layout_annotation_text(key.kind, key.fonts, &CancelToken::new()).map(Into::into)
    }
}

fn paint_text(
    painter: &Painter,
    canvas: Rect,
    transform: ViewportTransform,
    kind: &AnnotationKind,
    color: Color32,
) {
    let fonts = platform::annotation_fonts(painter.ctx());
    let layout = painter.ctx().memory_mut(|memory| {
        memory
            .caches
            .cache::<egui::cache::FrameCache<Glyphs, Layout>>()
            .get(LayoutKey {
                kind,
                fonts: &fonts.raster,
            })
            .clone()
    });
    let Ok(glyphs) = layout else {
        // 缺字时保留 egui 替代字形，合成器仍会返回原始排版错误。
        if let AnnotationKind::TextBox {
            rect,
            text,
            font_size,
        } = kind
            && let Some(origin) = screen(canvas, transform, rect.min)
        {
            let height = (*font_size * transform.scale()) as f32;
            let size = height.clamp(12.0, 64.0);
            let line = painter.layout(
                text.clone(),
                FontId::proportional(size),
                color,
                ((rect.max.x - rect.min.x) * f64::from(size) / font_size) as f32,
            );
            let mut shape = epaint::TextShape::new(Pos2::ZERO, line, color);
            shape.transform(egui::emath::TSTransform::new(
                origin.to_vec2(),
                height / size,
            ));
            painter.add(shape);
        }
        return;
    };
    for glyph in glyphs.iter() {
        if glyph.character.is_whitespace() {
            continue;
        }
        let Some(position) = screen(canvas, transform, glyph.baseline) else {
            continue;
        };
        // 固定纹理字号，按导出端的 em 和基线缩放。放大画布时不分配巨大字形。
        let font = FontId::new(64.0, fonts.families[glyph.font_index].clone());
        let text = painter.layout_no_wrap(glyph.character.to_string(), font, color);
        let Some(row) = text.rows.first() else {
            continue;
        };
        let Some(first) = row.glyphs.first() else {
            continue;
        };
        let origin = Pos2::ZERO - row.pos.to_vec2() - first.pos.to_vec2();
        let mut shape = epaint::TextShape::new(origin, text, color);
        let scale = glyph.em_size * transform.scale() as f32 / 64.0;
        shape.transform(egui::emath::TSTransform::new(position.to_vec2(), scale));
        painter.add(shape);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use viewrs_annotate::composite_annotations;
    use viewrs_core::{RgbaBuffer, ViewportSize, ZoomLimits};

    #[test]
    fn narrow_box_keeps_ten_ubuntu_glyphs_on_the_exported_line() {
        let ctx = egui::Context::default();
        platform::install_fonts(&ctx, None);
        let fonts = platform::annotation_fonts(&ctx);
        assert!(Arc::ptr_eq(&fonts, &platform::annotation_fonts(&ctx)));
        let size = ImageSize {
            width: 120,
            height: 20,
        };
        let transform = ViewportTransform::actual_size(
            size,
            ViewportSize {
                width: 120.0,
                height: 20.0,
            },
            1.0,
            ZoomLimits::default(),
        )
        .unwrap();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(120.0, 20.0));
        let kind = AnnotationKind::TextBox {
            rect: ImageRect {
                min: ImagePoint { x: 0.0, y: 0.0 },
                max: ImagePoint { x: 120.0, y: 20.0 },
            },
            text: "AAAAAAAAAA".into(),
            font_size: 20.0,
        };
        let layout = layout_annotation_text(&kind, &fonts.raster, &CancelToken::new()).unwrap();
        assert_eq!(layout.len(), 10);
        assert!((layout[0].em_size - 20_000.0 / 1121.0).abs() < 0.001);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            paint_annotation(
                &ui.painter_at(canvas),
                canvas,
                transform,
                &kind,
                AnnotationStyle::default(),
            )
        });
        output.textures_delta.clear();
        let letters = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(t) if t.galley.text() == "A" => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(letters.len(), 10);
        assert!(
            letters
                .iter()
                .all(|r| r.top() == letters[0].top() && canvas.intersects(*r))
        );
        let base = RgbaBuffer::new_filled(size, [0; 4]).unwrap();
        let mut doc = AnnotationDocument::default();
        doc.add(kind, AnnotationStyle::default()).unwrap();
        let image = composite_annotations(&base, &doc, &fonts.raster, &CancelToken::new()).unwrap();
        let rightmost = image
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, pixel)| (pixel[3] > 0).then_some(i % 120))
            .max()
            .unwrap();
        assert!(rightmost > 105 && (rightmost as f32 - letters[9].right()).abs() < 2.0);
    }
}
