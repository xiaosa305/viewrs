use crate::{
    CancelToken, ColorProfileStatus, DecodeError, DecodeLimits, DecodedImage, ExifOrientation,
    ImageFormat, cancel::check_cancelled, decode::check_orientation,
};
use rawler::{
    decoders::{RawDecodeParams, WellKnownIFD},
    imgop::{Rect, develop::RawDevelop},
    rawimage::RawPhotometricInterpretation,
    rawsource::RawSource,
    tags::TiffCommonTag,
};
use viewrs_core::{ImageSize, RgbaBuffer};

fn raw_error(error: rawler::RawlerError) -> DecodeError {
    DecodeError::DecodeFailed(error.to_string())
}

fn dimensions(
    width: usize,
    height: usize,
    channels: usize,
    limits: &DecodeLimits,
) -> Result<ImageSize, DecodeError> {
    if width == 0 || height == 0 || !matches!(channels, 1 | 3 | 4) {
        return Err(DecodeError::InvalidDimensions);
    }
    // RawDevelop uses floating-point planes and may demosaic a single sensor
    // channel into RGB. The budget is per buffer, not a bound on rawler's peak.
    let budget = limits.max_alloc_bytes.min(isize::MAX as u64) as usize;
    if width > limits.max_width as usize
        || height > limits.max_height as usize
        || width > budget / height / channels.max(3) / size_of::<f32>()
    {
        return Err(DecodeError::LimitExceeded);
    }
    Ok(ImageSize {
        width: width as u32,
        height: height as u32,
    })
}

fn check_sensor(raw: &rawler::RawImage, limits: &DecodeLimits) -> Result<ImageSize, DecodeError> {
    let channels = match &raw.photometric {
        RawPhotometricInterpretation::Cfa(config)
            if raw.cpp == 1 && config.cfa.unique_colors() == 4 =>
        {
            4
        }
        _ => raw.cpp,
    };
    let size = dimensions(raw.width, raw.height, channels, limits)?;
    let bounds = |area: Rect| {
        let right = area
            .p
            .x
            .checked_add(area.d.w)
            .ok_or(DecodeError::InvalidDimensions)?;
        let bottom = area
            .p
            .y
            .checked_add(area.d.h)
            .ok_or(DecodeError::InvalidDimensions)?;
        if area.d.w == 0 || area.d.h == 0 || right > raw.width || bottom > raw.height {
            return Err(DecodeError::InvalidDimensions);
        }
        Ok((area.p.x, area.p.y, right, bottom))
    };
    let active = raw.active_area.map(bounds).transpose()?;
    let crop = raw.crop_area.map(bounds).transpose()?;
    if let (Some((left, top, right, bottom)), Some((x, y, end_x, end_y))) = (active, crop)
        && (x < left || y < top || end_x > right || end_y > bottom)
    {
        return Err(DecodeError::InvalidDimensions);
    }
    Ok(size)
}

pub(crate) fn decode(
    bytes: &[u8],
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    check_cancelled(cancel)?;
    let source = RawSource::new_from_slice(bytes);
    let decoder = rawler::get_decoder(&source).map_err(raw_error)?;
    check_cancelled(cancel)?;
    // DNG exposes the sensor IFD without decoding the full pixel payload.
    if let Some(ifd) = decoder.ifd(WellKnownIFD::Raw).map_err(raw_error)? {
        let value = |tag| {
            ifd.get_entry(tag)
                .and_then(|entry| entry.get_u32(0).ok().flatten())
                .map(|v| v as usize)
                .ok_or(DecodeError::InvalidDimensions)
        };
        dimensions(
            value(TiffCommonTag::ImageWidth)?,
            value(TiffCommonTag::ImageLength)?,
            value(TiffCommonTag::SamplesPerPixel)?,
            limits,
        )?;
    }
    check_cancelled(cancel)?;
    let params = RawDecodeParams::default();
    let raw = decoder
        .raw_image(&source, &params, false)
        .map_err(raw_error)?;
    check_cancelled(cancel)?;
    let size = check_sensor(&raw, limits)?;
    let orientation = decoder
        .raw_metadata(&source, &params)
        .ok()
        .and_then(|metadata| metadata.exif.orientation)
        .and_then(ExifOrientation::from_exif_value)
        .or_else(|| ExifOrientation::from_exif_value(raw.orientation.to_u16()))
        .unwrap_or(ExifOrientation::Normal);
    check_orientation(size.width, size.height, orientation.into(), limits)?;
    drop(decoder);
    drop(source);
    check_cancelled(cancel)?;
    // RawDevelop's default calibration and sRGB step already produce display RGB.
    let developed = RawDevelop::default()
        .develop_intermediate(&raw)
        .map_err(raw_error)?;
    drop(raw);
    check_cancelled(cancel)?;
    let dim = developed.dim();
    let size = dimensions(dim.w, dim.h, 3, limits)?;
    check_orientation(size.width, size.height, orientation.into(), limits)?;
    let mut image = developed
        .to_dynamic_image()
        .ok_or(DecodeError::InvalidDimensions)?;
    check_cancelled(cancel)?;
    image.apply_orientation(orientation.into());
    check_cancelled(cancel)?;
    let rgba = image.into_rgba8();
    check_cancelled(cancel)?;
    let size = ImageSize {
        width: rgba.width(),
        height: rgba.height(),
    };
    Ok(DecodedImage {
        buffer: RgbaBuffer::new(size, rgba.into_raw())
            .map_err(|_| DecodeError::InvalidDimensions)?,
        format: ImageFormat::Raw,
        orientation,
        raw_exif: None,
        icc_status: ColorProfileStatus::None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_bytes, decode_path, tests::Sample};

    // Little-endian, uncompressed 16-bit linear DNG with a black-to-white ramp.
    fn dng() -> Vec<u8> {
        let width = 16u32;
        let height = 8u32;
        let length = width * height * 2;
        let count = 12u16;
        let offset = 8 + 2 + u32::from(count) * 12 + 4;
        let mut data = b"II*\0\x08\0\0\0".to_vec();
        data.extend(count.to_le_bytes());
        for (tag, kind, n, value) in [
            (256u16, 4u16, 1u32, width),
            (257, 4, 1, height),
            (258, 3, 1, 16),
            (259, 3, 1, 1),
            (262, 3, 1, 34892),
            (273, 4, 1, offset),
            (274, 3, 1, 6),
            (277, 3, 1, 1),
            (278, 4, 1, height),
            (279, 4, 1, length),
            (50706, 1, 4, 0x0401),
            (50708, 2, 4, u32::from_le_bytes(*b"P4A\0")),
        ] {
            data.extend(tag.to_le_bytes());
            data.extend(kind.to_le_bytes());
            data.extend(n.to_le_bytes());
            data.extend(value.to_le_bytes());
        }
        data.extend([0; 4]);
        for i in 0..width * height {
            let sample = ((i % width) * 65535 / (width - 1)) as u16;
            data.extend(sample.to_le_bytes());
        }
        data
    }

    #[test]
    fn develops_dng_to_srgb_and_rotates_pixels() {
        let sample = Sample::new("dng", &dng());
        let image = decode_path(&sample.0, &DecodeLimits::default(), &CancelToken::new()).unwrap();
        assert_eq!(image.format(), ImageFormat::Raw);
        assert_eq!(image.icc_status(), ColorProfileStatus::None);
        assert_eq!(image.orientation(), ExifOrientation::Rotate90);
        assert_eq!((image.width(), image.height()), (8, 16));
        assert_eq!(&image.rgba8()[..4], &[0, 0, 0, 255]);
        assert!(image.rgba8()[8 * 8 * 4] > 175);
        assert_eq!(&image.rgba8()[15 * 8 * 4..][..4], &[255; 4]);
    }

    #[test]
    fn validates_sensor_regions_and_four_color_workspace_before_development() {
        use rawler::{
            CFA,
            cfa::PlaneColor,
            imgop::{Dim2, Point},
            rawimage::CFAConfig,
        };
        let source = RawSource::new_from_slice(&dng());
        let mut raw = rawler::get_decoder(&source)
            .unwrap()
            .raw_image(&source, &RawDecodeParams::default(), false)
            .unwrap();
        let limits = DecodeLimits {
            max_alloc_bytes: 16 * 8 * 3 * 4,
            ..Default::default()
        };
        let rect = |x, y, w, h| Rect::new(Point::new(x, y), Dim2::new(w, h));
        for bad in [
            rect(0, 0, 0, 1),
            rect(0, 0, 1, 0),
            rect(0, 7, 1, 2),
            rect(1, 0, usize::MAX, 1),
            rect(0, usize::MAX, 1, 1),
        ] {
            raw.active_area = Some(bad);
            assert!(matches!(
                check_sensor(&raw, &limits),
                Err(DecodeError::InvalidDimensions)
            ));
        }
        raw.active_area = Some(rect(2, 1, 12, 6));
        raw.crop_area = Some(rect(3, 1, 12, 6));
        assert!(matches!(
            check_sensor(&raw, &limits),
            Err(DecodeError::InvalidDimensions)
        ));
        raw.crop_area = Some(rect(3, 1, 11, 6));
        assert!(check_sensor(&raw, &limits).is_ok());
        raw.photometric = RawPhotometricInterpretation::Cfa(CFAConfig::new(
            &CFA::new("CYGM"),
            &PlaneColor::new("CYGM"),
        ));
        assert!(matches!(
            check_sensor(&raw, &limits),
            Err(DecodeError::LimitExceeded)
        ));
    }

    #[test]
    fn truncated_dng_is_a_decode_error() {
        let data = dng();
        assert!(
            decode_bytes(
                &data[..data.len() - 128],
                Some(ImageFormat::Raw),
                &DecodeLimits::default(),
                &CancelToken::new()
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_oversized_sensor_and_cancelled_decode() {
        let data = dng();
        let cancel = CancelToken::new();
        let decode = |bytes: &[u8], limits: &DecodeLimits| {
            decode_bytes(bytes, Some(ImageFormat::Raw), limits, &cancel)
        };
        for limits in [
            DecodeLimits {
                max_width: 15,
                ..Default::default()
            },
            DecodeLimits {
                max_height: 15,
                ..Default::default()
            },
            DecodeLimits {
                max_alloc_bytes: data.len() as u64,
                ..Default::default()
            },
        ] {
            assert!(matches!(
                decode(&data, &limits),
                Err(DecodeError::LimitExceeded)
            ));
        }
        let mut invalid = data.clone();
        invalid[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            decode(&invalid, &DecodeLimits::default()),
            Err(DecodeError::LimitExceeded)
        ));
        cancel.cancel();
        assert!(matches!(
            decode(&data, &DecodeLimits::default()),
            Err(DecodeError::Cancelled)
        ));
    }
}
