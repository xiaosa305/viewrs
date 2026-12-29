use super::*;
use crate::{
    FileStamp, ImageCache, decode_bytes,
    tests::{Sample, animated_webp},
};
use image::{
    Delay, Frame, Rgba, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use std::time::SystemTime;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

pub(crate) fn gif(size: (u32, u32), repeat: Option<Repeat>, count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        if let Some(repeat) = repeat {
            encoder.set_repeat(repeat).unwrap();
        }
        for i in 0..count {
            let color = if i == 0 { RED } else { BLUE };
            let delay = Delay::from_numer_denom_ms(if i == 0 { 0 } else { 40 }, 1);
            encoder
                .encode_frame(Frame::from_parts(
                    RgbaImage::from_pixel(size.0, size.1, Rgba(color)),
                    0,
                    0,
                    delay,
                ))
                .unwrap();
        }
    }
    bytes
}

fn png_chunk(bytes: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    bytes.extend((data.len() as u32).to_be_bytes());
    bytes.extend(name);
    bytes.extend(data);
    let mut crc = u32::MAX;
    for &b in name.iter().chain(data) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 0 {
                crc >> 1
            } else {
                (crc >> 1) ^ 0xedb88320
            };
        }
    }
    bytes.extend((!crc).to_be_bytes());
}

fn apng(size: (u8, u8), plays: u32, exif: &[u8]) -> Vec<u8> {
    make_apng(size, plays, exif, false)
}

pub(crate) fn make_apng(
    (width, height): (u8, u8),
    plays: u32,
    exif: &[u8],
    poster: bool,
) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(
        &mut bytes,
        b"IHDR",
        &[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0],
    );
    if !exif.is_empty() {
        png_chunk(&mut bytes, b"eXIf", exif);
    }
    png_chunk(
        &mut bytes,
        b"acTL",
        &[2u32.to_be_bytes(), plays.to_be_bytes()].concat(),
    );
    let mut sequence = 0u8;
    let colors = poster
        .then_some([0, 255, 0, 255])
        .into_iter()
        .chain([RED, BLUE]);
    for (i, color) in colors.enumerate() {
        let mut ctl = [0u8; 26];
        ctl[3] = sequence;
        ctl[7] = width;
        ctl[11] = height;
        ctl[21] = if color == BLUE { 4 } else { 0 };
        ctl[23] = 100;
        if !poster || i != 0 {
            png_chunk(&mut bytes, b"fcTL", &ctl);
            sequence += 1;
        }
        let mut png = Cursor::new(Vec::new());
        RgbaImage::from_pixel(width.into(), height.into(), Rgba(color))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        let mut offset = 8;
        let mut payload = Vec::new();
        if i != 0 {
            payload.extend(u32::from(sequence).to_be_bytes());
            sequence += 1;
        }
        while offset < png.len() {
            let len = u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap()) as usize;
            if &png[offset + 4..offset + 8] == b"IDAT" {
                payload.extend(&png[offset + 8..offset + 8 + len]);
            }
            offset += len + 12;
        }
        png_chunk(&mut bytes, if i == 0 { b"IDAT" } else { b"fdAT" }, &payload);
    }
    png_chunk(&mut bytes, b"IEND", &[]);
    bytes
}

fn media(bytes: &[u8]) -> DecodedMedia {
    decode_media_bytes(bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap()
}

#[test]
fn real_animations_have_composited_pixels_delays_and_total_plays() {
    let red = RgbaImage::from_pixel(3, 2, Rgba(RED));
    let blue = RgbaImage::from_pixel(3, 2, Rgba(BLUE));
    for (format, bytes, plays) in [
        (ImageFormat::Gif, gif((3, 2), None, 2), LoopCount::Finite(1)),
        (
            ImageFormat::Gif,
            gif((3, 2), Some(Repeat::Infinite), 2),
            LoopCount::Infinite,
        ),
        (
            ImageFormat::Gif,
            gif((3, 2), Some(Repeat::Finite(2)), 2),
            LoopCount::Finite(3),
        ),
        (ImageFormat::Png, apng((3, 2), 0, &[]), LoopCount::Infinite),
        (ImageFormat::Png, apng((3, 2), 3, &[]), LoopCount::Finite(3)),
        (
            ImageFormat::WebP,
            animated_webp(&red, &blue, 0),
            LoopCount::Infinite,
        ),
        (
            ImageFormat::WebP,
            animated_webp(&red, &blue, 3),
            LoopCount::Finite(3),
        ),
    ] {
        let sample = Sample::new("jpeg", &bytes);
        let decoded =
            decode_media_path(&sample.0, &DecodeLimits::default(), &CancelToken::new()).unwrap();
        assert_eq!(decoded.byte_size(), 48);
        let DecodedMedia::Animated(anim) = decoded else {
            panic!()
        };
        assert_eq!(anim.format, format);
        assert_eq!(anim.loop_count, plays);
        assert_eq!(anim.frames.len(), 2);
        for (frame, color, delay) in [(&anim.frames[0], RED, 100), (&anim.frames[1], BLUE, 40)] {
            assert_eq!(
                frame.buffer.size(),
                ImageSize {
                    width: 3,
                    height: 2
                }
            );
            assert_eq!(frame.buffer.as_bytes(), color.repeat(6));
            assert_eq!(frame.delay_ms, delay);
        }
        let limits = DecodeLimits {
            max_animation_frames: 1,
            ..Default::default()
        };
        assert!(matches!(
            decode_media_bytes(&bytes, None, &limits, &CancelToken::new()),
            Err(DecodeError::LimitExceeded)
        ));
    }
}

#[test]
fn single_frames_are_static() {
    for format in [
        image::ImageFormat::Gif,
        image::ImageFormat::Png,
        image::ImageFormat::WebP,
    ] {
        let mut bytes = Cursor::new(Vec::new());
        RgbaImage::from_pixel(3, 2, Rgba(RED))
            .write_to(&mut bytes, format)
            .unwrap();
        let DecodedMedia::Static(image) = media(bytes.get_ref()) else {
            panic!()
        };
        assert_eq!(image.rgba8(), RED.repeat(6));
    }
}

fn check_output_budget(bytes: &[u8], budget: u64) {
    let mut limits = DecodeLimits {
        max_alloc_bytes: budget,
        ..Default::default()
    };
    let cancel = CancelToken::new();
    let decoded = decode_media_bytes(bytes, None, &limits, &cancel).unwrap();
    assert_eq!(decoded.byte_size() as u64, budget);
    limits.max_alloc_bytes -= 1;
    assert!(matches!(
        decode_media_bytes(bytes, None, &limits, &cancel),
        Err(DecodeError::LimitExceeded)
    ));
}

#[test]
fn gif_workspace_is_separate_from_output_budget() {
    let mut bytes = gif((32, 32), None, 1);
    check_output_budget(&bytes, 4096);
    let descriptor = bytes
        .windows(9)
        .position(|chunk| chunk == [0x2c, 0, 0, 0, 0, 32, 0, 32, 0])
        .unwrap();
    bytes[descriptor + 5] = 33;
    let limits = DecodeLimits {
        max_alloc_bytes: 4096,
        ..Default::default()
    };
    assert!(matches!(
        decode_media_bytes(&bytes, None, &limits, &CancelToken::new()),
        Err(DecodeError::LimitExceeded)
    ));
}

#[test]
fn apng_workspace_is_separate_from_output_budget() {
    check_output_budget(&apng((32, 32), 0, &[]), 8192);
}

#[test]
fn exact_frame_and_byte_budgets_and_independent_input_limit() {
    let bytes = gif((32, 32), None, 3);
    let mut limits = DecodeLimits {
        max_animation_frames: 3,
        max_alloc_bytes: 12288,
        ..Default::default()
    };
    let decode =
        |limits: &DecodeLimits| decode_media_bytes(&bytes, None, limits, &CancelToken::new());
    assert_eq!(decode(&limits).unwrap().byte_size(), 12288);
    limits.max_alloc_bytes -= 1;
    assert!(matches!(decode(&limits), Err(DecodeError::LimitExceeded)));
    limits.max_alloc_bytes = 12288;
    limits.max_width = 31;
    assert!(matches!(decode(&limits), Err(DecodeError::LimitExceeded)));
    let mut padded = bytes;
    padded.resize(12289, 0);
    limits.max_width = 32;
    assert!(matches!(
        decode_media_bytes(&padded, None, &limits, &CancelToken::new()),
        Err(DecodeError::LimitExceeded)
    ));
}

#[test]
fn cancellation_during_next_frame_discards_partial_results() {
    let cancel = CancelToken::new();
    let info = AnimationInfo {
        transform: crate::icc::ProfileTransform::Unchanged(crate::ColorProfileStatus::None),
        format: ImageFormat::Gif,
        count: 3,
        dimensions: (3, 2),
        raw_exif: None,
        orientation: Orientation::NoTransforms,
    };
    let mut calls = 0;
    let source = std::iter::from_fn(|| {
        calls += 1;
        if calls == 2 {
            cancel.cancel();
        }
        Some(Ok(Frame::new(RgbaImage::from_pixel(3, 2, Rgba(RED)))))
    });
    assert!(matches!(
        info.decode(
            source,
            LoopCount::Infinite,
            &DecodeLimits::default(),
            &cancel
        ),
        Err(DecodeError::Cancelled)
    ));
    assert_eq!(calls, 2);
}

#[test]
fn shared_lru_counts_exif_and_never_returns_a_preview_as_full_media() {
    let exif = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
    let bytes = apng((3, 2), 0, exif);
    let animation = Arc::new(media(&bytes));
    assert_eq!(animation.byte_size(), 48 + exif.len());
    let preview = Arc::new(
        decode_bytes(&bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap(),
    );
    let stamp = Some(FileStamp {
        len: bytes.len() as u64,
        modified: SystemTime::UNIX_EPOCH,
    });
    let mut cache = ImageCache::new(72 + 2 * exif.len());
    let a = Path::new("a");
    let b = Path::new("b");
    assert!(cache.insert_media(
        a.into(),
        stamp,
        Arc::new(DecodedMedia::Static(preview.clone()))
    ));
    assert!(Arc::ptr_eq(&cache.get(a, stamp).unwrap(), &preview));
    assert!(cache.insert(a.into(), stamp, preview.clone()));
    assert!(cache.get_media(a, stamp).is_none());
    assert!(cache.insert_media(b.into(), stamp, animation.clone()));
    assert_eq!(cache.stats().current_bytes, cache.stats().max_bytes);
    assert!(cache.get(b, stamp).is_none());
    assert!(Arc::ptr_eq(&cache.get(a, stamp).unwrap(), &preview));
    assert!(cache.insert("c".into(), stamp, preview));
    assert!(cache.get_media(b, stamp).is_none());
    assert!(cache.insert_media(a.into(), stamp, animation.clone()));
    assert!(Arc::ptr_eq(&cache.get_media(a, stamp).unwrap(), &animation));
    cache.set_max_bytes(animation.byte_size() - 1);
    assert!(cache.is_empty());
}

#[test]
fn apng_profile_applies_to_each_frame_and_thumbnail_source() {
    let mut profile = moxcms::ColorProfile::new_srgb();
    std::mem::swap(&mut profile.red_colorant, &mut profile.blue_colorant);
    let png = crate::icc::tests::png(
        profile.encode().unwrap(),
        &RED,
        image::ExtendedColorType::Rgba8,
    );
    let index = png.windows(4).position(|w| w == b"iCCP").unwrap();
    let len = u32::from_be_bytes(png[index - 4..index].try_into().unwrap()) as usize;
    let mut bytes = apng((1, 1), 0, &[]);
    bytes.splice(33..33, png[index - 4..index + len + 8].iter().copied());
    let limits = DecodeLimits::default();
    let cancel = CancelToken::new();
    for enabled in [false, true] {
        let options = DecodeOptions {
            icc_enabled: enabled,
        };
        let decoded =
            decode_media_bytes_with_options(&bytes, None, &limits, options, &cancel).unwrap();
        let DecodedMedia::Animated(animation) = decoded else {
            panic!()
        };
        assert_eq!(
            animation.icc_status,
            if enabled {
                crate::ColorProfileStatus::ConvertedToSrgb
            } else {
                crate::ColorProfileStatus::None
            }
        );
        let first = first_frame(&bytes, ImageFormat::Png, &limits, options, &cancel).unwrap();
        assert_eq!(first, animation.frames[0].buffer);
        for (frame, expected) in
            animation
                .frames
                .iter()
                .zip(if enabled { [BLUE, RED] } else { [RED, BLUE] })
        {
            for (&actual, want) in frame.buffer.as_bytes().iter().zip(expected) {
                assert!(actual.abs_diff(want) <= 1, "{actual} vs {want}");
            }
        }
    }
}
