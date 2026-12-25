use std::fmt;

use crate::ImageSize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PixelError {
    InvalidDimensions,
    SizeOverflow,
    LengthMismatch,
    AllocationFailed,
    EmptyRegion,
}

impl fmt::Display for PixelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidDimensions => "image dimensions must be nonzero",
            Self::SizeOverflow => "RGBA8 buffer size exceeds addressable capacity",
            Self::LengthMismatch => "RGBA8 byte count does not match image dimensions",
            Self::AllocationFailed => "could not allocate RGBA8 buffer",
            Self::EmptyRegion => "pixel region is empty or outside the image",
        })
    }
}

impl std::error::Error for PixelError {}

/// 左上角包含、右下角不包含的原图像素区域，允许延伸至图像之外。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    pub fn validate(self) -> Result<(), PixelError> {
        if self.width == 0 || self.height == 0 {
            return Err(PixelError::EmptyRegion);
        }
        Ok(())
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = (u64::from(self.x) + u64::from(self.width))
            .min(u64::from(other.x) + u64::from(other.width));
        let bottom = (u64::from(self.y) + u64::from(self.height))
            .min(u64::from(other.y) + u64::from(other.height));
        if right <= u64::from(x) || bottom <= u64::from(y) {
            return None;
        }
        // 交集的宽高不会超过任一输入的宽高。
        Some(Self {
            x,
            y,
            width: (right - u64::from(x)) as u32,
            height: (bottom - u64::from(y)) as u32,
        })
    }

    pub fn clip_to(self, size: ImageSize) -> Option<Self> {
        self.intersection(Self {
            x: 0,
            y: 0,
            width: size.width,
            height: size.height,
        })
    }
}

/// 自上而下按行紧密排列的直通（未预乘）RGBA8 像素。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RgbaBuffer {
    size: ImageSize,
    pixels: Vec<u8>,
}

fn byte_len(size: ImageSize) -> Result<usize, PixelError> {
    if size.width == 0 || size.height == 0 {
        return Err(PixelError::InvalidDimensions);
    }
    (size.width as usize)
        .checked_mul(size.height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or(PixelError::SizeOverflow)
}

impl RgbaBuffer {
    pub fn new(size: ImageSize, pixels: Vec<u8>) -> Result<Self, PixelError> {
        if byte_len(size)? != pixels.len() {
            return Err(PixelError::LengthMismatch);
        }
        Ok(Self { size, pixels })
    }

    pub fn new_filled(size: ImageSize, color: [u8; 4]) -> Result<Self, PixelError> {
        let count = byte_len(size)? / 4;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(count)
            .map_err(|_| PixelError::AllocationFailed)?;
        pixels.resize(count, color);
        Ok(Self {
            size,
            pixels: pixels.into_flattened(),
        })
    }

    pub fn size(&self) -> ImageSize {
        self.size
    }

    pub fn width(&self) -> u32 {
        self.size.width
    }

    pub fn height(&self) -> u32 {
        self.size.height
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.pixels
    }

    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    pub fn byte_size(&self) -> usize {
        self.pixels.len()
    }

    pub fn into_raw(self) -> Vec<u8> {
        self.pixels
    }

    /// 仅提取图像内的交集，无交集时返回 EmptyRegion。
    pub fn extract_region(&self, rect: PixelRect) -> Result<Self, PixelError> {
        let rect = rect.clip_to(self.size).ok_or(PixelError::EmptyRegion)?;
        let size = ImageSize {
            width: rect.width,
            height: rect.height,
        };
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(byte_len(size)?)
            .map_err(|_| PixelError::AllocationFailed)?;
        let stride = self.width() as usize * 4;
        let row_bytes = rect.width as usize * 4;
        for y in rect.y..rect.y + rect.height {
            let start = y as usize * stride + rect.x as usize * 4;
            pixels.extend_from_slice(&self.pixels[start..start + row_bytes]);
        }
        Ok(Self { size, pixels })
    }

    /// 逐字节覆盖目标区域，不做混色。裁掉越界部分，无交集时不写入。
    pub fn blit_region(&mut self, x: u32, y: u32, src: &Self) -> Result<(), PixelError> {
        let rect = PixelRect {
            x,
            y,
            width: src.width(),
            height: src.height(),
        }
        .clip_to(self.size)
        .ok_or(PixelError::EmptyRegion)?;

        let stride = self.width() as usize * 4;
        let src_stride = src.width() as usize * 4;
        let row_bytes = rect.width as usize * 4;
        for row in 0..rect.height as usize {
            let start = (y as usize + row) * stride + x as usize * 4;
            let from = row * src_stride;
            self.pixels[start..start + row_bytes]
                .copy_from_slice(&src.pixels[from..from + row_bytes]);
        }
        Ok(())
    }
}
