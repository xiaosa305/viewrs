use std::{io::Cursor, path::Path, sync::Arc};

use crate::{
    CancelToken, DecodeError, DecodeLimits, DecodeOptions, DecodedImage, ImageFormat,
    cancel::check_cancelled,
    decode::{check_orientation, decode_error, detect_format, image_limits, read_input},
    decode_bytes_with_options,
};
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::{self, Orientation},
};
use viewrs_core::{ImageSize, RgbaBuffer};

mod layout;

#[derive(Debug)]
pub struct AnimationFrame {
    pub buffer: RgbaBuffer,
    pub delay_ms: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoopCount {
    Infinite,
    /// Total plays, including the first.
    Finite(u32),
}

impl From<metadata::LoopCount> for LoopCount {
    fn from(value: metadata::LoopCount) -> Self {
        match value {
            metadata::LoopCount::Infinite => Self::Infinite,
            metadata::LoopCount::Finite(n) => Self::Finite(n.get()),
        }
    }
}

#[derive(Debug)]
pub struct DecodedAnimation {
    pub icc_status: crate::ColorProfileStatus,
    pub frames: Vec<AnimationFrame>,
    pub loop_count: LoopCount,
    pub format: ImageFormat,
    pub raw_exif: Option<Vec<u8>>,
}

impl DecodedAnimation {
    pub fn byte_size(&self) -> usize {
        self.checked_byte_size().unwrap_or(usize::MAX)
    }

    fn checked_byte_size(&self) -> Option<usize> {
        self.frames.iter().try_fold(
            self.raw_exif.as_ref().map_or(0, Vec::len),
            |bytes, frame| bytes.checked_add(frame.buffer.byte_size()),
        )
    }
}

#[derive(Debug)]
pub enum DecodedMedia {
    Static(Arc<DecodedImage>),
    Animated(DecodedAnimation),
    Vector(crate::VectorImage),
}

impl DecodedMedia {
    pub fn byte_size(&self) -> usize {
        self.checked_byte_size().unwrap_or(usize::MAX)
    }

    pub(crate) fn checked_byte_size(&self) -> Option<usize> {
        match self {
            Self::Static(image) => image
                .byte_size()
                .checked_add(image.raw_exif().map_or(0, <[u8]>::len)),
            Self::Animated(animation) => animation.checked_byte_size(),
            Self::Vector(vector) => Some(vector.byte_size()),
        }
    }
}

pub fn decode_media_path(
    path: &Path,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<DecodedMedia, DecodeError> {
    decode_media_path_with_options(path, limits, DecodeOptions::default(), cancel)
}

pub fn decode_media_path_with_options(
    path: &Path,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedMedia, DecodeError> {
    let (bytes, hint) = read_input(path, limits, cancel)?;
    decode_media_bytes_with_options(&bytes, hint, limits, options, cancel)
}

pub fn decode_media_bytes(
    bytes: &[u8],
    hint_format: Option<ImageFormat>,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<DecodedMedia, DecodeError> {
    decode_media_bytes_with_options(bytes, hint_format, limits, DecodeOptions::default(), cancel)
}

pub fn decode_media_bytes_with_options(
    bytes: &[u8],
    hint_format: Option<ImageFormat>,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedMedia, DecodeError> {
    let format = detect_format(bytes, hint_format, limits, cancel)?;
    decode_media(bytes, format, false, limits, options, cancel)
}

pub(crate) fn first_frame(
    bytes: &[u8],
    format: ImageFormat,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, DecodeError> {
    match decode_media(bytes, format, true, limits, options, cancel)? {
        DecodedMedia::Static(image) => Arc::try_unwrap(image)
            .map(DecodedImage::into_rgba_buffer)
            .map_err(|_| DecodeError::DecodeFailed("unexpected shared frame".into())),
        _ => Err(DecodeError::DecodeFailed("missing first frame".into())),
    }
}

fn decode_media(
    bytes: &[u8],
    format: ImageFormat,
    first_only: bool,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<DecodedMedia, DecodeError> {
    let input = Cursor::new(bytes);
    match format {
        ImageFormat::Svg => {
            return crate::VectorImage::parse(bytes, limits, cancel).map(DecodedMedia::Vector);
        }
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(input).map_err(decode_error)?;
            let (count, plays) = layout::gif(bytes, first_only, limits, cancel)?;
            let info = AnimationInfo::read(&mut decoder, format, count, limits, options, cancel)?;
            info.set_workspace(&mut decoder, limits, 3)?;
            return info.decode(decoder.into_frames(), plays, limits, cancel);
        }
        ImageFormat::Png => {
            let mut decoder =
                PngDecoder::with_limits(input, image_limits(limits)).map_err(decode_error)?;
            if decoder.is_apng().map_err(decode_error)? {
                let info = AnimationInfo::read(
                    &mut decoder,
                    format,
                    if first_only {
                        1
                    } else {
                        layout::apng(bytes, cancel)?
                    },
                    limits,
                    options,
                    cancel,
                )?;
                info.set_workspace(&mut decoder, limits, 4)?;
                let apng = decoder.apng().map_err(decode_error)?;
                let plays = apng.loop_count().into();
                return info.decode(apng.into_frames(), plays, limits, cancel);
            }
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(input).map_err(decode_error)?;
            if decoder.has_animation() {
                let info = AnimationInfo::read(
                    &mut decoder,
                    format,
                    if first_only {
                        1
                    } else {
                        layout::webp(bytes, cancel)?
                    },
                    limits,
                    options,
                    cancel,
                )?;
                let plays = decoder.loop_count().into();
                return info.decode(decoder.into_frames(), plays, limits, cancel);
            }
        }
        _ => {}
    }
    let image = decode_bytes_with_options(bytes, Some(format), limits, options, cancel)?;
    let media = DecodedMedia::Static(Arc::new(image));
    if media.byte_size() as u64 > limits.max_alloc_bytes {
        return Err(DecodeError::LimitExceeded);
    }
    Ok(media)
}

struct AnimationInfo {
    transform: crate::icc::ProfileTransform,
    format: ImageFormat,
    count: usize,
    dimensions: (u32, u32),
    raw_exif: Option<Vec<u8>>,
    orientation: Orientation,
}

impl AnimationInfo {
    fn read(
        decoder: &mut impl ImageDecoder,
        format: ImageFormat,
        count: usize,
        limits: &DecodeLimits,
        options: DecodeOptions,
        cancel: &CancelToken,
    ) -> Result<Self, DecodeError> {
        check_cancelled(cancel)?;
        let dimensions @ (width, height) = decoder.dimensions();
        if width == 0 || height == 0 {
            return Err(DecodeError::InvalidDimensions);
        }
        if count == 0 {
            return Err(DecodeError::DecodeFailed("empty animation".into()));
        }
        if width > limits.max_width
            || height > limits.max_height
            || count > limits.max_animation_frames
        {
            return Err(DecodeError::LimitExceeded);
        }
        let raw_exif = decoder.exif_metadata().unwrap_or(None);
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        check_orientation(width, height, orientation, limits)?;
        let budget = limits.max_alloc_bytes.min(isize::MAX as u64);
        let available = budget
            .checked_sub(raw_exif.as_ref().map_or(0, Vec::len) as u64)
            .ok_or(DecodeError::LimitExceeded)?;
        // AnimationDecoder emits composited, full-canvas RGBA8 frames. Reserve the
        // entire result before advancing the iterator, including the final frame.
        if u64::from(width) * u64::from(height) > available / 4 / count as u64 {
            return Err(DecodeError::LimitExceeded);
        }
        Ok(Self {
            transform: crate::icc::ProfileTransform::read(decoder, options, limits),
            format,
            count,
            dimensions,
            raw_exif,
            orientation,
        })
    }

    // image 0.25.10 reserves separate canvases for compositing, disposal and
    // subframe conversion. Bound these only after validating the full output.
    fn set_workspace(
        &self,
        decoder: &mut impl ImageDecoder,
        limits: &DecodeLimits,
        canvases: u64,
    ) -> Result<(), DecodeError> {
        let (width, height) = self.dimensions;
        let mut bounds = image_limits(limits);
        let pixels = u64::from(width) * u64::from(height);
        bounds.max_alloc = Some(
            pixels
                .checked_mul(4 * canvases)
                .ok_or(DecodeError::LimitExceeded)?,
        );
        decoder.set_limits(bounds).map_err(decode_error)
    }

    fn decode(
        self,
        mut source: impl Iterator<Item = image::ImageResult<image::Frame>>,
        loop_count: LoopCount,
        limits: &DecodeLimits,
        cancel: &CancelToken,
    ) -> Result<DecodedMedia, DecodeError> {
        let mut frames = Vec::new();
        let mut icc_status = crate::ColorProfileStatus::None;
        let mut bytes = self.raw_exif.as_ref().map_or(0, Vec::len) as u64;
        for _ in 0..self.count {
            check_cancelled(cancel)?;
            let next = source.next();
            check_cancelled(cancel)?;
            let frame = next
                .ok_or_else(|| DecodeError::DecodeFailed("missing animation frame".into()))?
                .map_err(decode_error)?;
            if frame.buffer().dimensions() != self.dimensions {
                return Err(DecodeError::InvalidDimensions);
            }
            let (num, den) = frame.delay().numer_denom_ms();
            // Browser-style fallback for zero delay avoids a busy playback loop.
            let delay_ms = if num == 0 { 100 } else { num.div_ceil(den) };
            let mut image = DynamicImage::ImageRgba8(frame.into_buffer());
            image.apply_orientation(self.orientation);
            check_cancelled(cancel)?;
            let rgba = image.into_rgba8();
            let size = ImageSize {
                width: rgba.width(),
                height: rgba.height(),
            };
            bytes = bytes
                .checked_add(rgba.as_raw().len() as u64)
                .ok_or(DecodeError::LimitExceeded)?;
            if bytes > limits.max_alloc_bytes
                || size.width > limits.max_width
                || size.height > limits.max_height
                || frames.len() >= limits.max_animation_frames
            {
                return Err(DecodeError::LimitExceeded);
            }
            let mut buffer = RgbaBuffer::new(size, rgba.into_raw())
                .map_err(|_| DecodeError::InvalidDimensions)?;
            icc_status = self.transform.apply(&mut buffer, cancel)?;
            frames.push(AnimationFrame { buffer, delay_ms });
        }
        check_cancelled(cancel)?;
        if frames.len() == 1
            && let Some(frame) = frames.pop()
        {
            return Ok(DecodedMedia::Static(Arc::new(DecodedImage {
                icc_status,
                buffer: frame.buffer,
                format: self.format,
                orientation: self.orientation.into(),
                raw_exif: self.raw_exif,
            })));
        }
        Ok(DecodedMedia::Animated(DecodedAnimation {
            icc_status,
            frames,
            loop_count,
            format: self.format,
            raw_exif: self.raw_exif,
        }))
    }
}

#[cfg(test)]
pub(crate) mod tests;
