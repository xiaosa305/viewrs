mod text;

use std::sync::Arc;

use tiny_skia::{
    FillRule, IntSize, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};
use viewrs_core::{CancelToken, ImagePoint, ImageRect, RgbaBuffer};

use crate::{
    AnnotateError, Annotation, AnnotationDocument, AnnotationKind, check_cancelled,
    geometry::arrow_wings,
};

#[derive(Clone, Debug)]
pub struct RasterFontRef {
    pub bytes: Arc<[u8]>,
    pub face_index: u32,
}

fn premultiply([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let scale = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
    [scale(r), scale(g), scale(b), a]
}

fn straight([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    if a == 0 {
        return [0; 4];
    }
    let alpha = u16::from(a);
    let scale = |v: u8| ((u16::from(v) * 255 + alpha / 2) / alpha).min(255) as u8;
    [scale(r), scale(g), scale(b), a]
}

/// 按文档顺序绘制。输入和结果均为直通 RGBA8，字体按传入顺序回退。
pub fn composite_annotations(
    base: &RgbaBuffer,
    doc: &AnnotationDocument,
    fonts: &[RasterFontRef],
    cancel: &CancelToken,
) -> Result<RgbaBuffer, AnnotateError> {
    check_cancelled(cancel)?;
    let size =
        IntSize::from_wh(base.width(), base.height()).ok_or(AnnotateError::InvalidGeometry)?;
    let input = base.as_bytes().as_chunks::<4>().0;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(input.len())
        .map_err(|_| AnnotateError::AllocationFailed)?;
    for row in input.chunks_exact(base.width() as usize) {
        check_cancelled(cancel)?;
        pixels.extend(row.iter().copied().map(premultiply));
    }
    let mut canvas =
        Pixmap::from_vec(pixels.into_flattened(), size).ok_or(AnnotateError::InvalidGeometry)?;
    let mut faces = text::Faces::default();
    for annotation in doc.annotations() {
        check_cancelled(cancel)?;
        draw(&mut canvas, annotation, &mut faces, fonts, cancel)?;
    }
    let mut bytes = canvas.take();
    for (row, source) in bytes
        .as_chunks_mut::<4>()
        .0
        .chunks_exact_mut(base.width() as usize)
        .zip(input.chunks_exact(base.width() as usize))
    {
        check_cancelled(cancel)?;
        for (pixel, &original) in row.iter_mut().zip(source) {
            // 避免预乘量化改变未覆盖区域的低透明度颜色和透明像素隐藏的 RGB。
            *pixel = if *pixel == premultiply(original) {
                original
            } else {
                straight(*pixel)
            };
        }
    }
    check_cancelled(cancel)?;
    RgbaBuffer::new(base.size(), bytes).map_err(|_| AnnotateError::InvalidGeometry)
}

fn paint([r, g, b, a]: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

fn rectangle(rect: ImageRect) -> Result<Rect, AnnotateError> {
    Rect::from_ltrb(
        rect.min.x as f32,
        rect.min.y as f32,
        rect.max.x as f32,
        rect.max.y as f32,
    )
    .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
    .ok_or(AnnotateError::InvalidGeometry)
}

fn rounded_rect(rect: Rect, r: f32) -> Option<Path> {
    let (x, y, u, v) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    // 三次贝塞尔曲线近似四分之一圆弧，控制点距端点 4/3 * tan(π/8) 个半径。
    let d = r * (1.0 - 0.552_284_8);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(u - r, y);
    p.cubic_to(u - d, y, u, y + d, u, y + r);
    p.line_to(u, v - r);
    p.cubic_to(u, v - d, u - d, v, u - r, v);
    p.line_to(x + r, v);
    p.cubic_to(x + d, v, x, v - d, x, v - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + d, x + d, y, x + r, y);
    p.close();
    p.finish()
}

fn xy(point: ImagePoint) -> Result<(f32, f32), AnnotateError> {
    let (x, y) = (point.x as f32, point.y as f32);
    if !x.is_finite() || !y.is_finite() {
        return Err(AnnotateError::InvalidGeometry);
    }
    Ok((x, y))
}

fn draw<'a>(
    canvas: &mut Pixmap,
    annotation: &Annotation,
    faces: &mut text::Faces<'a>,
    fonts: &'a [RasterFontRef],
    cancel: &CancelToken,
) -> Result<(), AnnotateError> {
    use AnnotationKind::*;
    let style = annotation.style;
    let width = style.stroke_width as f32;
    if !width.is_finite() || width <= 0.0 {
        return Err(AnnotateError::InvalidGeometry);
    }
    let color = |mut c: [u8; 4]| {
        c[3] = (f64::from(c[3]) * style.opacity).round() as u8;
        c
    };
    let kind = &annotation.kind;
    let mut stroke = style.stroke;
    if matches!(kind, Highlighter { .. }) {
        stroke[3] = stroke[3].min(128);
    }
    let ink = color(stroke);
    let mut fill = style.fill.map(color);
    let mut outline = true;
    let path = match kind {
        Rect(rect) | TextBox { rect, .. } => {
            outline = matches!(kind, Rect(_));
            Some(PathBuilder::from_rect(rectangle(*rect)?))
        }
        RoundedRect {
            rect,
            corner_radius,
        } => rounded_rect(rectangle(*rect)?, *corner_radius as f32),
        Ellipse(rect) => PathBuilder::from_oval(rectangle(*rect)?),
        Callout { center, radius, .. } => {
            let (x, y) = xy(*center)?;
            PathBuilder::from_circle(x, y, *radius as f32)
        }
        Line { start, end } | Arrow { start, end } => {
            fill = None;
            let mut p = PathBuilder::new();
            let (x, y) = xy(*start)?;
            let (u, v) = xy(*end)?;
            p.move_to(x, y);
            p.line_to(u, v);
            if matches!(kind, Arrow { .. }) {
                let [a, b] = arrow_wings(*start, *end, style.stroke_width);
                let (ax, ay) = xy(a)?;
                let (bx, by) = xy(b)?;
                p.move_to(ax, ay);
                p.line_to(u, v);
                p.line_to(bx, by);
            }
            p.finish()
        }
        Freehand { points } | Highlighter { points } => {
            let (x, y) = xy(points[0])?;
            let mut p = PathBuilder::new();
            p.move_to(x, y);
            for &point in &points[1..] {
                check_cancelled(cancel)?;
                let (u, v) = xy(point)?;
                if (u, v) != (x, y) || p.len() > 1 {
                    p.line_to(u, v);
                }
            }
            if p.len() == 1 {
                fill = Some(ink);
                outline = false;
                PathBuilder::from_circle(x, y, width / 2.0)
            } else {
                fill = None;
                p.finish()
            }
        }
    }
    .ok_or(AnnotateError::InvalidGeometry)?;
    if let Some(fill) = fill {
        canvas.fill_path(
            &path,
            &paint(fill),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if outline {
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: if matches!(kind, Rect(_)) {
                LineJoin::Miter
            } else {
                LineJoin::Round
            },
            ..Stroke::default()
        };
        canvas.stroke_path(&path, &paint(ink), &stroke, Transform::identity(), None);
    }
    match kind {
        TextBox {
            rect,
            text,
            font_size,
        } if !text.is_empty() => {
            faces.load(fonts, cancel)?;
            faces.draw_box(
                canvas,
                rectangle(*rect)?,
                text,
                *font_size as f32,
                ink,
                cancel,
            )?;
        }
        Callout {
            center,
            radius,
            number,
        } => {
            faces.load(fonts, cancel)?;
            faces.draw_number(canvas, xy(*center)?, *radius as f32, *number, ink, cancel)?;
        }
        _ => {}
    }
    Ok(())
}
