use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use image::{
    AnimationDecoder, DynamicImage, ExtendedColorType, Frame, ImageEncoder, ImageFormat as Format,
    Rgba, RgbaImage,
    codecs::{
        gif::GifEncoder,
        jpeg::JpegEncoder,
        png::PngEncoder,
        webp::{WebPDecoder, WebPEncoder},
    },
};

use crate::*;

pub(crate) struct Sample(pub PathBuf);

impl Sample {
    pub fn new(extension: &str, bytes: &[u8]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "viewrs-{}-{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            extension
        ));
        let mut file = fs::File::create_new(&path).unwrap();
        let sample = Self(path);
        std::io::Write::write_all(&mut file, bytes).unwrap();
        sample
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap();
    }
}

fn decode(bytes: &[u8]) -> DecodedImage {
    decode_bytes(bytes, None, &DecodeLimits::default(), &CancelToken::new()).unwrap()
}

pub(crate) fn encode(image: DynamicImage, format: Format) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    image.write_to(&mut cursor, format).unwrap();
    cursor.into_inner()
}

fn solid(color: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(3, 2, Rgba(color))
}

#[test]
fn decoded_image_shares_straight_rgba_storage_with_core() {
    let color = [231, 107, 53, 80];
    let bytes = encode(solid(color).into(), Format::Png);
    let cancel: viewrs_core::CancelToken = CancelToken::new();
    let image = decode_bytes(&bytes, None, &DecodeLimits::default(), &cancel).unwrap();
    let buffer = image.as_rgba_buffer();
    assert_eq!(buffer.size(), image.size());
    assert_eq!(buffer.byte_size(), image.byte_size());
    assert_eq!(buffer.as_bytes(), color.repeat(6));
    let pixels = image.rgba8().as_ptr();
    assert_eq!(buffer.as_bytes().as_ptr(), pixels);

    let owned = image.into_rgba_buffer();
    assert_eq!((owned.width(), owned.height()), (3, 2));
    assert_eq!(owned.as_bytes().as_ptr(), pixels);
    assert_eq!(owned.into_raw(), color.repeat(6));
}

#[test]
fn supported_formats_and_magic_before_extension() {
    for (extension, format) in [
        ("JpEg", ImageFormat::Jpeg),
        ("PNG", ImageFormat::Png),
        ("bmp", ImageFormat::Bmp),
        ("TIF", ImageFormat::Tiff),
        ("ico", ImageFormat::Ico),
        ("TGA", ImageFormat::Tga),
        ("qoi", ImageFormat::Qoi),
        ("gif", ImageFormat::Gif),
        ("webp", ImageFormat::WebP),
    ] {
        assert_eq!(ImageFormat::from_extension(extension), Some(format));
        let color = [
            64,
            64,
            64,
            if format == ImageFormat::Png { 45 } else { 255 },
        ];
        let bytes = encode(solid(color).into(), format.format().unwrap());
        let sample = Sample::new(
            if format == ImageFormat::Png {
                "jpg"
            } else {
                extension
            },
            &bytes,
        );
        let decoded =
            decode_path(&sample.0, &DecodeLimits::default(), &CancelToken::new()).unwrap();
        assert_eq!(decoded.format(), format);
        assert_eq!(decoded.orientation(), ExifOrientation::Normal);
        assert_eq!((decoded.width(), decoded.height()), (3, 2));
        assert_eq!(decoded.rgba8(), color.repeat(6));
        assert_eq!(decoded.byte_size(), 24);
    }
    for ext in ["jfif", "apng", "svgz", "raw"] {
        assert_eq!(ImageFormat::from_extension(ext), None);
    }
}

#[test]
fn pnm_subtypes() {
    for (ext, bytes) in [
        ("pbm", &b"P1\n1 1\n0\n"[..]),
        ("pgm", b"P5\n1 1\n255\n\xff"),
        ("ppm", b"P6\n1 1\n255\n\xff\xff\xff"),
        (
            "pam",
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 3\nMAXVAL 255\nTUPLTYPE RGB\nENDHDR\n\xff\xff\xff",
        ),
    ] {
        assert_eq!(ImageFormat::from_extension(ext), Some(ImageFormat::Pnm));
        let image = decode(bytes);
        assert_eq!(image.format(), ImageFormat::Pnm);
        assert_eq!(image.rgba8(), [255; 4]);
    }
}

fn chunk(target: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    target.extend(name);
    target.extend((data.len() as u32).to_le_bytes());
    target.extend(data);
    if !data.len().is_multiple_of(2) {
        target.push(0);
    }
}

pub(crate) fn animated_webp(red: &RgbaImage, blue: &RgbaImage, plays: u8) -> Vec<u8> {
    let mut payload = b"WEBP".to_vec();
    // VP8X 和 ANMF 的画布及帧尺寸使用宽高减一的 24 位小端值。
    chunk(&mut payload, b"VP8X", &[2, 0, 0, 0, 2, 0, 0, 1, 0, 0]);
    chunk(&mut payload, b"ANIM", &[0, 0, 0, 0, plays, 0]);
    for (image, delay) in [(red, 0), (blue, 40)] {
        let mut frame = vec![0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 0, 0, delay, 0, 0, 2];
        let bytes = encode(image.clone().into(), Format::WebP);
        frame.extend(&bytes[12..]);
        chunk(&mut payload, b"ANMF", &frame);
    }
    let mut webp = Vec::new();
    chunk(&mut webp, b"RIFF", &payload);
    webp
}

#[test]
fn animated_gif_and_webp_decode_first_frame() {
    let red = solid([255, 0, 0, 255]);
    let blue = solid([0, 0, 255, 255]);
    let mut gif = Vec::new();
    GifEncoder::new(&mut gif)
        .encode_frames([Frame::new(red.clone()), Frame::new(blue.clone())])
        .unwrap();
    assert_eq!(decode(&gif).rgba8(), red.as_raw());

    let webp = animated_webp(&red, &blue, 0);
    let frames = WebPDecoder::new(Cursor::new(&webp))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1].buffer(), &blue);
    assert_eq!(decode(&webp).rgba8(), red.as_raw());
}

const GRAY: [u8; 6] = [10, 50, 90, 130, 170, 210];

fn tiff(value: u16) -> Vec<u8> {
    // 单条带、无压缩灰度 TIFF，像素紧随 IFD。
    let mut bytes = b"II*\0\x08\0\0\0\x0a\0".to_vec();
    for (tag, n) in [
        (256u16, 3),
        (257, 2),
        (258, 8),
        (259, 1),
        (262, 1),
        (273, 134),
        (274, value),
        (277, 1),
        (278, 2),
        (279, 6),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend([3, 0, 1, 0, 0, 0]);
        bytes.extend(u32::from(n).to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes.extend(GRAY);
    bytes
}

pub(crate) fn tagged(format: Format, value: Option<u16>) -> Vec<u8> {
    if format == Format::Tiff {
        return tiff(value.unwrap());
    }
    let metadata = value.map(tiff).unwrap_or_else(|| b"II*\0\xff".to_vec());
    let rgb: Vec<_> = GRAY.into_iter().flat_map(|x| [x; 3]).collect();
    fn write(mut encoder: impl ImageEncoder, metadata: Vec<u8>, rgb: &[u8]) {
        encoder.set_exif_metadata(metadata).unwrap();
        encoder
            .write_image(rgb, 3, 2, ExtendedColorType::Rgb8)
            .unwrap();
    }
    let mut bytes = Vec::new();
    match format {
        Format::Jpeg => write(
            JpegEncoder::new_with_quality(&mut bytes, 100),
            metadata,
            &rgb,
        ),
        Format::Png => write(PngEncoder::new(&mut bytes), metadata, &rgb),
        Format::WebP => write(WebPEncoder::new_lossless(&mut bytes), metadata, &rgb),
        _ => unreachable!(),
    }
    bytes
}

#[test]
fn all_exif_transforms_have_exact_pixel_order() {
    let orders = [
        [0, 1, 2, 3, 4, 5],
        [2, 1, 0, 5, 4, 3],
        [5, 4, 3, 2, 1, 0],
        [3, 4, 5, 0, 1, 2],
        [0, 3, 1, 4, 2, 5],
        [3, 0, 4, 1, 5, 2],
        [5, 2, 4, 1, 3, 0],
        [2, 5, 1, 4, 0, 3],
    ];
    for format in [Format::Jpeg, Format::Tiff, Format::Png, Format::WebP] {
        let normal = decode(&tagged(format, Some(1)));
        for (pixel, expected) in normal.rgba8().as_chunks::<4>().0.iter().zip(GRAY) {
            assert!(pixel[0].abs_diff(expected) <= 2);
        }
        for (i, order) in orders.into_iter().enumerate() {
            let value = i as u16 + 1;
            let decoded = decode(&tagged(format, Some(value)));
            assert_eq!(decoded.orientation().to_exif_value(), value, "{format:?}");
            assert_eq!(
                Some(decoded.orientation()),
                ExifOrientation::from_exif_value(value)
            );
            assert_eq!(
                (decoded.width(), decoded.height()),
                if value < 5 { (3, 2) } else { (2, 3) }
            );
            for (pixel, index) in decoded.rgba8().as_chunks::<4>().0.iter().zip(order) {
                assert_eq!(
                    pixel,
                    &normal.rgba8()[index * 4..index * 4 + 4],
                    "{format:?}, {value}"
                );
            }
        }
        for value in [Some(0), Some(9), Some(262), None] {
            if value.is_none() && format == Format::Tiff {
                continue;
            }
            let decoded = decode(&tagged(format, value));
            assert_eq!(decoded.orientation(), ExifOrientation::Normal);
            assert_eq!(decoded.rgba8(), normal.rgba8());
        }
    }
}

#[test]
fn invalid_data_limits_and_cancellation() {
    let cancel = CancelToken::new();
    let limits = DecodeLimits::default();
    for bytes in [&b"farbfeld"[..], b"DDS "] {
        assert!(matches!(
            decode_bytes(bytes, Some(ImageFormat::Tga), &limits, &cancel),
            Err(DecodeError::UnsupportedFormat)
        ));
    }
    assert!(decode_bytes(b"\x89PNG\r\n\x1a\n", None, &limits, &cancel).is_err());
    assert!(matches!(
        decode_bytes(b"P5\n0 1\n255\n", None, &limits, &cancel),
        Err(DecodeError::InvalidDimensions)
    ));
    let large = DecodeLimits {
        max_width: u32::MAX,
        max_height: u32::MAX,
        max_alloc_bytes: u64::MAX,
        ..limits
    };
    assert!(matches!(
        decode_bytes(b"P5\n4294967295 4294967295\n255\n", None, &large, &cancel),
        Err(DecodeError::LimitExceeded)
    ));
    let tagged = tiff(6);
    for limits in [
        DecodeLimits {
            max_width: 2,
            ..limits
        },
        DecodeLimits {
            max_height: 2,
            ..limits
        },
        DecodeLimits {
            max_alloc_bytes: tagged.len() as u64 - 1,
            ..limits
        },
    ] {
        let sample = Sample::new("tif", &tagged);
        assert!(matches!(
            decode_path(&sample.0, &limits, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
        assert!(matches!(
            decode_bytes(&tagged, None, &limits, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
    }
    let small = DecodeLimits {
        max_alloc_bytes: 40000,
        ..limits
    };
    for bytes in [
        &b"P5\n101 100\n255\n"[..],
        b"P7\nWIDTH 100\nHEIGHT 100\nDEPTH 4\nMAXVAL 65535\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
    ] {
        assert!(matches!(
            decode_bytes(bytes, None, &small, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
    }
    cancel.clone().cancel();
    assert!(matches!(
        decode_path(Path::new("missing"), &limits, &cancel),
        Err(DecodeError::Cancelled)
    ));
}

#[test]
fn lru_updates_promotes_evicts_and_respects_stamps() {
    let small = Arc::new(decode(b"P1\n1 1\n0\n"));
    let medium = Arc::new(decode(b"P1\n2 1\n0 0\n"));
    let stamp = Some(FileStamp {
        len: 10,
        modified: SystemTime::UNIX_EPOCH,
    });
    let changed = Some(FileStamp {
        len: 11,
        modified: SystemTime::UNIX_EPOCH,
    });
    let mut cache = ImageCache::new(12);
    let a = Path::new("a");
    for path in ["a", "b", "c"] {
        assert!(cache.insert(path.into(), stamp, small.clone()));
    }
    assert!(cache.get(a, None).is_none());
    assert!(!cache.insert(a.into(), None, medium.clone()));
    assert!(Arc::ptr_eq(&cache.get(a, stamp).unwrap(), &small));
    assert!(cache.insert("d".into(), stamp, small.clone()));
    assert!(cache.get(Path::new("b"), stamp).is_none());
    assert_eq!(
        cache.stats(),
        CacheStats {
            entry_count: 3,
            current_bytes: 12,
            max_bytes: 12
        }
    );
    assert!(cache.insert(a.into(), changed, medium.clone()));
    assert_eq!(
        cache.stats(),
        CacheStats {
            entry_count: 2,
            current_bytes: 12,
            max_bytes: 12
        }
    );
    assert!(cache.get(Path::new("c"), stamp).is_none());
    assert!(!cache.insert("x".into(), stamp, Arc::new(decode(&tiff(1)))));
    assert_eq!(cache.len(), 2);
    cache.set_max_bytes(8);
    assert_eq!(cache.stats().current_bytes, 8);
    assert!(Arc::ptr_eq(&cache.get(a, changed).unwrap(), &medium));
    assert!(cache.get(a, stamp).is_none());
    assert!(cache.is_empty());
    assert_eq!(cache.stats().current_bytes, 0);
    assert!(cache.insert(a.into(), stamp, small.clone()));
    let touched = Some(FileStamp {
        len: 10,
        modified: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1),
    });
    assert!(cache.get(a, touched).is_none());
    assert!(cache.is_empty());
    cache.set_max_bytes(0);
    assert!(!cache.insert(a.into(), stamp, small));
    assert!(cache.is_empty());
}

#[test]
fn rotated_jpeg_keeps_original_exif_for_export_and_cache_accounting() {
    let image = Arc::new(decode(&tagged(Format::Jpeg, Some(6))));
    assert_eq!(image.raw_exif(), Some(tiff(6).as_slice()));
    assert_eq!(image.orientation(), ExifOrientation::Rotate90);
    assert_eq!((image.width(), image.height()), (2, 3));
    let token = CancelToken::new();
    for exif_policy in [ExifPolicy::Strip, ExifPolicy::PreserveNormalized] {
        let options = ExportOptions {
            format: ExportFormat::Jpeg { quality: 100 },
            raw_exif: image.raw_exif().map(<[u8]>::to_vec),
            exif_policy,
            ..Default::default()
        };
        let encoded = encode_to_bytes(image.as_rgba_buffer(), &options, &token).unwrap();
        let decoded = decode(&encoded.bytes);
        assert_eq!(decoded.size(), image.size());
        assert_eq!(decoded.orientation(), ExifOrientation::Normal);
        assert!(
            decoded
                .rgba8()
                .iter()
                .zip(image.rgba8())
                .all(|(a, b)| a.abs_diff(*b) <= 3)
        );
        if exif_policy == ExifPolicy::Strip {
            assert_eq!(encoded.outcome.exif_status, ExifWriteStatus::Stripped);
            assert!(!encoded.outcome.exif_preserved);
            assert_eq!(decoded.raw_exif(), None);
        } else {
            assert_eq!(
                encoded.outcome.exif_status,
                ExifWriteStatus::PreservedNormalized
            );
            assert!(encoded.outcome.exif_preserved);
            assert_eq!(decoded.raw_exif(), Some(tiff(1).as_slice()));
        }
    }
    assert_eq!(image.raw_exif(), Some(tiff(6).as_slice()));
    assert_eq!(image.byte_size(), 24);
    let bytes = 24 + tiff(6).len();
    let mut cache = ImageCache::new(bytes - 1);
    let stamp = Some(FileStamp {
        len: 100,
        modified: SystemTime::UNIX_EPOCH,
    });
    assert!(!cache.insert("tagged".into(), stamp, image.clone()));
    cache.set_max_bytes(bytes);
    assert!(cache.insert("tagged".into(), stamp, image));
    assert_eq!(cache.stats().current_bytes, bytes);
    cache.set_max_bytes(bytes - 1);
    assert_eq!(cache.stats().current_bytes, 0);
    assert!(cache.is_empty());
}

const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="white" fill-opacity=".5"/></svg>"#;

#[test]
fn new_format_signatures_override_wrong_hints_and_extensions() {
    let limits = DecodeLimits::default();
    let token = CancelToken::new();
    for (ext, format, magic) in [
        ("sVg", ImageFormat::Svg, SVG),
        (
            "SVG",
            ImageFormat::Svg,
            b"\xef\xbb\xbf <?xml version=\"1.0\"?><svg/>",
        ),
        ("AvIf", ImageFormat::Avif, b"\0\0\0\x18ftypavif"),
        ("avif", ImageFormat::Avif, b"\0\0\0\x18ftypavis"),
        ("jXL", ImageFormat::Jxl, b"\xff\x0a"),
        ("JXL", ImageFormat::Jxl, b"\0\0\0\x0cJXL "),
    ] {
        assert_eq!(ImageFormat::from_extension(ext), Some(format));
        assert_eq!(
            crate::decode::detect_format(magic, Some(ImageFormat::Png), &limits, &token).unwrap(),
            format
        );
    }
    for bad in [&b"<svg invalid"[..], b"\x1f\x8b\0\0"] {
        assert!(matches!(
            decode_bytes(bad, Some(ImageFormat::Svg), &limits, &token),
            Err(DecodeError::DecodeFailed(_))
        ));
    }
}

#[test]
fn svg_static_and_vector_renders_preserve_straight_alpha_at_multiple_scales() {
    let limits = DecodeLimits::default();
    let cancel = CancelToken::new();
    let image = decode(SVG);
    assert_eq!(image.format(), ImageFormat::Svg);
    assert_eq!(image.rgba8(), [255, 255, 255, 128].repeat(4));
    let media = Arc::new(decode_media_bytes(SVG, None, &limits, &cancel).unwrap());
    let DecodedMedia::Vector(vector) = media.as_ref() else {
        panic!()
    };
    assert_eq!(vector.size(), image.size());
    assert_eq!(media.byte_size(), SVG.len());
    for side in [4, 8] {
        let target = viewrs_core::ImageSize {
            width: side,
            height: side,
        };
        let output = vector
            .rasterize_svg_with_cancel(target, &limits, &cancel)
            .unwrap();
        assert_eq!(output.size(), target);
        assert_eq!(
            output.as_bytes(),
            [255, 255, 255, 128].repeat((side * side) as usize)
        );
    }
    let mut cache = ImageCache::new(SVG.len());
    let stamp = Some(FileStamp {
        len: SVG.len() as u64,
        modified: SystemTime::UNIX_EPOCH,
    });
    assert!(cache.insert_media("vector".into(), stamp, media.clone()));
    assert_eq!(cache.stats().current_bytes, SVG.len());
    let lower_input_limit = DecodeLimits {
        max_alloc_bytes: SVG.len() as u64 - 1,
        ..limits
    };
    assert!(matches!(
        vector.rasterize_svg_with_cancel(image.size(), &lower_input_limit, &cancel),
        Err(DecodeError::LimitExceeded)
    ));
    cache.set_max_bytes(SVG.len() - 1);
    assert!(cache.is_empty());
    let target = viewrs_core::ImageSize {
        width: 8,
        height: 8,
    };
    for restricted in [
        DecodeLimits {
            max_width: 7,
            ..limits
        },
        DecodeLimits {
            max_alloc_bytes: 255,
            ..limits
        },
    ] {
        assert!(matches!(
            vector.rasterize_svg_with_cancel(target, &restricted, &cancel),
            Err(DecodeError::LimitExceeded)
        ));
    }
    cancel.cancel();
    assert!(matches!(
        vector.rasterize_svg_with_cancel(target, &limits, &cancel),
        Err(DecodeError::Cancelled)
    ));
}

#[test]
fn svg_ignores_external_and_embedded_images_and_bounds_pattern_tiles() {
    let child = Sample::new("svg", SVG);
    let outer = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="2" height="2">
        <image width="2" height="2" xlink:href="{}"/>
        <image width="2" height="2" xlink:href="data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='2'%20height='2'%3E%3Crect%20width='2'%20height='2'/%3E%3C/svg%3E"/>
    </svg>"#,
        child.0.display()
    );
    assert_eq!(decode(outer.as_bytes()).rgba8(), [0; 16]);
    let pattern = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2">
        <defs><pattern id="tile" width="100" height="100" patternUnits="userSpaceOnUse" patternTransform="scale(10)"><rect width="2" height="2"/></pattern></defs>
        <rect width="2" height="2" fill="url(#tile)"/>
    </svg>"#;
    let limits = DecodeLimits {
        max_alloc_bytes: 1024,
        ..Default::default()
    };
    assert!(matches!(
        decode_bytes(pattern, None, &limits, &CancelToken::new()),
        Err(DecodeError::LimitExceeded)
    ));
}

#[test]
fn svg_pattern_budget_applies_to_masks_and_filter_images() {
    let limits = DecodeLimits {
        max_alloc_bytes: 2048,
        ..Default::default()
    };
    for (defs, attribute) in [
        (
            r#"<mask id="m"><rect width="2" height="2" fill="url(#tile)"/></mask>"#,
            "mask",
        ),
        (
            r#"<mask id="nested"><rect width="2" height="2" fill="url(#tile)"/></mask><mask id="m" mask="url(#nested)"><rect width="2" height="2" fill="white"/></mask>"#,
            "mask",
        ),
        (
            r##"<rect id="r" width="2" height="2" fill="url(#tile)"/><filter id="m"><feImage xlink:href="#r"/></filter>"##,
            "filter",
        ),
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="20" viewBox="0 0 2 2">
            <defs><pattern id="tile" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="2" height="2"/></pattern>{defs}</defs>
            <rect width="2" height="2" {attribute}="url(#m)"/>
        </svg>"#
        );
        assert!(
            matches!(
                decode_bytes(svg.as_bytes(), None, &limits, &CancelToken::new()),
                Err(DecodeError::LimitExceeded)
            ),
            "{defs}"
        );
    }
}

#[test]
fn straight_alpha_rounds_clamps_and_preserves_opaque_pixels() {
    let mut pixels = [
        255, 0, 130, 0, 100, 50, 25, 128, 1, 2, 3, 255, 100, 101, 99, 100,
    ];
    crate::decode::unpremultiply(&mut pixels, &CancelToken::new()).unwrap();
    assert_eq!(
        pixels,
        [
            0, 0, 0, 0, 199, 100, 50, 128, 1, 2, 3, 255, 255, 255, 252, 100
        ]
    );
}

#[test]
fn decode_pool_loads_and_caches_svg_avif_and_jxl_by_content() {
    let pool = DecodePool::new(Default::default()).unwrap();
    for (format, bytes) in [
        (ImageFormat::Svg, SVG),
        (ImageFormat::Avif, crate::avif::SAMPLE),
        (ImageFormat::Jxl, crate::jxl::SAMPLE),
    ] {
        let file = Sample::new("jpg", bytes);
        for expected_hit in [false, true] {
            let id = pool.submit(file.0.clone(), CancelToken::new());
            let Some(DecodeEvent::Ready {
                request_id,
                image,
                from_cache,
                ..
            }) = pool.recv()
            else {
                panic!("failed decoding {format:?}")
            };
            assert_eq!(request_id, id);
            assert_eq!(from_cache, expected_hit);
            assert_eq!(image.format(), format);
            assert_eq!((image.width(), image.height()), (2, 2));
            if format == ImageFormat::Svg {
                assert_eq!(image.rgba8(), [255, 255, 255, 128].repeat(4));
            } else {
                for pixel in image.rgba8().as_chunks::<4>().0 {
                    assert!(
                        pixel[0] > 230 && pixel[1] < 25 && pixel[2] < 25 && pixel[3] == 255,
                        "{pixel:?}"
                    );
                }
            }
        }
    }
    pool.shutdown();
}

#[test]
fn optional_formats_do_not_expand_default_directory_support() {
    for (ext, format) in [
        ("heic", ImageFormat::Heic),
        ("HeIf", ImageFormat::Heic),
        ("HIF", ImageFormat::Heic),
        ("dng", ImageFormat::Raw),
        ("Cr2", ImageFormat::Raw),
        ("cr3", ImageFormat::Raw),
        ("NEF", ImageFormat::Raw),
        ("arw", ImageFormat::Raw),
        ("orf", ImageFormat::Raw),
        ("raf", ImageFormat::Raw),
        ("rw2", ImageFormat::Raw),
    ] {
        assert_eq!(ImageFormat::from_extension(ext), Some(format));
        assert!(!viewrs_core::is_supported_image_extension(ext));
    }
}

#[cfg(not(feature = "heic"))]
#[test]
fn heif_brands_are_gated_without_masking_avif() {
    let limits = DecodeLimits::default();
    let cancel = CancelToken::new();
    for major in ["heic", "heix", "mif1", "msf1", "hevc", "hevx"] {
        let bytes = format!("\0\0\0\u{10}ftyp{major}0000");
        assert!(matches!(
            decode_media_bytes(bytes.as_bytes(), None, &limits, &cancel),
            Err(DecodeError::FeatureDisabled(ImageFormat::Heic))
        ));
    }
    for bytes in [b"\0\0\0\x14ftypavif0000mif1", b"\0\0\0\x14ftypmif10000avif"] {
        assert_eq!(
            crate::decode::detect_format(bytes, None, &limits, &cancel).unwrap(),
            ImageFormat::Avif
        );
    }
}

#[cfg(not(feature = "raw"))]
#[test]
fn camera_tiff_aliases_are_gated_while_real_tiffs_decode() {
    let bytes = encode(solid([10, 20, 30, 255]).into(), Format::Tiff);
    let limits = DecodeLimits::default();
    let cancel = CancelToken::new();
    for ext in ["dng", "CR2", "nef", "arw", "cr3", "raf", "orf", "rw2"] {
        let sample = Sample::new(ext, &bytes);
        assert!(matches!(
            decode_path(&sample.0, &limits, &cancel),
            Err(DecodeError::FeatureDisabled(ImageFormat::Raw))
        ));
    }
    let cr3 = Sample::new("cr3", b"\0\0\0\x14ftypcrx 0000mif1");
    assert!(matches!(
        decode_path(&cr3.0, &limits, &cancel),
        Err(DecodeError::FeatureDisabled(ImageFormat::Raw))
    ));
    for ext in ["tif", "tiff"] {
        let sample = Sample::new(ext, &bytes);
        assert_eq!(
            decode_path(&sample.0, &limits, &cancel).unwrap().format(),
            ImageFormat::Tiff
        );
    }
}
