//! 像素编辑管线。

mod command;
mod geometry;
mod local;
mod resize;

use std::fmt;
use viewrs_core::{CancelToken, PixelError};

pub use command::EditCommand;
pub use geometry::{
    AspectRatio, FlipAxis, QuarterTurn, constrain_crop, crop, crop_with_cancel, flip,
    flip_with_cancel, rotate, rotate_with_cancel,
};
pub use local::{PixelRegion, apply_blur, apply_mosaic};
pub use resize::{ResampleFilter, resize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditError {
    Cancelled,
    InvalidParameter,
    EmptyRegion,
    InvalidDimensions,
    AllocationFailed,
}

impl From<PixelError> for EditError {
    fn from(error: PixelError) -> Self {
        match error {
            PixelError::InvalidDimensions
            | PixelError::SizeOverflow
            | PixelError::LengthMismatch => Self::InvalidDimensions,
            PixelError::AllocationFailed => Self::AllocationFailed,
            PixelError::EmptyRegion => Self::EmptyRegion,
        }
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "edit cancelled",
            Self::InvalidParameter => "invalid edit parameter",
            Self::EmptyRegion => "empty edit region",
            Self::InvalidDimensions => "invalid image dimensions",
            Self::AllocationFailed => "could not allocate edit buffer",
        })
    }
}

impl std::error::Error for EditError {}

fn check_cancelled(cancel: &CancelToken) -> Result<(), EditError> {
    if cancel.is_cancelled() {
        Err(EditError::Cancelled)
    } else {
        Ok(())
    }
}
