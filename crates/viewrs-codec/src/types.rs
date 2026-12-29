use std::{fmt, io, path::PathBuf};

use image::{ImageFormat as Format, metadata::Orientation};
use viewrs_core::{ImageSize, RgbaBuffer};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Bmp,
    Tiff,
    Ico,
    Tga,
    Pnm,
    Qoi,
    Gif,
    WebP,
    Svg,
    Avif,
    Jxl,
    Heic,
    Raw,
}

impl ImageFormat {
    pub fn from_extension(extension: &str) -> Option<Self> {
        if viewrs_core::is_heic_extension(extension) {
            return Some(Self::Heic);
        }
        if viewrs_core::is_raw_extension(extension) {
            return Some(Self::Raw);
        }
        if !viewrs_core::is_supported_image_extension(extension) {
            return None;
        }
        if extension.eq_ignore_ascii_case("svg") {
            return Some(Self::Svg);
        }
        if extension.eq_ignore_ascii_case("jxl") {
            return Some(Self::Jxl);
        }
        Self::from_format(Format::from_extension(extension)?)
    }

    pub(crate) fn from_format(format: Format) -> Option<Self> {
        Some(match format {
            Format::Jpeg => Self::Jpeg,
            Format::Png => Self::Png,
            Format::Bmp => Self::Bmp,
            Format::Tiff => Self::Tiff,
            Format::Ico => Self::Ico,
            Format::Tga => Self::Tga,
            Format::Pnm => Self::Pnm,
            Format::Qoi => Self::Qoi,
            Format::Gif => Self::Gif,
            Format::WebP => Self::WebP,
            Format::Avif => Self::Avif,
            _ => return None,
        })
    }

    pub(crate) fn format(self) -> Option<Format> {
        Some(match self {
            Self::Jpeg => Format::Jpeg,
            Self::Png => Format::Png,
            Self::Bmp => Format::Bmp,
            Self::Tiff => Format::Tiff,
            Self::Ico => Format::Ico,
            Self::Tga => Format::Tga,
            Self::Pnm => Format::Pnm,
            Self::Qoi => Format::Qoi,
            Self::Gif => Format::Gif,
            Self::WebP => Format::WebP,
            Self::Avif | Self::Svg | Self::Jxl | Self::Heic | Self::Raw => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExifOrientation {
    Normal,
    FlipHorizontal,
    Rotate180,
    FlipVertical,
    Rotate90FlipH,
    Rotate90,
    Rotate270FlipH,
    Rotate270,
}

impl ExifOrientation {
    pub fn from_exif_value(value: u16) -> Option<Self> {
        Orientation::from_exif(value.try_into().ok()?).map(Self::from)
    }

    pub fn to_exif_value(self) -> u16 {
        Orientation::from(self).to_exif().into()
    }
}

impl From<Orientation> for ExifOrientation {
    fn from(value: Orientation) -> Self {
        match value {
            Orientation::NoTransforms => Self::Normal,
            Orientation::FlipHorizontal => Self::FlipHorizontal,
            Orientation::Rotate180 => Self::Rotate180,
            Orientation::FlipVertical => Self::FlipVertical,
            Orientation::Rotate90FlipH => Self::Rotate90FlipH,
            Orientation::Rotate90 => Self::Rotate90,
            Orientation::Rotate270FlipH => Self::Rotate270FlipH,
            Orientation::Rotate270 => Self::Rotate270,
        }
    }
}

impl From<ExifOrientation> for Orientation {
    fn from(value: ExifOrientation) -> Self {
        match value {
            ExifOrientation::Normal => Self::NoTransforms,
            ExifOrientation::FlipHorizontal => Self::FlipHorizontal,
            ExifOrientation::Rotate180 => Self::Rotate180,
            ExifOrientation::FlipVertical => Self::FlipVertical,
            ExifOrientation::Rotate90FlipH => Self::Rotate90FlipH,
            ExifOrientation::Rotate90 => Self::Rotate90,
            ExifOrientation::Rotate270FlipH => Self::Rotate270FlipH,
            ExifOrientation::Rotate270 => Self::Rotate270,
        }
    }
}

/// 原始方向保留在 orientation 中，尺寸和紧密排列的 RGBA8 像素均已修正。
#[derive(Debug)]
pub struct DecodedImage {
    pub(crate) icc_status: crate::ColorProfileStatus,
    pub(crate) buffer: RgbaBuffer,
    pub(crate) format: ImageFormat,
    pub(crate) orientation: ExifOrientation,
    pub(crate) raw_exif: Option<Vec<u8>>,
}

impl DecodedImage {
    pub fn icc_status(&self) -> crate::ColorProfileStatus {
        self.icc_status
    }
    pub fn size(&self) -> ImageSize {
        self.buffer.size()
    }
    pub fn width(&self) -> u32 {
        self.buffer.width()
    }
    pub fn height(&self) -> u32 {
        self.buffer.height()
    }
    pub fn rgba8(&self) -> &[u8] {
        self.buffer.as_bytes()
    }
    pub fn as_rgba_buffer(&self) -> &RgbaBuffer {
        &self.buffer
    }
    pub fn into_rgba_buffer(self) -> RgbaBuffer {
        self.buffer
    }
    pub fn format(&self) -> ImageFormat {
        self.format
    }
    pub fn orientation(&self) -> ExifOrientation {
        self.orientation
    }
    pub fn raw_exif(&self) -> Option<&[u8]> {
        self.raw_exif.as_deref()
    }
    pub fn byte_size(&self) -> usize {
        self.buffer.byte_size()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct DecodeOptions {
    pub icc_enabled: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self { icc_enabled: true }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DecodeLimits {
    pub max_width: u32,
    pub max_height: u32,
    /// 分别限制输入、解码像素和 RGBA8 字节数，不代表进程峰值。
    pub max_alloc_bytes: u64,
    pub max_animation_frames: usize,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_width: 32_768,
            max_height: 32_768,
            max_alloc_bytes: 512 * 1024 * 1024,
            max_animation_frames: 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct DecodeRequestId(pub(crate) u64);

#[derive(Debug)]
pub enum DecodeError {
    Cancelled,
    Io {
        path: Option<PathBuf>,
        source: io::Error,
    },
    UnsupportedFormat,
    FeatureDisabled(ImageFormat),
    InvalidDimensions,
    LimitExceeded,
    DecodeFailed(String),
    PoolShutDown,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("decode cancelled"),
            Self::Io {
                path: Some(path),
                source,
            } => write!(f, "{}: {source}", path.display()),
            Self::Io { path: None, source } => source.fmt(f),
            Self::FeatureDisabled(format) => write!(f, "decoder disabled for {format:?}"),
            Self::UnsupportedFormat => f.write_str("unsupported image format"),
            Self::InvalidDimensions => f.write_str("invalid image dimensions"),
            Self::LimitExceeded => f.write_str("image exceeds decode limits"),
            Self::DecodeFailed(reason) => write!(f, "decode failed: {reason}"),
            Self::PoolShutDown => f.write_str("decode pool shut down"),
        }
    }
}

impl std::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
