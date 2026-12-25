use viewrs_core::{ImagePoint, ImageRect};

use crate::{Annotation, AnnotationDocument, AnnotationId, AnnotationKind::*, model::finite};

use super::{arrow_wings, center, distance};

pub fn hit_test(
    doc: &AnnotationDocument,
    point: ImagePoint,
    tolerance_px: f64,
) -> Option<AnnotationId> {
    if !finite(point) || !tolerance_px.is_finite() || tolerance_px < 0.0 {
        return None;
    }
    let query = ImageRect {
        min: point,
        max: point,
    };
    doc.annotations()
        .iter()
        .rev()
        .find(|item| item.style.opacity > 0.0 && visible_hit(item, query, tolerance_px))
        .map(|item| item.id)
}

fn nearest(rect: ImageRect, point: ImagePoint) -> ImagePoint {
    ImagePoint {
        x: point.x.clamp(rect.min.x, rect.max.x),
        y: point.y.clamp(rect.min.y, rect.max.y),
    }
}

fn corners(rect: ImageRect) -> [ImagePoint; 4] {
    [
        rect.min,
        rect.max,
        ImagePoint {
            x: rect.min.x,
            y: rect.max.y,
        },
        ImagePoint {
            x: rect.max.x,
            y: rect.min.y,
        },
    ]
}

fn point_segment(point: ImagePoint, a: ImagePoint, b: ImagePoint) -> f64 {
    let len = distance(a, b);
    if len == 0.0 {
        return distance(point, a);
    }
    let dx = (b.x - a.x) / len;
    let dy = (b.y - a.y) / len;
    let along = ((point.x - a.x) * dx + (point.y - a.y) * dy).clamp(0.0, len);
    distance(
        point,
        ImagePoint {
            x: a.x + dx * along,
            y: a.y + dy * along,
        },
    )
}

fn segment_intersects(a: ImagePoint, b: ImagePoint, query: ImageRect, radius: f64) -> bool {
    if query.min == query.max {
        return point_segment(query.min, a, b) <= radius;
    }
    if distance(a, nearest(query, a)) <= radius || distance(b, nearest(query, b)) <= radius {
        return true;
    }
    // 两个端点都可能在框外。区间相交检测中心线穿越，再检查圆头描边擦过角点。
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for (start, end, min, max) in [
        (a.x, b.x, query.min.x, query.max.x),
        (a.y, b.y, query.min.y, query.max.y),
    ] {
        if start == end {
            if start < min || start > max {
                hi = -1.0;
                break;
            }
            continue;
        }
        let t0 = (min - start) / (end - start);
        let t1 = (max - start) / (end - start);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
    }
    lo <= hi
        || corners(query)
            .iter()
            .any(|&p| point_segment(p, a, b) <= radius)
}

// 对称凸图形到查询矩形的最近点来自中心投影，最远点位于四角。
fn area_intersects(
    query: ImageRect,
    origin: ImagePoint,
    filled: bool,
    radius: f64,
    signed: impl Fn(ImagePoint) -> f64,
) -> bool {
    signed(nearest(query, origin)) <= radius
        && (filled || corners(query).into_iter().any(|p| signed(p) >= -radius))
}

fn rect_distance(rect: ImageRect, p: ImagePoint, r: f64) -> f64 {
    let dx = (rect.min.x - p.x).max(p.x - rect.max.x) + r;
    let dy = (rect.min.y - p.y).max(p.y - rect.max.y) + r;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

// 在第一象限求椭圆最近点，按法线约束二分拉格朗日乘子。长轴上的点单独处理。
fn ellipse_distance(rect: ImageRect, point: ImagePoint) -> f64 {
    let c = center(rect);
    let (mut a, mut b) = (
        (rect.max.x - rect.min.x) / 2.0,
        (rect.max.y - rect.min.y) / 2.0,
    );
    let (mut x, mut y) = ((point.x - c.x).abs(), (point.y - c.y).abs());
    if a < b {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut x, &mut y);
    }
    if a == b {
        return x.hypot(y) - a;
    }
    if y == 0.0 {
        let u = a * x / (a * a - b * b);
        return if u >= 1.0 {
            x - a
        } else {
            -(a * u - x).hypot(b * (1.0 - u * u).sqrt())
        };
    }
    let inside = (x / a).hypot(y / b) < 1.0;
    let mut low = if inside { -b * b } else { 0.0 };
    let mut high = if inside { 0.0 } else { (a * x).hypot(b * y) };
    let project = |t| (a * x / (a * a + t), b * y / (b * b + t));
    for _ in 0..56 {
        let mid = low.midpoint(high);
        let (u, v) = project(mid);
        if u.hypot(v) > 1.0 {
            low = mid;
        } else {
            high = mid;
        }
    }
    let (u, v) = project(high);
    let d = (a * u - x).hypot(b * v - y);
    if inside { -d } else { d }
}

fn visible_hit(item: &Annotation, query: ImageRect, tolerance: f64) -> bool {
    let style = item.style;
    let filled = style.fill.is_some_and(|c| c[3] != 0);
    let stroke = style.stroke[3] != 0;
    if !stroke
        && !(filled
            && matches!(
                item.kind,
                Rect(_) | RoundedRect { .. } | Ellipse(_) | TextBox { .. } | Callout { .. }
            ))
    {
        return false;
    }
    let radius = if stroke {
        style.stroke_width / 2.0 + tolerance
    } else {
        tolerance
    };
    intersects(item, query, tolerance, radius, filled)
}

pub(super) fn intersects_crop(item: &Annotation, query: ImageRect) -> bool {
    intersects(
        item,
        query,
        0.0,
        item.style.stroke_width / 2.0,
        item.style.fill.is_some(),
    )
}

fn intersects(
    item: &Annotation,
    query: ImageRect,
    tolerance: f64,
    radius: f64,
    filled: bool,
) -> bool {
    let segment = |a, b| segment_intersects(a, b, query, radius);
    match &item.kind {
        Rect(rect) => area_intersects(query, center(*rect), filled, radius, |p| {
            (rect.min.x - p.x)
                .max(p.x - rect.max.x)
                .max(rect.min.y - p.y)
                .max(p.y - rect.max.y)
        }),
        RoundedRect {
            rect,
            corner_radius,
        } => area_intersects(query, center(*rect), filled, radius, |p| {
            rect_distance(*rect, p, *corner_radius)
        }),
        Ellipse(rect) => area_intersects(query, center(*rect), filled, radius, |p| {
            ellipse_distance(*rect, p)
        }),
        TextBox { rect, .. } => {
            rect_distance(*rect, nearest(query, center(*rect)), 0.0) <= tolerance
        }
        Callout {
            center, radius: r, ..
        } => distance(*center, nearest(query, *center)) <= r + radius,
        Line { start, end } => segment(*start, *end),
        Arrow { start, end } => {
            segment(*start, *end)
                || arrow_wings(*start, *end, item.style.stroke_width)
                    .into_iter()
                    .any(|wing| segment(wing, *end))
        }
        Freehand { points } | Highlighter { points } => match points.as_slice() {
            [p] => segment(*p, *p),
            _ => points.windows(2).any(|pair| segment(pair[0], pair[1])),
        },
    }
}
