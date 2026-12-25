use viewrs_annotate::{
    AnnotateError, AnnotationDocument, AnnotationKind::*, AnnotationStyle, RasterFontRef,
    composite_annotations, layout_annotation_text,
};
use viewrs_core::{CancelToken, ImagePoint, ImageRect, ImageSize, RgbaBuffer};

fn p(x: f64, y: f64) -> ImagePoint {
    ImagePoint { x, y }
}
fn rect() -> ImageRect {
    ImageRect {
        min: p(4.0, 4.0),
        max: p(28.0, 28.0),
    }
}
fn image(color: [u8; 4]) -> Result<RgbaBuffer, viewrs_core::PixelError> {
    RgbaBuffer::new_filled(
        ImageSize {
            width: 32,
            height: 32,
        },
        color,
    )
}
fn pixel(image: &RgbaBuffer, x: usize, y: usize) -> [u8; 4] {
    image.as_bytes().as_chunks::<4>().0[y * 32 + x]
}

fn document(kind: viewrs_annotate::AnnotationKind) -> Result<AnnotationDocument, AnnotateError> {
    let mut doc = AnnotationDocument::default();
    doc.add(
        kind,
        AnnotationStyle {
            stroke: [255, 0, 0, 255],
            fill: Some([0, 255, 0, 255]),
            stroke_width: 2.0,
            opacity: 1.0,
        },
    )?;
    Ok(doc)
}

#[test]
fn shapes_and_paths_cover_expected_pixels() {
    let start = p(4.0, 16.0);
    let end = p(28.0, 16.0);
    let green = [0, 255, 0, 255];
    let red = [255, 0, 0, 255];
    for (kind, x, y, color) in [
        (Rect(rect()), 5, 5, green),
        (
            RoundedRect {
                rect: rect(),
                corner_radius: 8.0,
            },
            16,
            16,
            green,
        ),
        (Ellipse(rect()), 16, 16, green),
        (Line { start, end }, 16, 16, red),
        (Arrow { start, end }, 20, 12, red),
        (
            Freehand {
                points: vec![start, p(16.0, 8.0), end],
            },
            16,
            8,
            red,
        ),
        (
            Freehand {
                points: vec![p(12.5, 12.5)],
            },
            12,
            12,
            red,
        ),
    ] {
        let doc = document(kind).unwrap();
        let result =
            composite_annotations(&image([0; 4]).unwrap(), &doc, &[], &CancelToken::new()).unwrap();
        let value = pixel(&result, x, y);
        assert_eq!(&value[..3], &color[..3]);
        assert!(value[3] > 128);
        assert_eq!(pixel(&result, 0, 0), [0; 4]);
        if matches!(doc.annotations()[0].kind, RoundedRect { .. } | Ellipse(_)) {
            assert_eq!(pixel(&result, 4, 4), [0; 4]);
        }
    }
}

#[test]
fn highlighter_preserves_straight_alpha_and_untouched_hidden_colors() {
    let mut base = image([0, 0, 255, 128]).unwrap();
    base.as_bytes_mut()[..8].copy_from_slice(&[87, 50, 19, 0, 49, 18, 97, 1]);
    let original = base.clone();
    let doc = document(Highlighter {
        points: vec![p(4.0, 16.0), p(28.0, 16.0)],
    })
    .unwrap();
    let output = composite_annotations(&base, &doc, &[], &CancelToken::new()).unwrap();
    assert_eq!(base, original);
    assert_eq!(output.as_bytes()[..8], original.as_bytes()[..8]);
    for (actual, expected) in pixel(&output, 16, 16).into_iter().zip([170, 0, 85, 192]) {
        assert!(actual.abs_diff(expected) <= 1);
    }
    let empty = composite_annotations(
        &base,
        &AnnotationDocument::default(),
        &[],
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(empty, original);
}

// 测试字体仅含空的 .notdef 和一个 500 × 700 的矩形轮廓，字面高 1000，步进 600。
fn font(ch: u8) -> RasterFontRef {
    fn words(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }
    let mut head = vec![0; 54];
    head[0..2].copy_from_slice(&1u16.to_be_bytes());
    head[12..16].copy_from_slice(&0x5f0f3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = words(&[1, 0, 800, (-200i16) as u16]);
    hhea.resize(36, 0);
    hhea[35] = 2;
    let mut cmap = words(&[0, 1, 0, 0, 0, 12, 0, 262, 0]);
    cmap.resize(274, 0);
    cmap[18 + ch as usize] = 1;
    let mut glyf = words(&[1, 0, 0, 500, 700, 3, 0]);
    glyf.extend([1, 1, 1, 1]);
    glyf.extend(words(&[0, 500, 0, (-500i16) as u16, 0, 0, 700, 0]));
    let tables = [
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[600, 0, 600, 0])),
        (b"loca", words(&[0, 0, 17])),
        (
            b"maxp",
            words(&[1, 0, 2, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    let mut bytes = words(&[1, 0, 7, 64, 2, 48]);
    bytes.resize(12 + 16 * tables.len(), 0);
    for (i, (name, data)) in tables.into_iter().enumerate() {
        let offset = bytes.len() as u32;
        let entry = 12 + i * 16;
        bytes[entry..entry + 4].copy_from_slice(name);
        bytes[entry + 8..entry + 12].copy_from_slice(&offset.to_be_bytes());
        bytes[entry + 12..entry + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    RasterFontRef {
        bytes: bytes.into(),
        face_index: 0,
    }
}

fn text(text: &str, font_size: f64) -> Result<AnnotationDocument, AnnotateError> {
    let mut doc = AnnotationDocument::default();
    doc.add(
        TextBox {
            rect: ImageRect {
                min: p(4.0, 4.0),
                max: p(14.0, 27.0),
            },
            text: text.into(),
            font_size,
        },
        AnnotationStyle {
            stroke: [255; 4],
            ..Default::default()
        },
    )?;
    Ok(doc)
}

#[test]
fn text_wraps_falls_back_and_clips_and_callouts_center_the_number() {
    let fonts = [font(b'A'), font(b'1')];
    let token = CancelToken::new();
    let base = image([0; 4]).unwrap();
    let result =
        composite_annotations(&base, &text("A1\r\nA", 10.0).unwrap(), &fonts, &token).unwrap();
    for y in [6, 16, 26] {
        assert_eq!(pixel(&result, 5, y), [255; 4]);
    }
    assert_eq!(pixel(&result, 5, 27), [0; 4]);
    assert_eq!(pixel(&result, 10, 6), [0; 4]);
    let doc = document(Callout {
        center: p(16.0, 16.0),
        radius: 12.0,
        number: 0,
    })
    .unwrap();
    let result = composite_annotations(&base, &doc, &fonts, &token).unwrap();
    assert_eq!(pixel(&result, 16, 16), [255, 0, 0, 255]);
    assert_eq!(pixel(&result, 7, 16), [0, 255, 0, 255]);
}

#[test]
fn invalid_fonts_missing_glyphs_oversized_text_and_cancel_are_errors() {
    let base = image([0; 4]).unwrap();
    let token = CancelToken::new();
    let doc = text("A", 10.0).unwrap();
    let bad = RasterFontRef {
        bytes: vec![0; 4].into(),
        face_index: 0,
    };
    assert_eq!(
        composite_annotations(&base, &doc, &[bad], &token),
        Err(AnnotateError::InvalidFont)
    );
    assert_eq!(
        composite_annotations(&base, &doc, &[font(b'1')], &token),
        Err(AnnotateError::MissingGlyph('A'))
    );
    assert_eq!(
        composite_annotations(&base, &text("A", f64::MAX).unwrap(), &[font(b'A')], &token),
        Err(AnnotateError::InvalidGeometry)
    );
    let huge = document(Callout {
        center: p(16.0, 16.0),
        radius: 10_000.0,
        number: 1,
    })
    .unwrap();
    assert_eq!(
        composite_annotations(&base, &huge, &[font(b'1')], &token),
        Err(AnnotateError::InvalidGeometry)
    );
    token.cancel();
    assert_eq!(
        composite_annotations(&base, &doc, &[], &token),
        Err(AnnotateError::Cancelled)
    );
}

#[test]
fn highlighter_opacity_scales_the_capped_ink_alpha() {
    let base = image([0; 4]).unwrap();
    for (alpha, opacity, expected) in [
        (255, 1.0, 128),
        (255, 0.75, 96),
        (64, 1.0, 64),
        (64, 0.75, 48),
    ] {
        let mut doc = AnnotationDocument::default();
        doc.add(
            Highlighter {
                points: vec![p(4.0, 16.0), p(28.0, 16.0)],
            },
            AnnotationStyle {
                stroke: [255, 0, 0, alpha],
                stroke_width: 2.0,
                opacity,
                fill: None,
            },
        )
        .unwrap();
        let result = composite_annotations(&base, &doc, &[], &CancelToken::new()).unwrap();
        assert_eq!(pixel(&result, 16, 16), [255, 0, 0, expected]);
    }
}

#[test]
fn layout_uses_original_font_indices_and_shared_wrap_baselines() {
    let token = CancelToken::new();
    let fonts = [
        RasterFontRef {
            bytes: vec![0; 4].into(),
            face_index: 0,
        },
        font(b'A'),
        font(b'1'),
    ];
    let doc = text("A1\r\nA", 10.0).unwrap();
    let kind = &doc.annotations()[0].kind;
    let glyphs = layout_annotation_text(kind, &fonts, &token).unwrap();
    assert_eq!(
        glyphs
            .iter()
            .map(|g| (g.character, g.font_index, g.baseline, g.em_size))
            .collect::<Vec<_>>(),
        [
            ('A', 1, p(4.0, 12.0), 10.0),
            ('1', 2, p(4.0, 22.0), 10.0),
            ('A', 1, p(4.0, 32.0), 10.0)
        ]
    );
    let digits = layout_annotation_text(
        &Callout {
            center: p(16.0, 16.0),
            number: 11,
            radius: 12.0,
        },
        &fonts,
        &token,
    )
    .unwrap();
    assert_eq!(digits.len(), 2);
    assert!(digits[0].baseline.x < 16.0 && digits[1].baseline.x > 16.0);
    assert_eq!(digits[0].baseline.y, digits[1].baseline.y);
    assert_eq!(
        layout_annotation_text(kind, &fonts[..2], &token),
        Err(AnnotateError::MissingGlyph('1'))
    );
    token.cancel();
    assert_eq!(
        layout_annotation_text(kind, &fonts, &token),
        Err(AnnotateError::Cancelled)
    );
}
