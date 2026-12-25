mod exif;

use std::{
    fmt,
    io::{self, Cursor, Seek, SeekFrom, Write},
    path::PathBuf,
};

use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{
        bmp::BmpEncoder, jpeg::JpegEncoder, png::PngEncoder, qoi::QoiEncoder, tga::TgaEncoder,
        tiff::TiffEncoder, webp::WebPEncoder,
    },
};
use viewrs_core::{CancelToken, RgbaBuffer};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExportFormat {
    #[default]
    Png,
    Jpeg {
        quality: u8,
    },
    WebPLossless,
    Bmp,
    Tiff,
    Qoi,
    Tga,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExifPolicy {
    #[default]
    Strip,
    PreserveNormalized,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AlphaFlattenColor(pub [u8; 3]);

impl Default for AlphaFlattenColor {
    fn default() -> Self {
        Self([255; 3])
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub exif_policy: ExifPolicy,
    pub raw_exif: Option<Vec<u8>>,
    pub alpha_flatten: AlphaFlattenColor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExifWriteStatus {
    Stripped,
    PreservedNormalized,
    SkippedUnsupportedFormat,
    FallbackStrippedMalformed,
    FallbackStrippedTooLarge,
    NoSourceExif,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExportOutcome {
    pub bytes_written: usize,
    pub exif_preserved: bool,
    pub exif_status: ExifWriteStatus,
}

#[derive(Debug)]
pub struct EncodedExport {
    pub bytes: Vec<u8>,
    pub outcome: ExportOutcome,
}

#[derive(Debug)]
pub enum EncodeError {
    Cancelled,
    InvalidQuality,
    InvalidDimensions,
    AllocationFailed,
    EncodeFailed(image::ImageError),
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("export cancelled"),
            Self::InvalidQuality => f.write_str("JPEG quality must be in 1..=100"),
            Self::InvalidDimensions => f.write_str("dimensions exceed export format limits"),
            Self::AllocationFailed => f.write_str("could not allocate export buffer"),
            Self::EncodeFailed(source) => write!(f, "encoding failed: {source}"),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for EncodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::EncodeFailed(source) => Some(source),
            _ => None,
        }
    }
}

pub(crate) fn check_cancelled(cancel: &CancelToken) -> Result<(), EncodeError> {
    if cancel.is_cancelled() {
        Err(EncodeError::Cancelled)
    } else {
        Ok(())
    }
}

// TIFF 需要回填偏移量。限制单次写入量，使一次性提交大块数据的编码器也能响应取消。
struct Output<'a> {
    cursor: Cursor<Vec<u8>>,
    cancel: &'a CancelToken,
}

impl Write for Output<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.flush()?;
        let data = &data[..data.len().min(64 * 1024)];
        let end = usize::try_from(self.cursor.position())
            .ok()
            .and_then(|pos| pos.checked_add(data.len()))
            .ok_or(io::ErrorKind::OutOfMemory)?;
        let bytes = self.cursor.get_mut();
        bytes
            .try_reserve(end.saturating_sub(bytes.len()))
            .map_err(|_| io::ErrorKind::OutOfMemory)?;
        self.cursor.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        check_cancelled(self.cancel).map_err(io::Error::other)
    }
}

impl Seek for Output<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.flush()?;
        self.cursor.seek(pos)
    }
}

fn validate(image: &RgbaBuffer, format: ExportFormat) -> Result<(), EncodeError> {
    let (w, h) = (u64::from(image.width()), u64::from(image.height()));
    let longest = w.max(h);
    let valid = match format {
        ExportFormat::Jpeg { quality } if !(1..=100).contains(&quality) => {
            return Err(EncodeError::InvalidQuality);
        }
        ExportFormat::Jpeg { .. } | ExportFormat::Tga => longest <= u16::MAX as u64,
        ExportFormat::WebPLossless => longest <= 16384,
        ExportFormat::Bmp => {
            longest <= i32::MAX as u64 && (w * 3).next_multiple_of(4) * h + 54 <= u32::MAX as u64
        }
        ExportFormat::Tiff => image.byte_size() <= u32::MAX as usize,
        ExportFormat::Qoi => w * h <= 400_000_000,
        ExportFormat::Png => longest <= i32::MAX as u64,
    };
    if valid {
        Ok(())
    } else {
        Err(EncodeError::InvalidDimensions)
    }
}

fn flatten(
    image: &RgbaBuffer,
    background: [u8; 3],
    cancel: &CancelToken,
) -> Result<Vec<u8>, EncodeError> {
    let mut data = Vec::new();
    data.try_reserve_exact(image.byte_size() / 4 * 3)
        .map_err(|_| EncodeError::AllocationFailed)?;
    for chunk in image.as_bytes().as_chunks::<4>().0.chunks(4096) {
        check_cancelled(cancel)?;
        for pixel in chunk {
            let a = u16::from(pixel[3]);
            for c in 0..3 {
                data.push(
                    ((u16::from(pixel[c]) * a + u16::from(background[c]) * (255 - a) + 127) / 255)
                        as u8,
                );
            }
        }
    }
    Ok(data)
}

fn with_exif(
    mut encoder: impl ImageEncoder,
    exif: Option<Vec<u8>>,
    pixels: &[u8],
    width: u32,
    height: u32,
    color: ExtendedColorType,
) -> image::ImageResult<()> {
    if let Some(data) = exif {
        encoder
            .set_exif_metadata(data)
            .map_err(image::ImageError::Unsupported)?;
    }
    encoder.write_image(pixels, width, height, color)
}

pub fn encode_to_bytes(
    image: &RgbaBuffer,
    options: &ExportOptions,
    cancel: &CancelToken,
) -> Result<EncodedExport, EncodeError> {
    use ExtendedColorType::{Rgb8, Rgba8};
    check_cancelled(cancel)?;
    validate(image, options.format)?;
    let (exif_status, metadata) = exif::prepare(options, cancel)?;
    let (width, height) = (image.width(), image.height());
    let data = image.as_bytes();
    let mut output = Output {
        cursor: Cursor::new(Vec::new()),
        cancel,
    };
    check_cancelled(cancel)?;
    let result = match options.format {
        ExportFormat::Png => with_exif(
            PngEncoder::new(&mut output),
            metadata,
            data,
            width,
            height,
            Rgba8,
        ),
        ExportFormat::WebPLossless => with_exif(
            WebPEncoder::new_lossless(&mut output),
            metadata,
            data,
            width,
            height,
            Rgba8,
        ),
        ExportFormat::Jpeg { quality } => with_exif(
            JpegEncoder::new_with_quality(&mut output, quality),
            metadata,
            &flatten(image, options.alpha_flatten.0, cancel)?,
            width,
            height,
            Rgb8,
        ),
        ExportFormat::Bmp => BmpEncoder::new(&mut output).write_image(
            &flatten(image, options.alpha_flatten.0, cancel)?,
            width,
            height,
            Rgb8,
        ),
        ExportFormat::Tiff => TiffEncoder::new(&mut output).write_image(data, width, height, Rgba8),
        ExportFormat::Qoi => QoiEncoder::new(&mut output).write_image(data, width, height, Rgba8),
        ExportFormat::Tga => TgaEncoder::new(&mut output).write_image(data, width, height, Rgba8),
    };
    check_cancelled(cancel)?;
    result.map_err(EncodeError::EncodeFailed)?;
    let bytes = output.cursor.into_inner();
    let outcome = ExportOutcome {
        bytes_written: bytes.len(),
        exif_preserved: exif_status == ExifWriteStatus::PreservedNormalized,
        exif_status,
    };
    Ok(EncodedExport { bytes, outcome })
}
