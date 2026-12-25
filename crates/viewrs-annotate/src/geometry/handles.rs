use viewrs_core::{CancelToken, ImagePoint, ImageRect};

use crate::{AnnotateError, Annotation, AnnotationKind::*, model::finite};

use super::{center, distance, max_radius, normalized, transform::map_points};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandleKind {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    Start,
    End,
    Center,
    Radius,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnnotationHandle {
    pub kind: HandleKind,
    pub point: ImagePoint,
}

fn bounds(item: &Annotation) -> Option<ImageRect> {
    match &item.kind {
        Rect(rect) | RoundedRect { rect, .. } | Ellipse(rect) | TextBox { rect, .. } => Some(*rect),
        Freehand { points } | Highlighter { points } => {
            let first = *points.first()?;
            let mut rect = ImageRect {
                min: first,
                max: first,
            };
            for p in points {
                rect.min.x = rect.min.x.min(p.x);
                rect.min.y = rect.min.y.min(p.y);
                rect.max.x = rect.max.x.max(p.x);
                rect.max.y = rect.max.y.max(p.y);
            }
            Some(rect)
        }
        _ => None,
    }
}

pub fn handles(item: &Annotation) -> Vec<AnnotationHandle> {
    use HandleKind::*;
    let handle = |kind, point| AnnotationHandle { kind, point };
    match item.kind {
        Line { start, end } | Arrow { start, end } => vec![handle(Start, start), handle(End, end)],
        Callout { center, radius, .. } => vec![
            handle(Center, center),
            handle(
                Radius,
                ImagePoint {
                    x: center.x + radius,
                    y: center.y,
                },
            ),
        ],
        _ => {
            let Some(rect) = bounds(item) else {
                return Vec::new();
            };
            let ImageRect { min, max } = rect;
            let mid = center(rect);
            vec![
                handle(TopLeft, min),
                handle(Top, ImagePoint { x: mid.x, y: min.y }),
                handle(TopRight, ImagePoint { x: max.x, y: min.y }),
                handle(Right, ImagePoint { x: max.x, y: mid.y }),
                handle(BottomRight, max),
                handle(Bottom, ImagePoint { x: mid.x, y: max.y }),
                handle(BottomLeft, ImagePoint { x: min.x, y: max.y }),
                handle(Left, ImagePoint { x: min.x, y: mid.y }),
            ]
        }
    }
}

pub fn hit_test_handle(
    item: &Annotation,
    point: ImagePoint,
    tolerance_px: f64,
) -> Option<AnnotationHandle> {
    if !finite(point) || !tolerance_px.is_finite() || tolerance_px < 0.0 {
        return None;
    }
    handles(item)
        .into_iter()
        .filter(|h| distance(h.point, point) <= tolerance_px)
        .min_by(|a, b| distance(a.point, point).total_cmp(&distance(b.point, point)))
}

/// 将指定句柄拖至原图绝对坐标，跨越对边时自动规范化矩形。
pub fn apply_handle_drag(
    item: &mut Annotation,
    handle: HandleKind,
    point: ImagePoint,
) -> Result<(), AnnotateError> {
    use HandleKind::*;
    if !finite(point) {
        return Err(AnnotateError::InvalidGeometry);
    }
    let mut next = item.clone();
    match (&mut next.kind, handle) {
        (Line { start, .. } | Arrow { start, .. }, Start) => *start = point,
        (Line { end, .. } | Arrow { end, .. }, End) => *end = point,
        (Callout { center, .. }, Center) => *center = point,
        (Callout { center, radius, .. }, Radius) => *radius = distance(*center, point),
        (kind, _) => {
            let old = bounds(item).ok_or(AnnotateError::InvalidGeometry)?;
            let mut new = old;
            match handle {
                TopLeft => new.min = point,
                Top => new.min.y = point.y,
                TopRight => {
                    new.max.x = point.x;
                    new.min.y = point.y;
                }
                Right => new.max.x = point.x,
                BottomRight => new.max = point,
                Bottom => new.max.y = point.y,
                BottomLeft => {
                    new.min.x = point.x;
                    new.max.y = point.y;
                }
                Left => new.min.x = point.x,
                _ => return Err(AnnotateError::InvalidGeometry),
            }
            let updated = normalized(new.min, new.max);
            match kind {
                Rect(rect) | Ellipse(rect) | TextBox { rect, .. } => *rect = updated,
                RoundedRect {
                    rect,
                    corner_radius,
                } => {
                    *rect = updated;
                    *corner_radius = corner_radius.min(max_radius(*rect));
                }
                Freehand { points } | Highlighter { points } => {
                    let remap = |v, a, b, c, d| {
                        if a == b {
                            if c == a { d } else { c }
                        } else {
                            c + (v - a) / (b - a) * (d - c)
                        }
                    };
                    for p in points {
                        p.x = remap(p.x, old.min.x, old.max.x, new.min.x, new.max.x);
                        p.y = remap(p.y, old.min.y, old.max.y, new.min.y, new.max.y);
                    }
                }
                _ => return Err(AnnotateError::InvalidGeometry),
            }
        }
    }
    next.validate()?;
    *item = next;
    Ok(())
}

pub fn translate(item: &mut Annotation, dx: f64, dy: f64) -> Result<(), AnnotateError> {
    let mut next = item.clone();
    map_points(
        &mut next,
        |p| ImagePoint {
            x: p.x + dx,
            y: p.y + dy,
        },
        &CancelToken::new(),
    )?;
    next.validate()?;
    *item = next;
    Ok(())
}
