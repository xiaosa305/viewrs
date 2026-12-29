use jxl_oxide::{AllocTracker, JxlImage};
use std::{borrow::Cow, io::Read};
use viewrs_core::{ImageSize, RgbaBuffer};

use crate::{
    CancelToken, DecodeError, DecodeLimits, DecodedImage, ExifOrientation, ImageFormat,
    avif::{next_box, tiff_data},
    cancel::check_cancelled,
    decode::unpremultiply,
};

pub(crate) fn decode(
    bytes: &[u8],
    limits: &DecodeLimits,
    options: crate::DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    check_cancelled(cancel)?;
    let budget = limits.max_alloc_bytes.min(isize::MAX as u64) as usize;
    let (data, raw_exif) = unpack(bytes, budget, cancel)?;
    // 只向解码器传裸码流，杜绝嵌套容器重新启用无界辅助块解压。
    if !data.starts_with(&[0xff, 0x0a]) {
        return Err(invalid());
    }
    let image = JxlImage::builder()
        .alloc_tracker(AllocTracker::with_limit(budget))
        .read(data.as_ref())
        .map_err(jxl_error)?;
    check_cancelled(cancel)?;
    if !image.is_loading_done() {
        return Err(invalid());
    }
    let header = image.image_header();
    let size = ImageSize {
        width: image.width(),
        height: image.height(),
    };
    let pixels = u64::from(size.width) * u64::from(size.height);
    if header.size.width > limits.max_width
        || header.size.height > limits.max_height
        || size.width > limits.max_width
        || size.height > limits.max_height
        || pixels > budget as u64 / 4
    {
        return Err(DecodeError::LimitExceeded);
    }
    if image.pixel_format().has_black() {
        return Err(DecodeError::UnsupportedFormat);
    }
    let associated = header
        .metadata
        .ec_info
        .iter()
        .find_map(|ec| ec.alpha_associated())
        .unwrap_or(false);
    let render = image.render_frame(0).map_err(jxl_error)?;
    check_cancelled(cancel)?;
    // stream() 已应用码流的方向，EXIF 只作元数据保留。
    let orientation =
        ExifOrientation::from_exif_value(render.orientation() as u16).ok_or_else(invalid)?;
    let mut stream = render.stream();
    let channels = stream.channels() as usize;
    if !(1..=4).contains(&channels)
        || stream.width() != size.width
        || stream.height() != size.height
        || pixels == 0
    {
        return Err(invalid());
    }
    let mut rgba = vec![0; pixels as usize * 4];
    for row in rgba.chunks_exact_mut(size.width as usize * 4) {
        check_cancelled(cancel)?;
        let len = size.width as usize * channels;
        if stream.write_to_buffer(&mut row[..len]) != len {
            return Err(invalid());
        }
        if channels != 4 {
            for x in (0..size.width as usize).rev() {
                let offset = x * channels;
                let r = row[offset];
                let pixel = match channels {
                    1 => [r, r, r, 255],
                    2 => [r, r, r, row[offset + 1]],
                    _ => [r, row[offset + 1], row[offset + 2], 255],
                };
                row[x * 4..x * 4 + 4].copy_from_slice(&pixel);
            }
        }
    }
    if associated {
        unpremultiply(&mut rgba, cancel)?;
    }
    check_cancelled(cancel)?;
    let mut buffer = RgbaBuffer::new(size, rgba).map_err(|_| DecodeError::InvalidDimensions)?;
    let profile = options.icc_enabled.then(|| image.rendered_icc());
    let transform =
        crate::icc::ProfileTransform::new(profile.as_deref(), channels <= 2, options, limits);
    Ok(DecodedImage {
        icc_status: transform.apply(&mut buffer, cancel)?,
        buffer,
        format: ImageFormat::Jxl,
        orientation,
        raw_exif,
    })
}

fn invalid() -> DecodeError {
    DecodeError::DecodeFailed("invalid JPEG XL data".into())
}

fn jxl_error(error: Box<dyn std::error::Error + Send + Sync>) -> DecodeError {
    let message = error.to_string();
    if message.contains("failed to allocate") {
        DecodeError::LimitExceeded
    } else {
        DecodeError::DecodeFailed(message)
    }
}

type Payload<'a> = (Cow<'a, [u8]>, Option<Vec<u8>>);

fn unpack<'a>(
    bytes: &'a [u8],
    budget: usize,
    cancel: &CancelToken,
) -> Result<Payload<'a>, DecodeError> {
    if bytes.starts_with(&[0xff, 0x0a]) {
        return Ok((Cow::Borrowed(bytes), None));
    }
    let mut boxes = bytes
        .strip_prefix(b"\0\0\0\x0cJXL \r\n\x87\n")
        .ok_or_else(invalid)?;
    let mut data = None;
    let mut fragments = Vec::new();
    let mut index = 0;
    let mut exif = None;
    while !boxes.is_empty() {
        check_cancelled(cancel)?;
        let (kind, payload) = next_box(&mut boxes).ok_or_else(invalid)?;
        match &kind {
            b"jxlc" if data.is_none() && index == 0 => data = Some(Cow::Borrowed(payload)),
            b"jxlp" if data.is_none() => {
                let (seq, part) = payload.split_first_chunk::<4>().ok_or_else(invalid)?;
                let seq = u32::from_be_bytes(*seq);
                if seq & 0x7fff_ffff != index {
                    return Err(invalid());
                }
                if index == 0 {
                    fragments
                        .try_reserve_exact(bytes.len())
                        .map_err(|_| DecodeError::LimitExceeded)?;
                }
                index += 1;
                fragments.extend_from_slice(part);
                if seq >> 31 == 1 {
                    data = Some(Cow::Owned(std::mem::take(&mut fragments)));
                }
            }
            b"jxlp" | b"jxlc" => return Err(invalid()),
            b"Exif" if exif.is_none() => exif = tiff_data(payload).map(<[u8]>::to_vec),
            b"brob" if exif.is_none() && payload.starts_with(b"Exif") => {
                exif = read_exif(&payload[4..], budget, cancel)?;
            }
            _ => {}
        }
    }
    Ok((data.ok_or_else(invalid)?, exif))
}

fn read_exif(
    bytes: &[u8],
    budget: usize,
    cancel: &CancelToken,
) -> Result<Option<Vec<u8>>, DecodeError> {
    let mut decoder = brotli_decompressor::Decompressor::new(bytes, 4096);
    let mut buffer = [0u8; 8192];
    let mut output = Vec::new();
    loop {
        check_cancelled(cancel)?;
        let Ok(count) = decoder.read(&mut buffer) else {
            return Ok(None);
        };
        if count == 0 {
            break;
        }
        if count > budget - output.len() {
            return Err(DecodeError::LimitExceeded);
        }
        if output.len() + count > output.capacity() {
            let capacity = (output.len() + count)
                .max(output.capacity().saturating_mul(2))
                .min(budget);
            output
                .try_reserve_exact(capacity - output.len())
                .map_err(|_| DecodeError::LimitExceeded)?;
        }
        output.extend_from_slice(&buffer[..count]);
    }
    let Some(tiff) = tiff_data(&output) else {
        return Ok(None);
    };
    output.drain(..output.len() - tiff.len());
    // 去掉偏移填充后释放多余容量，使缓存保留的字节数与 TIFF 长度一致。
    Ok(Some(output.into_boxed_slice().into_vec()))
}

#[cfg(test)]
pub(crate) const SAMPLE: &[u8] = &[
    255, 10, 8, 16, 16, 9, 8, 0, 1, 0, 44, 0, 75, 24, 139, 21, 194, 73, 65, 78, 127, 0, 0,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_bytes;
    #[test]
    fn decodes_red_codestream_and_enforces_limits() {
        let cancel = CancelToken::new();
        let mut limits = DecodeLimits::default();
        let image = decode_bytes(SAMPLE, None, &limits, &cancel).unwrap();
        assert_eq!(image.format(), ImageFormat::Jxl);
        assert_eq!((image.width(), image.height()), (2, 2));
        assert_eq!(image.rgba8(), [255, 0, 0, 255].repeat(4));
        assert!(matches!(
            decode_bytes(&SAMPLE[..4], None, &limits, &cancel),
            Err(DecodeError::DecodeFailed(_))
        ));
        limits.max_alloc_bytes = SAMPLE.len() as u64;
        assert!(matches!(
            decode_bytes(SAMPLE, None, &limits, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
        limits.max_alloc_bytes = DecodeLimits::default().max_alloc_bytes;
        limits.max_width = 1;
        assert!(matches!(
            decode_bytes(SAMPLE, None, &limits, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
    }

    const HEADER: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl ";
    #[test]
    fn discards_large_padding_before_tiff() {
        // 4 字节偏移 + 64 KiB 填充 + 14 字节 TIFF。
        let compressed = &[
            91, 17, 0, 129, 255, 72, 140, 99, 17, 135, 102, 226, 164, 4, 8, 72, 42, 4, 149, 178,
            225, 179, 64, 224, 238, 61, 128, 240, 1,
        ];
        let tiff = read_exif(compressed, 65536 + 18, &CancelToken::new())
            .unwrap()
            .unwrap();
        assert_eq!(tiff, b"II*\0\x08\0\0\0\0\0\0\0\0\0");
        assert_eq!(tiff.capacity(), tiff.len());
    }

    #[test]
    fn reads_split_codestream_and_compressed_exif() {
        let bytes = [
            HEADER,
            b"\0\0\0\x10jxlp\0\0\0\0",
            &SAMPLE[..4],
            b"\0\0\0\x1bbrobExif",
            &[27, 17, 0, 248, 167, 1, 146, 84, 16, 134, 65, 129, 0, 80, 55],
            b"\0\0\0\0jxlp\x80\0\0\x01",
            &SAMPLE[4..],
        ]
        .concat();
        let image =
            decode_bytes(&bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap();
        assert_eq!(image.rgba8(), [255, 0, 0, 255].repeat(4));
        assert_eq!(image.raw_exif().unwrap(), b"II*\0\x08\0\0\0\0\0\0\0\0\0");
    }
    #[test]
    fn limits_decompressed_exif_and_skips_reconstruction_data() {
        let compressed = &[27, 255, 3, 248, 39, 0, 162, 177, 64, 32, 55];
        let bytes = [
            HEADER,
            b"\0\0\0\x17brobExif",
            compressed,
            b"\0\0\0\0jxlc",
            SAMPLE,
        ]
        .concat();
        let limits = DecodeLimits {
            max_alloc_bytes: 512,
            ..DecodeLimits::default()
        };
        let cancel = CancelToken::new();
        assert!(matches!(
            decode_bytes(&bytes, None, &limits, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
        let bytes = [
            HEADER,
            b"\0\0\0\x17brobjbrd",
            compressed,
            b"\0\0\0\0jxlc",
            SAMPLE,
        ]
        .concat();
        assert_eq!(unpack(&bytes, 512, &cancel).unwrap().0.as_ref(), SAMPLE);
        let image = decode_bytes(&bytes, None, &DecodeLimits::default(), &cancel).unwrap();
        assert_eq!(image.rgba8(), [255, 0, 0, 255].repeat(4));
    }
}
