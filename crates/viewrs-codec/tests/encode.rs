use viewrs_codec::{
    AlphaFlattenColor, CancelToken, DecodeLimits, EncodeError, ExifPolicy,
    ExifWriteStatus::*,
    ExportFormat::{self, *},
    ExportOptions, ImageFormat, decode_bytes, encode_to_bytes,
};
use viewrs_core::{ImageSize, RgbaBuffer};

const JPEG: ExportFormat = Jpeg { quality: 100 };

#[test]
fn all_formats_round_trip_with_alpha_or_explicit_background() {
    let token = CancelToken::new();
    let color = [200, 100, 50, 128];
    let image = RgbaBuffer::new_filled(
        ImageSize {
            width: 17,
            height: 9,
        },
        color,
    )
    .unwrap();
    for (format, expected) in [
        (Png, ImageFormat::Png),
        (JPEG, ImageFormat::Jpeg),
        (WebPLossless, ImageFormat::WebP),
        (Bmp, ImageFormat::Bmp),
        (Tiff, ImageFormat::Tiff),
        (Qoi, ImageFormat::Qoi),
        (Tga, ImageFormat::Tga),
    ] {
        let options = ExportOptions {
            format,
            alpha_flatten: AlphaFlattenColor([20, 60, 90]),
            ..Default::default()
        };
        let encoded = encode_to_bytes(&image, &options, &token).unwrap();
        assert_eq!(encoded.outcome.bytes_written, encoded.bytes.len());
        assert_eq!(encoded.outcome.exif_status, Stripped);
        let result = decode_bytes(
            &encoded.bytes,
            Some(expected),
            &DecodeLimits::default(),
            &token,
        )
        .unwrap();
        assert_eq!(result.format(), expected);
        assert_eq!(result.size(), image.size());
        let flat = [110, 80, 70, 255];
        for &pixel in result.rgba8().as_chunks::<4>().0 {
            if format == JPEG {
                assert!(pixel.iter().zip(flat).all(|(a, b)| a.abs_diff(b) <= 3));
            } else {
                assert_eq!(
                    pixel,
                    if format == Bmp { flat } else { color },
                    "{format:?}"
                );
            }
        }
    }
}

#[test]
fn quality_limits_dimensions_and_cancellation() {
    let mut image = RgbaBuffer::new_filled(
        ImageSize {
            width: 64,
            height: 64,
        },
        [255; 4],
    )
    .unwrap();
    for (i, px) in image
        .as_bytes_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        px[0] = (i * 13) as u8;
        px[1] = (i * 31) as u8;
        px[2] = (i * 11) as u8;
    }
    let token = CancelToken::new();
    let jpeg = |quality| {
        encode_to_bytes(
            &image,
            &ExportOptions {
                format: Jpeg { quality },
                ..Default::default()
            },
            &token,
        )
    };
    assert!(jpeg(95).unwrap().bytes.len() > jpeg(10).unwrap().bytes.len());
    for q in [0, 101, 255] {
        assert!(matches!(jpeg(q), Err(EncodeError::InvalidQuality)));
    }
    for (format, width) in [(WebPLossless, 16385), (JPEG, 65536), (Tga, 65536)] {
        let wide = RgbaBuffer::new_filled(ImageSize { width, height: 1 }, [0; 4]).unwrap();
        assert!(matches!(
            encode_to_bytes(
                &wide,
                &ExportOptions {
                    format,
                    ..Default::default()
                },
                &token
            ),
            Err(EncodeError::InvalidDimensions)
        ));
    }
    token.cancel();
    assert!(matches!(jpeg(90), Err(EncodeError::Cancelled)));
}

const LE: &[u8] = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
const BE: &[u8] = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x08\0\0\0\0\0\0";

fn preserve(
    format: ExportFormat,
    raw_exif: Option<Vec<u8>>,
) -> Result<viewrs_codec::EncodedExport, EncodeError> {
    let image = RgbaBuffer::new_filled(
        ImageSize {
            width: 3,
            height: 2,
        },
        [25; 4],
    )
    .map_err(|_| EncodeError::AllocationFailed)?;
    encode_to_bytes(
        &image,
        &ExportOptions {
            format,
            raw_exif,
            exif_policy: ExifPolicy::PreserveNormalized,
            ..Default::default()
        },
        &CancelToken::new(),
    )
}

#[test]
fn both_byte_orders_and_no_orientation_are_preserved() {
    let mut no_tag = LE.to_vec();
    no_tag[10] = 0x00;
    for format in [JPEG, Png, WebPLossless] {
        for (data, position) in [(LE, Some(18)), (BE, Some(19)), (no_tag.as_slice(), None)] {
            let encoded = preserve(format, Some(data.to_vec())).unwrap();
            assert_eq!(encoded.outcome.exif_status, PreservedNormalized);
            assert!(encoded.outcome.exif_preserved);
            let decoded = decode_bytes(
                &encoded.bytes,
                None,
                &DecodeLimits::default(),
                &CancelToken::new(),
            )
            .unwrap();
            let mut normalized = data.to_vec();
            if let Some(pos) = position {
                normalized[pos] = 1;
            }
            assert_eq!(
                decoded.raw_exif(),
                Some(normalized.as_slice()),
                "{format:?}"
            );
            assert_eq!((decoded.width(), decoded.height()), (3, 2));
        }
    }
}

#[test]
fn unsupported_absent_malformed_and_oversized_exif_have_distinct_outcomes() {
    for format in [Bmp, Tiff, Qoi, Tga] {
        let encoded = preserve(format, Some(LE.to_vec())).unwrap();
        assert!(!encoded.outcome.exif_preserved);
        assert_eq!(encoded.outcome.exif_status, SkippedUnsupportedFormat);
    }
    assert_eq!(
        preserve(Png, None).unwrap().outcome.exif_status,
        NoSourceExif
    );
    let mut bad = vec![
        Vec::new(),
        LE[..10].to_vec(),
        LE[..25].to_vec(),
        b"invalid".to_vec(),
    ];
    for (offset, v) in [(4, 255), (12, 4), (14, 2), (18, 9), (22, 8)] {
        let mut data = LE.to_vec();
        data[offset] = v;
        bad.push(data);
    }
    for raw in bad {
        let encoded = preserve(JPEG, Some(raw)).unwrap();
        assert_eq!(encoded.outcome.exif_status, FallbackStrippedMalformed);
        assert!(!encoded.outcome.exif_preserved);
        assert!(
            decode_bytes(
                &encoded.bytes,
                None,
                &DecodeLimits::default(),
                &CancelToken::new()
            )
            .unwrap()
            .raw_exif()
            .is_none()
        );
    }
    let mut exif = LE.to_vec();
    exif.resize(65_527, 0);
    assert_eq!(
        preserve(JPEG, Some(exif.clone()))
            .unwrap()
            .outcome
            .exif_status,
        PreservedNormalized
    );
    exif.push(0);
    assert_eq!(
        preserve(JPEG, Some(exif)).unwrap().outcome.exif_status,
        FallbackStrippedTooLarge
    );
}

#[test]
fn large_multi_write_and_seek_outputs_are_complete() {
    let token = CancelToken::new();
    let size = ImageSize {
        width: 257,
        height: 128,
    };
    let pixels = (0..size.width * size.height)
        .flat_map(|i| i.wrapping_mul(0x9e37_79b9).to_le_bytes())
        .collect();
    let source = RgbaBuffer::new(size, pixels).unwrap();
    for format in [Qoi, Tiff, WebPLossless] {
        let export = encode_to_bytes(
            &source,
            &ExportOptions {
                format,
                ..Default::default()
            },
            &token,
        )
        .unwrap();
        let image = decode_bytes(&export.bytes, None, &DecodeLimits::default(), &token).unwrap();
        assert_eq!(image.size(), size);
        assert!(image.rgba8() == source.as_bytes(), "{format:?}");
        if format != WebPLossless {
            assert!(export.bytes.len() > 64 * 1024);
        }
    }
}

#[test]
fn external_exif_values_must_not_overlap_ifd_structures() {
    let mut raw = LE.to_vec();
    raw[10..22].copy_from_slice(&[0x0e, 1, 2, 0, 8, 0, 0, 0, 8, 0, 0, 0]);
    assert_eq!(
        preserve(JPEG, Some(raw.clone()))
            .unwrap()
            .outcome
            .exif_status,
        FallbackStrippedMalformed
    );

    // IFD0 [8,38)，描述 [38,46)，Exif 子目录 [46,64)。
    raw[8] = 2;
    raw[18] = 38;
    raw.splice(22..22, [0x69, 0x87, 4, 0, 1, 0, 0, 0, 46, 0, 0, 0]);
    raw.extend(b"example\0");
    raw.extend([
        1, 0, 0x00, 0x90, 7, 0, 4, 0, 0, 0, b'0', b'2', b'3', b'2', 0, 0, 0, 0,
    ]);
    let valid = preserve(JPEG, Some(raw.clone())).unwrap();
    assert_eq!(valid.outcome.exif_status, PreservedNormalized);
    let decoded = decode_bytes(
        &valid.bytes,
        None,
        &DecodeLimits::default(),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(decoded.raw_exif(), Some(raw.as_slice()));
    for start in [36, 40, 46, 56] {
        raw[18] = start;
        let invalid = preserve(JPEG, Some(raw.clone())).unwrap();
        assert_eq!(invalid.outcome.exif_status, FallbackStrippedMalformed);
        assert!(!invalid.outcome.exif_preserved);
    }
}
