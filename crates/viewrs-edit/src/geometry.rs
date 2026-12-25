use viewrs_core::{CancelToken, ImageSize, PixelRect, RgbaBuffer};

use crate::{EditError, check_cancelled};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AspectRatio {
    Free,
    Original,
    Ratio(u32, u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuarterTurn {
    Cw90,
    Ccw90,
    Cw180,
}

impl QuarterTurn {
    pub(crate) fn inverse(self) -> Self {
        match self {
            Self::Cw90 => Self::Ccw90,
            Self::Ccw90 => Self::Cw90,
            Self::Cw180 => Self::Cw180,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlipAxis {
    Horizontal,
    Vertical,
}

/// 先裁到图像内，再居中内接。缩短的边向下取整，奇数余量留在右侧或下方。
pub fn constrain_crop(
    rect: PixelRect,
    size: ImageSize,
    aspect: AspectRatio,
) -> Result<PixelRect, EditError> {
    if size.width == 0 || size.height == 0 {
        return Err(EditError::InvalidDimensions);
    }
    let rect = rect.clip_to(size).ok_or(EditError::EmptyRegion)?;
    let (w, h) = match aspect {
        AspectRatio::Free => return Ok(rect),
        AspectRatio::Original => (size.width, size.height),
        AspectRatio::Ratio(0, _) | AspectRatio::Ratio(_, 0) => {
            return Err(EditError::InvalidParameter);
        }
        AspectRatio::Ratio(w, h) => (w, h),
    };
    let w = u64::from(w);
    let h = u64::from(h);
    let (width, height) = if u64::from(rect.width) * h > u64::from(rect.height) * w {
        ((u64::from(rect.height) * w / h) as u32, rect.height)
    } else {
        (rect.width, (u64::from(rect.width) * h / w) as u32)
    };
    let result = PixelRect {
        x: rect.x + (rect.width - width) / 2,
        y: rect.y + (rect.height - height) / 2,
        width,
        height,
    };
    result.validate()?;
    Ok(result)
}

pub fn crop(source: &RgbaBuffer, rect: PixelRect) -> Result<RgbaBuffer, EditError> {
    Ok(source.extract_region(rect)?)
}

pub fn crop_with_cancel(
    source: &RgbaBuffer,
    rect: PixelRect,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    check_cancelled(cancel)?;
    let rect = rect.clip_to(source.size()).ok_or(EditError::EmptyRegion)?;
    let size = ImageSize {
        width: rect.width,
        height: rect.height,
    };
    let stride = source.width() as usize * 4;
    let row_len = rect.width as usize * 4;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(row_len * rect.height as usize)
        .map_err(|_| EditError::AllocationFailed)?;
    for y in rect.y..rect.y + rect.height {
        let start = y as usize * stride + rect.x as usize * 4;
        for chunk in source.as_bytes()[start..start + row_len].chunks(64 * 1024) {
            check_cancelled(cancel)?;
            pixels.extend_from_slice(chunk);
        }
    }
    check_cancelled(cancel)?;
    Ok(RgbaBuffer::new(size, pixels)?)
}

pub fn rotate(source: &RgbaBuffer, turn: QuarterTurn) -> Result<RgbaBuffer, EditError> {
    rotate_with_cancel(source, turn, &CancelToken::new())
}

pub fn rotate_with_cancel(
    source: &RgbaBuffer,
    turn: QuarterTurn,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    let ImageSize { width, height } = source.size();
    let size = match turn {
        QuarterTurn::Cw180 => source.size(),
        _ => ImageSize {
            width: height,
            height: width,
        },
    };
    remap(source, size, cancel, |x, y| match turn {
        QuarterTurn::Cw90 => (y, height - 1 - x),
        QuarterTurn::Ccw90 => (width - 1 - y, x),
        QuarterTurn::Cw180 => (width - 1 - x, height - 1 - y),
    })
}

pub fn flip(source: &RgbaBuffer, axis: FlipAxis) -> Result<RgbaBuffer, EditError> {
    flip_with_cancel(source, axis, &CancelToken::new())
}

pub fn flip_with_cancel(
    source: &RgbaBuffer,
    axis: FlipAxis,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    remap(source, source.size(), cancel, |x, y| match axis {
        FlipAxis::Horizontal => (source.width() - 1 - x, y),
        FlipAxis::Vertical => (x, source.height() - 1 - y),
    })
}

// 旋转和翻转只改变像素顺序，输出字节数与原图相同。
fn remap(
    source: &RgbaBuffer,
    size: ImageSize,
    cancel: &CancelToken,
    source_point: impl Fn(u32, u32) -> (u32, u32),
) -> Result<RgbaBuffer, EditError> {
    check_cancelled(cancel)?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(source.byte_size())
        .map_err(|_| EditError::AllocationFailed)?;
    let input = source.as_bytes().as_chunks::<4>().0;
    for y in 0..size.height {
        for x in 0..size.width {
            if x % 4096 == 0 {
                check_cancelled(cancel)?;
            }
            let (sx, sy) = source_point(x, y);
            pixels.extend_from_slice(&input[sy as usize * source.width() as usize + sx as usize]);
        }
    }
    check_cancelled(cancel)?;
    Ok(RgbaBuffer::new(size, pixels)?)
}
