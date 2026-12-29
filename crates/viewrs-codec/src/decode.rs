use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, Limits, metadata::Orientation};
use viewrs_core::{ImageSize, RgbaBuffer};

use crate::{
    CancelToken, DecodeError, DecodeLimits, DecodeOptions, DecodedImage, ImageFormat,
    cancel::check_cancelled,
};

pub fn decode_path(
    path: &Path,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    decode_path_with_options(path, limits, DecodeOptions::default(), cancel)
}

pub fn decode_path_with_options(
    path: &Path,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    let (bytes, hint) = read_input(path, limits, cancel)?;
    decode_bytes_with_options(&bytes, hint, limits, options, cancel)
}

pub(crate) fn read_input(
    path: &Path,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<(Vec<u8>, Option<ImageFormat>), DecodeError> {
    check_cancelled(cancel)?;
    let io_error = |source| DecodeError::Io {
        path: Some(path.to_owned()),
        source,
    };
    let mut bytes = Vec::new();
    // 多读一个字节区分刚好达到上限和输入超限，避免依赖可能变化的文件长度。
    File::open(path)
        .map_err(io_error)?
        .take(limits.max_alloc_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    check_cancelled(cancel)?;
    let hint = path
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(ImageFormat::from_extension);
    Ok((bytes, hint))
}

pub fn decode_bytes(
    bytes: &[u8],
    hint_format: Option<ImageFormat>,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    decode_bytes_with_options(bytes, hint_format, limits, DecodeOptions::default(), cancel)
}

pub fn decode_bytes_with_options(
    bytes: &[u8],
    hint_format: Option<ImageFormat>,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    let format = detect_format(bytes, hint_format, limits, cancel)?;
    let native = match format {
        ImageFormat::Heic => {
            #[cfg(feature = "heic")]
            return guarded_decode(|| crate::heic::decode(bytes, limits, options, cancel));
            #[cfg(not(feature = "heic"))]
            return Err(DecodeError::FeatureDisabled(format));
        }
        ImageFormat::Raw => {
            #[cfg(feature = "raw")]
            return guarded_decode(|| crate::raw::decode(bytes, limits, cancel));
            #[cfg(not(feature = "raw"))]
            return Err(DecodeError::FeatureDisabled(format));
        }
        ImageFormat::Avif => {
            return guarded_decode(|| crate::avif::decode(bytes, limits, options, cancel));
        }
        ImageFormat::Jxl => {
            return guarded_decode(|| crate::jxl::decode(bytes, limits, options, cancel));
        }
        ImageFormat::Svg => return crate::svg::decode(bytes, limits, cancel),
        _ => format.format().ok_or(DecodeError::UnsupportedFormat)?,
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), native);
    reader.limits(image_limits(limits));
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    check_cancelled(cancel)?;

    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(DecodeError::InvalidDimensions);
    }
    let pixels = u64::from(width) * u64::from(height);
    let bytes_per_pixel = u64::from(decoder.color_type().bytes_per_pixel()).max(4);
    let budget = limits.max_alloc_bytes.min(isize::MAX as u64);
    if pixels > budget / bytes_per_pixel {
        return Err(DecodeError::LimitExceeded);
    }
    // 与方向读取保持一致，元数据不可读时仍尝试解码像素。
    let transform = crate::icc::ProfileTransform::read(&mut decoder, options, limits);
    check_cancelled(cancel)?;
    let raw_exif = decoder.exif_metadata().unwrap_or(None);
    check_cancelled(cancel)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    check_orientation(width, height, orientation, limits)?;
    check_cancelled(cancel)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    check_cancelled(cancel)?;
    image.apply_orientation(orientation);
    check_cancelled(cancel)?;
    let rgba = image.into_rgba8();
    check_cancelled(cancel)?;
    let size = ImageSize {
        width: rgba.width(),
        height: rgba.height(),
    };
    if u64::from(size.width) * u64::from(size.height) != pixels {
        return Err(DecodeError::InvalidDimensions);
    }
    let mut buffer =
        RgbaBuffer::new(size, rgba.into_raw()).map_err(|_| DecodeError::InvalidDimensions)?;
    Ok(DecodedImage {
        icc_status: transform.apply(&mut buffer, cancel)?,
        buffer,
        format,
        orientation: orientation.into(),
        raw_exif,
    })
}

pub(crate) fn detect_format(
    bytes: &[u8],
    hint_format: Option<ImageFormat>,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<ImageFormat, DecodeError> {
    check_cancelled(cancel)?;
    if bytes.len() as u64 > limits.max_alloc_bytes {
        return Err(DecodeError::LimitExceeded);
    }
    if let Some(format) = heif_brand(bytes) {
        return Ok(format);
    }
    if bytes.starts_with(b"\xff\x0a") || bytes.starts_with(b"\0\0\0\x0cJXL ") {
        return Ok(ImageFormat::Jxl);
    }
    let xml = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start();
    if xml.starts_with(b"<svg")
        || (xml.starts_with(b"<?xml") && xml.windows(4).any(|part| part == b"<svg"))
    {
        return Ok(ImageFormat::Svg);
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|source| DecodeError::Io { path: None, source })?;
    match reader.format() {
        // A TIFF header also identifies many camera RAW containers.
        Some(image::ImageFormat::Tiff) if hint_format == Some(ImageFormat::Raw) => {
            Some(ImageFormat::Raw)
        }
        Some(guessed) => ImageFormat::from_format(guessed),
        None => hint_format,
    }
    .ok_or(DecodeError::UnsupportedFormat)
}

fn heif_brand(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.get(4..8)? != b"ftyp" {
        return None;
    }
    let length = u32::from_be_bytes(bytes[..4].try_into().ok()?) as usize;
    let major = bytes.get(8..12)?;
    if major == b"crx " {
        return None;
    }
    let compatible = bytes.get(16..length).unwrap_or_default();
    let mut heic = false;
    for brand in
        std::iter::once(major).chain(compatible.as_chunks::<4>().0.iter().map(|b| b.as_slice()))
    {
        match brand {
            b"avif" | b"avis" => return Some(ImageFormat::Avif),
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs"
            | b"mif1" | b"msf1" => heic = true,
            _ => {}
        }
    }
    heic.then_some(ImageFormat::Heic)
}

pub(crate) fn image_limits(limits: &DecodeLimits) -> Limits {
    let mut bounds = Limits::default();
    bounds.max_image_width = Some(limits.max_width);
    bounds.max_image_height = Some(limits.max_height);
    bounds.max_alloc = Some(limits.max_alloc_bytes);
    bounds
}

pub(crate) fn check_orientation(
    width: u32,
    height: u32,
    orientation: Orientation,
    limits: &DecodeLimits,
) -> Result<(), DecodeError> {
    if matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    ) && (width > limits.max_height || height > limits.max_width)
    {
        return Err(DecodeError::LimitExceeded);
    }
    Ok(())
}

pub(crate) fn decode_error(error: ImageError) -> DecodeError {
    match error {
        ImageError::Limits(_) => DecodeError::LimitExceeded,
        _ => DecodeError::DecodeFailed(error.to_string()),
    }
}

// Isolate third-party parser/render panics from worker threads on malformed data.
pub(crate) fn guarded_decode<T>(
    decode: impl FnOnce() -> Result<T, DecodeError> + std::panic::UnwindSafe,
) -> Result<T, DecodeError> {
    std::panic::catch_unwind(decode)
        .map_err(|_| DecodeError::DecodeFailed("decoder rejected malformed data".into()))?
}

pub(crate) fn unpremultiply(rgba: &mut [u8], cancel: &CancelToken) -> Result<(), DecodeError> {
    for chunk in rgba.chunks_mut(64 * 1024) {
        check_cancelled(cancel)?;
        for pixel in chunk.as_chunks_mut::<4>().0 {
            match pixel[3] {
                0 => pixel.fill(0),
                255 => {}
                alpha => {
                    let a = u16::from(alpha);
                    for channel in &mut pixel[..3] {
                        *channel = ((u16::from(*channel) * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
        }
    }
    check_cancelled(cancel)
}
