use crate::{CancelToken, DecodeError, DecodeLimits, DecodeOptions, cancel::check_cancelled};
use image::ImageDecoder;
use moxcms::{ColorProfile, DataColorSpace, Layout, Transform8BitExecutor};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};
use viewrs_core::RgbaBuffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorProfileStatus {
    None,
    SrgbNoop,
    ConvertedToSrgb,
    FallbackUnsupportedSpace,
    FallbackInvalidProfile,
}

use ColorProfileStatus::{
    ConvertedToSrgb, FallbackInvalidProfile, FallbackUnsupportedSpace, SrgbNoop,
};

/// Converts straight RGBA8 transactionally. Only set source_gray for pixels
/// expanded from a monochrome decoder, never inferred from RGB values.
pub fn convert_rgba_icc_to_srgb_with_cancel(
    buffer: &mut RgbaBuffer,
    profile: &[u8],
    source_gray: bool,
    cancel: &CancelToken,
) -> Result<ColorProfileStatus, DecodeError> {
    check_cancelled(cancel)?;
    ProfileTransform::new(
        Some(profile),
        source_gray,
        DecodeOptions::default(),
        &DecodeLimits::default(),
    )
    .apply(buffer, cancel)
}

// moxcms skips unrecognized tags. Check every directory entry, including private
// tags, independently so several tags can legitimately reference the same data.
fn valid_directory(bytes: &[u8]) -> bool {
    let words = bytes.as_chunks::<4>().0;
    if words.len() < 33
        || u32::from_be_bytes(words[0]) as usize != bytes.len()
        || &words[9] != b"acsp"
    {
        return false;
    }
    let count = u32::from_be_bytes(words[32]) as usize;
    if count == 0 || count > (bytes.len() - 132) / 12 {
        return false;
    }
    let data_start = 132 + count * 12;
    words[33..data_start / 4]
        .as_chunks::<3>()
        .0
        .iter()
        .all(|&[_, offset, size]| {
            let start = u32::from_be_bytes(offset) as usize;
            let size = u32::from_be_bytes(size) as usize;
            start >= data_start
                && size >= 8
                && start
                    .checked_add(size)
                    .is_some_and(|end| end <= bytes.len())
        })
}

pub(crate) enum ProfileTransform {
    Unchanged(ColorProfileStatus),
    Convert {
        transform: Arc<Transform8BitExecutor>,
        gray: bool,
    },
}

impl ProfileTransform {
    pub(crate) fn read(
        decoder: &mut impl ImageDecoder,
        options: DecodeOptions,
        limits: &DecodeLimits,
    ) -> Self {
        if !options.icc_enabled {
            return Self::Unchanged(ColorProfileStatus::None);
        }
        let gray = !decoder.color_type().has_color();
        match catch_unwind(AssertUnwindSafe(|| decoder.icc_profile())) {
            Ok(Ok(profile)) => Self::new(profile.as_deref(), gray, options, limits),
            _ => Self::Unchanged(FallbackInvalidProfile),
        }
    }

    pub(crate) fn new(
        profile: Option<&[u8]>,
        gray: bool,
        options: DecodeOptions,
        limits: &DecodeLimits,
    ) -> Self {
        let Some(bytes) = profile.filter(|_| options.icc_enabled) else {
            return Self::Unchanged(ColorProfileStatus::None);
        };
        if bytes.len() as u64 > limits.max_alloc_bytes
            || bytes.len() >= moxcms::ParsingOptions::default().max_profile_size
            || !valid_directory(bytes)
        {
            return Self::Unchanged(FallbackInvalidProfile);
        }
        // Isolate third-party parsing and transform creation on untrusted profiles.
        catch_unwind(|| Self::build(bytes, gray)).unwrap_or(Self::Unchanged(FallbackInvalidProfile))
    }

    fn build(bytes: &[u8], gray: bool) -> Self {
        let Ok(profile) = ColorProfile::new_from_slice(bytes) else {
            return Self::Unchanged(FallbackInvalidProfile);
        };
        let layout = match (profile.color_space, gray) {
            (DataColorSpace::Rgb, false) => Layout::Rgba,
            (DataColorSpace::Gray, true) => Layout::Gray,
            _ => return Self::Unchanged(FallbackUnsupportedSpace),
        };
        let srgb = ColorProfile::new_srgb();
        // The writer fills creation time at bytes 24..36. A name alone cannot prove identity.
        if !gray
            && srgb.encode().is_ok_and(|canonical| {
                bytes[..24] == canonical[..24] && bytes[36..] == canonical[36..]
            })
        {
            return Self::Unchanged(SrgbNoop);
        }
        match profile.create_transform_8bit(layout, &srgb, Layout::Rgba, Default::default()) {
            Ok(transform) => Self::Convert { transform, gray },
            Err(_) => Self::Unchanged(FallbackInvalidProfile),
        }
    }

    pub(crate) fn apply(
        &self,
        buffer: &mut RgbaBuffer,
        cancel: &CancelToken,
    ) -> Result<ColorProfileStatus, DecodeError> {
        check_cancelled(cancel)?;
        let (transform, gray) = match self {
            Self::Unchanged(status) => return Ok(*status),
            Self::Convert { transform, gray } => (transform, *gray),
        };
        let mut output = Vec::new();
        output
            .try_reserve_exact(buffer.byte_size())
            .map_err(|_| DecodeError::LimitExceeded)?;
        let mut mono = Vec::new();
        let block = (buffer.width() as usize).min(16384) * 4;
        for source in buffer.as_bytes().chunks(block) {
            check_cancelled(cancel)?;
            let start = output.len();
            output.resize(start + source.len(), 0);
            let dst = &mut output[start..];
            let input = if gray {
                mono.clear();
                for p in source.as_chunks::<4>().0 {
                    if p[0] != p[1] || p[0] != p[2] {
                        return Ok(FallbackUnsupportedSpace);
                    }
                    mono.push(p[0]);
                }
                &mono[..]
            } else {
                source
            };
            let result = catch_unwind(AssertUnwindSafe(|| transform.transform(input, dst)));
            check_cancelled(cancel)?;
            if !matches!(result, Ok(Ok(()))) {
                return Ok(FallbackInvalidProfile);
            }
            for (pixel, original) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(source.as_chunks::<4>().0)
            {
                pixel[3] = original[3];
            }
        }
        check_cancelled(cancel)?;
        *buffer =
            RgbaBuffer::new(buffer.size(), output).map_err(|_| DecodeError::InvalidDimensions)?;
        Ok(ConvertedToSrgb)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{decode_bytes, decode_bytes_with_options};
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    use viewrs_core::ImageSize;

    pub(crate) fn png(profile: Vec<u8>, data: &[u8], color: ExtendedColorType) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(profile).unwrap();
        encoder.write_image(data, 1, 1, color).unwrap();
        bytes
    }

    pub(crate) fn icc_png() -> Vec<u8> {
        png(
            ColorProfile::new_display_p3().encode().unwrap(),
            &[180, 90, 60, 127],
            ExtendedColorType::Rgba8,
        )
    }

    #[test]
    fn p3_png_converts_only_when_enabled() {
        let bytes = icc_png();
        let limits = DecodeLimits::default();
        let cancel = CancelToken::new();
        let original = decode_bytes_with_options(
            &bytes,
            None,
            &limits,
            DecodeOptions { icc_enabled: false },
            &cancel,
        )
        .unwrap();
        assert_eq!(original.icc_status(), ColorProfileStatus::None);
        assert_eq!(original.rgba8(), [180, 90, 60, 127]);
        let converted = decode_bytes(&bytes, None, &limits, &cancel).unwrap();
        assert_eq!(converted.icc_status(), ConvertedToSrgb);
        assert_eq!(converted.rgba8()[3], 127);
        assert!(
            converted.rgba8()[0] > 190 && converted.rgba8()[1] < 87 && converted.rgba8()[2] < 55,
            "{:?}",
            converted.rgba8()
        );
    }

    #[test]
    fn gray_alpha_is_repacked_without_losing_alpha() {
        let bytes = png(
            ColorProfile::new_gray_with_gamma(1.0).encode().unwrap(),
            &[128, 77],
            ExtendedColorType::La8,
        );
        let image =
            decode_bytes(&bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap();
        assert_eq!(image.icc_status(), ConvertedToSrgb);
        let [r, g, b, a] = image.rgba8() else {
            panic!()
        };
        assert_eq!((*g, *b, *a), (*r, *r, 77));
        assert!((187..=189).contains(r), "{r}");
    }

    #[test]
    fn invalid_truncated_and_mismatched_profiles_leave_pixels_untouched() {
        let mut cmyk = ColorProfile::new_display_p3().encode().unwrap();
        cmyk[16..20].copy_from_slice(b"CMYK");
        for (profile, status) in [
            (cmyk, FallbackUnsupportedSpace),
            (
                ColorProfile::new_gray_with_gamma(2.2).encode().unwrap(),
                FallbackUnsupportedSpace,
            ),
            (vec![1, 2, 3], FallbackInvalidProfile),
            (
                ColorProfile::new_display_p3().encode().unwrap()[..160].to_vec(),
                FallbackInvalidProfile,
            ),
            (ColorProfile::new_srgb().encode().unwrap(), SrgbNoop),
        ] {
            let bytes = png(profile, &[1, 2, 3, 4], ExtendedColorType::Rgba8);
            let image =
                decode_bytes(&bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap();
            assert_eq!(image.icc_status(), status);
            assert_eq!(image.rgba8(), [1, 2, 3, 4]);
        }
    }

    #[test]
    fn validates_private_tag_ranges_and_accepts_shared_data() {
        let mut profile = ColorProfile::new_display_p3().encode().unwrap();
        let count = u32::from_be_bytes(profile[128..132].try_into().unwrap()) as usize;
        let tags = profile[132..132 + 12 * count].as_chunks_mut::<12>().0;
        let shared = *tags.iter().find(|t| &t[..4] == b"rTRC").unwrap();
        let private = tags.iter_mut().find(|t| &t[..4] == b"desc").unwrap();
        private[..4].copy_from_slice(b"Xfoo");
        private[4..].copy_from_slice(&shared[4..]);
        assert!(valid_directory(&profile));
        let index = profile.windows(4).position(|s| s == b"Xfoo").unwrap();
        for (field, value) in [
            (index + 4, u32::MAX),
            (index + 8, u32::MAX),
            (index + 4, 128),
            (128, u32::MAX),
            (36, 0),
        ] {
            let mut invalid = profile.clone();
            invalid[field..field + 4].copy_from_slice(&value.to_be_bytes());
            let bytes = png(invalid, &[180, 90, 60, 127], ExtendedColorType::Rgba8);
            let image =
                decode_bytes(&bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap();
            assert_eq!(image.icc_status(), FallbackInvalidProfile);
            assert_eq!(image.rgba8(), [180, 90, 60, 127]);
        }
    }

    #[test]
    fn cancellation_during_conversion_never_publishes_partial_pixels() {
        struct CancelFirstRow(CancelToken);
        impl moxcms::TransformExecutor<u8> for CancelFirstRow {
            fn transform(&self, _: &[u8], dst: &mut [u8]) -> Result<(), moxcms::CmsError> {
                dst.fill(200);
                self.0.cancel();
                Ok(())
            }
        }
        let cancel = CancelToken::new();
        let transform = ProfileTransform::Convert {
            transform: Arc::new(CancelFirstRow(cancel.clone())),
            gray: false,
        };
        let mut image = RgbaBuffer::new_filled(
            ImageSize {
                width: 1,
                height: 3,
            },
            [1, 2, 3, 4],
        )
        .unwrap();
        let original = image.clone();
        assert!(matches!(
            transform.apply(&mut image, &cancel),
            Err(DecodeError::Cancelled)
        ));
        assert_eq!(image, original);
    }
}
