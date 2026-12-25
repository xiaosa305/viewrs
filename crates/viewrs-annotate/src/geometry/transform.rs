use viewrs_core::{CancelToken, ImagePoint, ImageRect, ImageSize, PixelRect};

use crate::{
    AnnotateError, Annotation, AnnotationDocument, AnnotationKind::*, check_cancelled,
    model::finite,
};

use super::{hit::intersects_crop, max_radius, normalized};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GeometryTransform {
    Crop(PixelRect),
    RotateCw90(ImageSize),
    RotateCcw90(ImageSize),
    Rotate180(ImageSize),
    FlipHorizontal(ImageSize),
    FlipVertical(ImageSize),
    Resize { from: ImageSize, to: ImageSize },
}

fn dimensions(size: ImageSize) -> Result<(f64, f64), AnnotateError> {
    if size.width == 0 || size.height == 0 {
        return Err(AnnotateError::InvalidGeometry);
    }
    Ok((size.width.into(), size.height.into()))
}

impl GeometryTransform {
    fn scale(self) -> Result<Option<f64>, AnnotateError> {
        use GeometryTransform::*;
        match self {
            Crop(rect) => rect
                .validate()
                .map_err(|_| AnnotateError::InvalidGeometry)?,
            RotateCw90(size) | RotateCcw90(size) | Rotate180(size) | FlipHorizontal(size)
            | FlipVertical(size) => {
                dimensions(size)?;
            }
            Resize { from, to } => {
                let (w, h) = dimensions(from)?;
                let (tw, th) = dimensions(to)?;
                return Ok(Some(((tw / w) * (th / h)).sqrt()));
            }
        }
        Ok(None)
    }

    fn point(self, ImagePoint { x, y }: ImagePoint) -> ImagePoint {
        use GeometryTransform::*;
        let (x, y) = match self {
            Crop(rect) => (x - f64::from(rect.x), y - f64::from(rect.y)),
            RotateCw90(size) => (f64::from(size.height) - y, x),
            RotateCcw90(size) => (y, f64::from(size.width) - x),
            Rotate180(size) => (f64::from(size.width) - x, f64::from(size.height) - y),
            FlipHorizontal(size) => (f64::from(size.width) - x, y),
            FlipVertical(size) => (x, f64::from(size.height) - y),
            Resize { from, to } => (
                x * (f64::from(to.width) / f64::from(from.width)),
                y * (f64::from(to.height) / f64::from(from.height)),
            ),
        };
        ImagePoint { x, y }
    }
}

pub(super) fn map_points(
    item: &mut Annotation,
    map: impl Fn(ImagePoint) -> ImagePoint,
    cancel: &CancelToken,
) -> Result<(), AnnotateError> {
    match &mut item.kind {
        Rect(rect) | RoundedRect { rect, .. } | Ellipse(rect) | TextBox { rect, .. } => {
            let (a, b) = (map(rect.min), map(rect.max));
            if !finite(a) || !finite(b) {
                return Err(AnnotateError::InvalidGeometry);
            }
            *rect = normalized(a, b);
        }
        Line { start, end } | Arrow { start, end } => {
            *start = map(*start);
            *end = map(*end);
        }
        Freehand { points } | Highlighter { points } => {
            for chunk in points.chunks_mut(4096) {
                check_cancelled(cancel)?;
                for p in chunk {
                    *p = map(*p);
                }
            }
        }
        Callout { center, .. } => *center = map(*center),
    }
    Ok(())
}

pub fn transform_annotations(
    doc: &mut AnnotationDocument,
    transform: GeometryTransform,
) -> Result<(), AnnotateError> {
    transform_annotations_with_cancel(doc, transform, &CancelToken::new())
}

/// 原图边界坐标变换。非等比缩放取两轴比例的几何平均，尺寸下限为 0.1 像素。
pub fn transform_annotations_with_cancel(
    doc: &mut AnnotationDocument,
    transform: GeometryTransform,
    cancel: &CancelToken,
) -> Result<(), AnnotateError> {
    check_cancelled(cancel)?;
    let factor = transform.scale()?;
    let crop = match transform {
        GeometryTransform::Crop(rect) => Some(ImageRect {
            min: ImagePoint {
                x: rect.x.into(),
                y: rect.y.into(),
            },
            max: ImagePoint {
                x: f64::from(rect.x) + f64::from(rect.width),
                y: f64::from(rect.y) + f64::from(rect.height),
            },
        }),
        _ => None,
    };
    let mut output = Vec::new();
    output
        .try_reserve_exact(doc.annotations.len())
        .map_err(|_| AnnotateError::AllocationFailed)?;
    for item in doc.annotations() {
        check_cancelled(cancel)?;
        if crop.is_some_and(|rect| !intersects_crop(item, rect)) {
            continue;
        }
        let mut item = item.clone();
        map_points(&mut item, |p| transform.point(p), cancel)?;
        if let Some(factor) = factor {
            let scaled = |v: f64| (v * factor).max(0.1);
            item.style.stroke_width = scaled(item.style.stroke_width);
            match &mut item.kind {
                RoundedRect {
                    rect,
                    corner_radius,
                } => *corner_radius = scaled(*corner_radius).min(max_radius(*rect)),
                TextBox { font_size, .. } => *font_size = scaled(*font_size),
                Callout { radius, .. } => *radius = scaled(*radius),
                _ => {}
            }
        }
        item.validate()?;
        output.push(item);
    }
    check_cancelled(cancel)?;
    doc.annotations = output;
    Ok(())
}
