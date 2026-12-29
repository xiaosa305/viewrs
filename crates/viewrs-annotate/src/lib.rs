//! 会话内矢量标注。

mod command;
mod geometry;
mod model;
mod raster;
mod watermark;

use std::fmt;
use viewrs_core::CancelToken;

pub use command::AnnotateCommand;
pub use geometry::{
    AnnotationHandle, GeometryTransform, HandleKind, apply_handle_drag, handles, hit_test,
    hit_test_handle, transform_annotations, transform_annotations_with_cancel, translate,
};
pub use model::{Annotation, AnnotationDocument, AnnotationId, AnnotationKind, AnnotationStyle};
pub use raster::{PositionedGlyph, RasterFontRef, composite_annotations, layout_annotation_text};

pub use watermark::rasterize_text_watermark_with_cancel;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnnotateError {
    Cancelled,
    InvalidGeometry,
    AllocationFailed,
    MissingGlyph(char),
    InvalidFont,
    NotFound,
    InvalidCommand,
    CounterExhausted,
}

impl fmt::Display for AnnotateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "annotation operation cancelled",
            Self::InvalidGeometry => "invalid annotation geometry or style",
            Self::AllocationFailed => "could not allocate annotation buffer",
            Self::MissingGlyph(ch) => return write!(f, "missing glyph for {ch:?}"),
            Self::InvalidFont => "invalid font",
            Self::NotFound => "annotation not found",
            Self::InvalidCommand => "invalid annotation command",
            Self::CounterExhausted => "annotation counter exhausted",
        })
    }
}

impl std::error::Error for AnnotateError {}

fn check_cancelled(cancel: &CancelToken) -> Result<(), AnnotateError> {
    if cancel.is_cancelled() {
        Err(AnnotateError::Cancelled)
    } else {
        Ok(())
    }
}
