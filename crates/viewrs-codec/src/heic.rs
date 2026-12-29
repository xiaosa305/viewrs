use libheif_rs::{
    ColorSpace, DecodingOptions, HeifContext, HeifError, HeifErrorCode, HeifErrorSubCode, LibHeif,
    RgbChroma,
};
use viewrs_core::{ImageSize, RgbaBuffer};

use crate::{
    CancelToken, DecodeError, DecodeLimits, DecodeOptions, DecodedImage, ExifOrientation,
    ImageFormat, cancel::check_cancelled, decode::unpremultiply, icc::ProfileTransform,
};

pub(crate) fn decode(
    bytes: &[u8],
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    check_cancelled(cancel)?;
    let budget = limits.max_alloc_bytes.min(isize::MAX as u64);
    let pixels = (budget / 4).min(u64::from(limits.max_width) * u64::from(limits.max_height));
    if pixels == 0 || bytes.len() as u64 > budget {
        return Err(DecodeError::LimitExceeded);
    }

    let lib = LibHeif::new_checked().map_err(heif_error)?;
    let mut context = HeifContext::new().map_err(heif_error)?;
    // libheif 的零值表示无限制，只收紧当前上下文的限制。
    let mut bounds = context.security_limits();
    if bounds.max_image_size_pixels() == 0 || bounds.max_image_size_pixels() > pixels {
        bounds.set_max_image_size_pixels(pixels);
    }
    if bounds.max_memory_block_size() == 0 || bounds.max_memory_block_size() > budget {
        bounds.set_max_memory_block_size(budget);
    }
    let profile_limit = budget.min(u64::from(u32::MAX)) as u32;
    if bounds.max_color_profile_size() == 0 || bounds.max_color_profile_size() > profile_limit {
        bounds.set_max_color_profile_size(profile_limit);
    }
    context.set_security_limits(&bounds).map_err(heif_error)?;
    check_cancelled(cancel)?;
    context.read_bytes(bytes).map_err(heif_error)?;
    check_cancelled(cancel)?;
    let handle = context.primary_image_handle().map_err(heif_error)?;
    let size = ImageSize {
        width: handle.width(),
        height: handle.height(),
    };
    if size.width == 0 || size.height == 0 {
        return Err(DecodeError::InvalidDimensions);
    }
    let original_width = handle.ispe_width().max(0) as u32;
    let original_height = handle.ispe_height().max(0) as u32;
    if size.width > limits.max_width
        || size.height > limits.max_height
        || u64::from(size.width) * u64::from(size.height) > pixels
        || original_width > limits.max_width
        || original_height > limits.max_height
        || u64::from(original_width) * u64::from(original_height) > pixels
    {
        return Err(DecodeError::LimitExceeded);
    }

    // libheif 已应用容器的裁剪、旋转和镜像，不再叠加 EXIF 方向。
    let mut decoding = DecodingOptions::new().ok_or(DecodeError::LimitExceeded)?;
    decoding.set_ignore_transformations(false);
    decoding.set_convert_hdr_to_8bit(true);
    let rgba = ColorSpace::Rgb(RgbChroma::Rgba);
    check_cancelled(cancel)?;
    let decoded = lib
        .decode(&handle, rgba, Some(decoding))
        .map_err(heif_error)?;
    check_cancelled(cancel)?;
    if decoded.width() != size.width || decoded.height() != size.height {
        return Err(DecodeError::InvalidDimensions);
    }
    let plane = decoded
        .planes()
        .interleaved
        .ok_or_else(|| DecodeError::DecodeFailed("missing HEIF interleaved plane".into()))?;
    let row_bytes = size.width as usize * 4;
    if decoded.color_space() != Some(rgba)
        || plane.width != size.width
        || plane.height != size.height
        || plane.bits_per_pixel != 8
        || plane.storage_bits_per_pixel != 32
        || plane.stride < row_bytes
        || plane.data.len() / plane.stride < size.height as usize
    {
        return Err(DecodeError::DecodeFailed("invalid HEIF RGBA8 plane".into()));
    }
    if plane.data.len() as u64 > budget {
        return Err(DecodeError::LimitExceeded);
    }
    let mut buffer =
        RgbaBuffer::new_filled(size, [0; 4]).map_err(|_| DecodeError::LimitExceeded)?;
    for (dst, src) in buffer
        .as_bytes_mut()
        .chunks_exact_mut(row_bytes)
        .zip(plane.data.chunks_exact(plane.stride))
    {
        check_cancelled(cancel)?;
        dst.copy_from_slice(&src[..row_bytes]);
    }
    if decoded.is_premultiplied_alpha() {
        unpremultiply(buffer.as_bytes_mut(), cancel)?;
    }
    drop(decoded);
    check_cancelled(cancel)?;
    let profile = if options.icc_enabled {
        handle.color_profile_raw()
    } else {
        None
    };
    let gray = profile.is_some()
        && matches!(
            handle.preferred_decoding_colorspace(),
            Ok(ColorSpace::Monochrome)
        );
    check_cancelled(cancel)?;
    let transform = ProfileTransform::new(
        profile.as_ref().map(|p| p.data.as_slice()),
        gray,
        options,
        limits,
    );
    Ok(DecodedImage {
        icc_status: transform.apply(&mut buffer, cancel)?,
        buffer,
        format: ImageFormat::Heic,
        orientation: ExifOrientation::Normal,
        raw_exif: None,
    })
}

fn heif_error(error: HeifError) -> DecodeError {
    match (error.code, error.sub_code) {
        (HeifErrorCode::Canceled, _) => DecodeError::Cancelled,
        (HeifErrorCode::MemoryAllocationError | HeifErrorCode::ContextCreateFailed, _)
        | (_, HeifErrorSubCode::SecurityLimitExceeded) => DecodeError::LimitExceeded,
        _ => DecodeError::DecodeFailed(error.to_string()),
    }
}
