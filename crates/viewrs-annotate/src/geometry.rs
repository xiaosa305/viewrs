mod handles;
mod hit;
mod transform;

use viewrs_core::{ImagePoint, ImageRect};

pub use handles::{
    AnnotationHandle, HandleKind, apply_handle_drag, handles, hit_test_handle, translate,
};
pub use hit::hit_test;
pub use transform::{GeometryTransform, transform_annotations, transform_annotations_with_cancel};

fn distance(a: ImagePoint, b: ImagePoint) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn normalized(a: ImagePoint, b: ImagePoint) -> ImageRect {
    ImageRect {
        min: ImagePoint {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
        },
        max: ImagePoint {
            x: a.x.max(b.x),
            y: a.y.max(b.y),
        },
    }
}

fn center(rect: ImageRect) -> ImagePoint {
    ImagePoint {
        x: rect.min.x.midpoint(rect.max.x),
        y: rect.min.y.midpoint(rect.max.y),
    }
}

fn max_radius(rect: ImageRect) -> f64 {
    (rect.max.x - rect.min.x).min(rect.max.y - rect.min.y) / 2.0
}

pub(crate) fn arrow_wings(start: ImagePoint, end: ImagePoint, width: f64) -> [ImagePoint; 2] {
    let len = distance(start, end);
    let depth = (width * 4.0).max(6.0).min(len);
    let dx = (end.x - start.x) / len * depth;
    let dy = (end.y - start.y) / len * depth;
    [-0.5, 0.5].map(|scale| ImagePoint {
        x: end.x - dx + scale * dy,
        y: end.y - dy - scale * dx,
    })
}
