use avif_rust::{
    DecoderError, NativeDecodeLimits, NativePropertyRecord, decode_frame_bytes_strict_with_limits,
};
use image::{DynamicImage, RgbaImage, metadata::Orientation};
use viewrs_core::{ImageSize, RgbaBuffer};

use crate::{
    CancelToken, DecodeError, DecodeLimits, DecodedImage, ImageFormat, cancel::check_cancelled,
    decode::check_orientation,
};

pub(crate) fn decode(
    bytes: &[u8],
    limits: &DecodeLimits,
    options: crate::DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    check_cancelled(cancel)?;
    if bytes.get(4..12) == Some(b"ftypavis") {
        return Err(DecodeError::DecodeFailed(
            "AVIS sequences are unsupported".into(),
        ));
    }
    let budget = limits.max_alloc_bytes.min(isize::MAX as u64) as usize;
    // 限制容器项、属性数，仅读取一张静态图。
    let bounds = NativeDecodeLimits::new(
        budget,
        limits.max_width as usize,
        limits.max_height as usize,
        budget / 4,
        budget,
        budget,
        budget,
        4096,
        4096,
        1,
        1,
        1,
    )
    .with_max_live_allocation_bytes(budget)
    .map_err(|_| DecodeError::LimitExceeded)?;
    let decoded = decode_frame_bytes_strict_with_limits(bytes, &bounds).map_err(avif_error)?;
    check_cancelled(cancel)?;
    let (mut frame, info) = decoded.into_parts();
    let width = u32::try_from(frame.width).map_err(|_| DecodeError::LimitExceeded)?;
    let height = u32::try_from(frame.height).map_err(|_| DecodeError::LimitExceeded)?;
    // to_rgba8 applies an embedded profile itself unless it is detached first.
    let color = frame.color_information.take();
    let profile = info
        .color_information()
        .icc_profile
        .as_deref()
        .or_else(|| color.as_ref().and_then(|info| info.icc_profile()));
    let gray = frame.color_config.monochrome;
    if width > limits.max_width
        || height > limits.max_height
        || frame
            .width
            .checked_mul(frame.height)
            .is_none_or(|pixels| pixels > budget / 4)
    {
        return Err(DecodeError::LimitExceeded);
    }
    let exif = exif_item(bytes).and_then(tiff_data);
    let orientation = orientation(info.ordered_primary_properties())
        .or_else(|| exif.and_then(Orientation::from_exif_chunk))
        .unwrap_or(Orientation::NoTransforms);
    check_orientation(width, height, orientation, limits)?;
    check_cancelled(cancel)?;
    let rgba = frame.to_rgba8().map_err(avif_error)?;
    drop(frame);

    check_cancelled(cancel)?;
    let pixels =
        RgbaImage::from_raw(width, height, rgba.rgba).ok_or(DecodeError::InvalidDimensions)?;
    let mut image = DynamicImage::ImageRgba8(pixels);
    image.apply_orientation(orientation);
    check_cancelled(cancel)?;
    let size = ImageSize {
        width: image.width(),
        height: image.height(),
    };
    let mut buffer = RgbaBuffer::new(size, image.into_rgba8().into_raw())
        .map_err(|_| DecodeError::InvalidDimensions)?;
    let transform = crate::icc::ProfileTransform::new(profile, gray, options, limits);
    Ok(DecodedImage {
        icc_status: transform.apply(&mut buffer, cancel)?,
        buffer,
        format: ImageFormat::Avif,
        orientation: orientation.into(),
        raw_exif: exif.map(<[u8]>::to_vec),
    })
}

fn avif_error(error: DecoderError) -> DecodeError {
    match error {
        DecoderError::InvalidParam(ref reason)
            if reason.contains("exceeds limit") || reason.contains("exceed limits") =>
        {
            DecodeError::LimitExceeded
        }
        _ => DecodeError::DecodeFailed(error.to_string()),
    }
}

// 按关联顺序合成 irot / imir 为先顺时针旋转、后水平翻转。容器方向优先于 EXIF。
fn orientation(properties: &[NativePropertyRecord]) -> Option<Orientation> {
    let mut turns = 0;
    let mut flip = false;
    let mut present = false;
    for property in properties {
        match property {
            NativePropertyRecord::Rotation(rotation) => {
                let angle = rotation.angle & 3;
                turns = (turns + if flip { angle } else { 4 - angle }) % 4;
            }
            NativePropertyRecord::Mirror(mirror) => {
                if mirror.axis == 0 {
                    turns = (turns + 2) % 4;
                }
                flip = !flip;
            }
            _ => continue,
        }
        present = true;
    }
    let codes = if flip { [2, 5, 4, 7] } else { [1, 6, 3, 8] };
    present
        .then(|| codes[turns as usize])
        .and_then(Orientation::from_exif)
}

// AVIF 和 JPEG XL 容器都使用 ISO BMFF 长度与类型字段。
pub(super) fn next_box<'a>(bytes: &mut &'a [u8]) -> Option<([u8; 4], &'a [u8])> {
    let mut rest = *bytes;
    let len = number(&mut rest, 4)?;
    let kind = rest.split_off(..4)?.try_into().ok()?;
    let size = match len {
        0 => bytes.len(),
        1 => number(&mut rest, 8)?,
        _ => len,
    };
    let payload = rest.get(..size.checked_sub(bytes.len() - rest.len())?)?;
    *bytes = bytes.get(size..)?;
    Some((kind, payload))
}

fn number(bytes: &mut &[u8], width: usize) -> Option<usize> {
    if width > 8 {
        return None;
    }
    let value = bytes.split_off(..width)?;
    value
        .iter()
        .try_fold(0usize, |n, &b| n.checked_mul(256)?.checked_add(b.into()))
}

fn child<'a>(mut bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    while let Some((name, payload)) = next_box(&mut bytes) {
        if &name == kind {
            return Some(payload);
        }
    }
    None
}

pub(super) fn tiff_data(mut bytes: &[u8]) -> Option<&[u8]> {
    let offset = number(&mut bytes, 4)?;
    let data = bytes.get(offset..)?;
    (data.starts_with(b"II*\0") || data.starts_with(b"MM\0*")).then_some(data)
}

// avif-rust 没有暴露 Exif 项内容。按 infe 的 ID 定位 iloc 中单段、本文件内的元数据。
fn exif_item(bytes: &[u8]) -> Option<&[u8]> {
    let meta = child(bytes, b"meta")?.get(4..)?;
    let iinf = child(meta, b"iinf")?;
    let mut entries = iinf.get(if *iinf.first()? == 0 { 6 } else { 8 }..)?;
    let id = loop {
        let (kind, entry) = next_box(&mut entries)?;
        if &kind != b"infe" {
            continue;
        }
        let width = match entry.first()? {
            2 => 2,
            3 => 4,
            _ => continue,
        };
        let mut item = entry.get(4..)?;
        let id = number(&mut item, width)?;
        if item.starts_with(b"\0\0Exif") {
            break id;
        }
    };
    let iloc = child(meta, b"iloc")?;
    let &[version, _, _, _, sizes, base, ..] = iloc else {
        return None;
    };
    if version > 2 {
        return None;
    }
    let mut items = iloc.get(6..)?;
    let id_size = if version == 2 { 4 } else { 2 };
    let count = number(&mut items, id_size)?;
    let index_size = if version == 0 {
        0
    } else {
        (base & 15) as usize
    };
    let offset_size = (sizes >> 4) as usize;
    let length_size = (sizes & 15) as usize;
    for _ in 0..count {
        let item_id = number(&mut items, id_size)?;
        let method = if version == 0 {
            0
        } else {
            number(&mut items, 2)?
        };
        let reference = number(&mut items, 2)?;
        let start = number(&mut items, (base >> 4) as usize)?;
        let extents = number(&mut items, 2)?;
        if item_id != id {
            items = items.get(extents * (index_size + offset_size + length_size)..)?;
            continue;
        }
        if reference != 0 || extents != 1 {
            return None;
        }
        let source = match method {
            0 => bytes,
            1 => child(meta, b"idat")?,
            _ => return None,
        };
        items = items.get(index_size..)?;
        let offset = start.checked_add(number(&mut items, offset_size)?)?;
        let len = number(&mut items, length_size)?;
        return source.get(offset..)?.get(..len);
    }
    None
}

#[cfg(test)]
pub(crate) const SAMPLE: &[u8] = &[
    0, 0, 0, 32, 102, 116, 121, 112, 97, 118, 105, 102, 0, 0, 0, 0, 97, 118, 105, 102, 109, 105,
    102, 49, 109, 105, 97, 102, 77, 65, 49, 65, 0, 0, 0, 235, 109, 101, 116, 97, 0, 0, 0, 0, 0, 0,
    0, 33, 104, 100, 108, 114, 0, 0, 0, 0, 0, 0, 0, 0, 112, 105, 99, 116, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 14, 112, 105, 116, 109, 0, 0, 0, 0, 0, 1, 0, 0, 0, 30, 105, 108, 111,
    99, 0, 0, 0, 0, 68, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 19, 0, 0, 0, 31, 0, 0, 0, 40, 105, 105,
    110, 102, 0, 0, 0, 0, 0, 1, 0, 0, 0, 26, 105, 110, 102, 101, 2, 0, 0, 0, 0, 1, 0, 0, 97, 118,
    48, 49, 67, 111, 108, 111, 114, 0, 0, 0, 0, 106, 105, 112, 114, 112, 0, 0, 0, 75, 105, 112, 99,
    111, 0, 0, 0, 20, 105, 115, 112, 101, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 16, 112,
    105, 120, 105, 0, 0, 0, 0, 3, 8, 8, 8, 0, 0, 0, 12, 97, 118, 49, 67, 129, 32, 0, 0, 0, 0, 0,
    19, 99, 111, 108, 114, 110, 99, 108, 120, 0, 1, 0, 13, 0, 6, 128, 0, 0, 0, 23, 105, 112, 109,
    97, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 4, 1, 2, 131, 4, 0, 0, 0, 39, 109, 100, 97, 116, 18, 0, 10,
    7, 56, 0, 54, 16, 16, 208, 105, 50, 18, 16, 0, 0, 0, 15, 250, 64, 69, 57, 177, 234, 76, 12, 52,
    167, 179, 101, 11,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_bytes;
    #[test]
    fn decodes_red_still_and_enforces_limits() {
        let cancel = CancelToken::default();
        let mut limits = DecodeLimits::default();
        let image = decode_bytes(SAMPLE, None, &limits, &cancel).unwrap();
        assert_eq!(image.format(), ImageFormat::Avif);
        assert_eq!((image.width(), image.height()), (2, 2));
        for rgba in image.rgba8().as_chunks::<4>().0 {
            assert!(
                rgba[0] >= 253 && rgba[1] <= 2 && rgba[2] <= 3 && rgba[3] == 255,
                "{rgba:?}"
            );
        }
        assert!(matches!(
            decode_bytes(&SAMPLE[..32], None, &limits, &cancel),
            Err(DecodeError::DecodeFailed(_))
        ));
        let mut sequence = SAMPLE.to_vec();
        sequence[8..12].copy_from_slice(b"avis");
        assert!(matches!(
            decode_bytes(&sequence, None, &limits, &cancel),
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
    #[test]
    fn reads_tiff_and_applies_container_rotation() {
        let bytes = &[
            0, 0, 0, 32, 102, 116, 121, 112, 97, 118, 105, 102, 0, 0, 0, 0, 97, 118, 105, 102, 109,
            105, 102, 49, 109, 105, 97, 102, 77, 65, 49, 66, 0, 0, 1, 54, 109, 101, 116, 97, 0, 0,
            0, 0, 0, 0, 0, 33, 104, 100, 108, 114, 0, 0, 0, 0, 0, 0, 0, 0, 112, 105, 99, 116, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 14, 112, 105, 116, 109, 0, 0, 0, 0, 0, 1, 0,
            0, 0, 44, 105, 108, 111, 99, 0, 0, 0, 0, 68, 0, 0, 2, 0, 1, 0, 0, 0, 1, 0, 0, 1, 138,
            0, 0, 0, 31, 0, 2, 0, 0, 0, 1, 0, 0, 1, 94, 0, 0, 0, 44, 0, 0, 0, 65, 105, 105, 110,
            102, 0, 0, 0, 0, 0, 2, 0, 0, 0, 26, 105, 110, 102, 101, 2, 0, 0, 0, 0, 1, 0, 0, 97,
            118, 48, 49, 67, 111, 108, 111, 114, 0, 0, 0, 0, 25, 105, 110, 102, 101, 2, 0, 0, 0, 0,
            2, 0, 0, 69, 120, 105, 102, 69, 120, 105, 102, 0, 0, 0, 0, 26, 105, 114, 101, 102, 0,
            0, 0, 0, 0, 0, 0, 14, 99, 100, 115, 99, 0, 2, 0, 1, 0, 1, 0, 0, 0, 116, 105, 112, 114,
            112, 0, 0, 0, 84, 105, 112, 99, 111, 0, 0, 0, 20, 105, 115, 112, 101, 0, 0, 0, 0, 0, 0,
            0, 3, 0, 0, 0, 2, 0, 0, 0, 16, 112, 105, 120, 105, 0, 0, 0, 0, 3, 8, 8, 8, 0, 0, 0, 12,
            97, 118, 49, 67, 129, 0, 12, 0, 0, 0, 0, 19, 99, 111, 108, 114, 110, 99, 108, 120, 0,
            1, 0, 13, 0, 6, 128, 0, 0, 0, 9, 105, 114, 111, 116, 3, 0, 0, 0, 24, 105, 112, 109, 97,
            0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 5, 1, 2, 131, 4, 133, 0, 0, 0, 83, 109, 100, 97, 116, 0,
            0, 0, 6, 69, 120, 105, 102, 0, 0, 77, 77, 0, 42, 0, 0, 0, 8, 0, 1, 1, 15, 0, 2, 0, 0,
            0, 7, 0, 0, 0, 26, 0, 0, 0, 0, 86, 105, 101, 119, 114, 115, 0, 0, 18, 0, 10, 8, 24, 4,
            43, 4, 4, 52, 26, 16, 50, 17, 16, 0, 0, 0, 7, 199, 83, 55, 215, 111, 96, 94, 89, 219,
            103, 50, 88,
        ];
        let image = decode_bytes(
            bytes,
            None,
            &DecodeLimits::default(),
            &CancelToken::default(),
        )
        .unwrap();
        assert_eq!((image.width(), image.height()), (2, 3));
        assert_eq!(image.orientation(), crate::ExifOrientation::Rotate90);
        let data = image.raw_exif().unwrap();
        assert!(data.starts_with(b"MM\0*"));
        assert!(data.windows(6).any(|w| w == b"Viewrs"));
    }
}
