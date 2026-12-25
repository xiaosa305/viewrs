use viewrs_annotate::{
    AnnotateError, AnnotationDocument as Doc, AnnotationKind::*, AnnotationStyle as Style,
    GeometryTransform::*, HandleKind::*, apply_handle_drag, handles, hit_test, hit_test_handle,
    transform_annotations, transform_annotations_with_cancel, translate,
};
use viewrs_core::{CancelToken, ImagePoint, ImageRect, ImageSize, PixelRect};

fn p(x: f64, y: f64) -> ImagePoint {
    ImagePoint { x, y }
}
fn rect() -> ImageRect {
    ImageRect {
        min: p(0., 0.),
        max: p(20., 10.),
    }
}
fn size(width: u32, height: u32) -> ImageSize {
    ImageSize { width, height }
}

#[test]
fn crop_preserves_in_bounds_transparent_strokes_without_making_them_selectable()
-> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let style = Style {
        stroke: [255, 0, 0, 0],
        ..Default::default()
    };
    let inside = doc.add(
        Line {
            start: p(1., 5.),
            end: p(19., 5.),
        },
        style,
    )?;
    doc.add(
        Line {
            start: p(1., 15.),
            end: p(19., 15.),
        },
        style,
    )?;
    assert_eq!(hit_test(&doc, p(10., 5.), 0.), None);
    transform_annotations(
        &mut doc,
        Crop(PixelRect {
            x: 0,
            y: 0,
            width: 20,
            height: 10,
        }),
    )?;
    assert_eq!(doc.annotations().len(), 1);
    assert_eq!(doc.annotations()[0].id, inside);
    assert_eq!(doc.annotations()[0].style, style);
    assert_eq!(hit_test(&doc, p(10., 5.), 0.), None);
    Ok(())
}

#[test]
fn topmost_shape_hit_respects_outline_holes_and_rounded_corners() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let base = doc.add(
        Rect(rect()),
        Style {
            fill: Some([255; 4]),
            ..Default::default()
        },
    )?;
    let rounded = doc.add(
        RoundedRect {
            rect: rect(),
            corner_radius: 4.,
        },
        Style::default(),
    )?;
    let ellipse = doc.add(Ellipse(rect()), Style::default())?;
    assert_eq!(hit_test(&doc, p(0., 0.), 0.), Some(base));
    assert_eq!(hit_test(&doc, p(10., 5.), 0.), Some(base));
    assert_eq!(hit_test(&doc, p(4., 0.), 0.), Some(rounded));
    assert_eq!(hit_test(&doc, p(20., 5.), 0.), Some(ellipse));
    assert_eq!(hit_test(&doc, p(16., 9.), 0.), Some(ellipse));
    assert_eq!(hit_test(&doc, p(10., -1.), 0.), None);
    assert_eq!(hit_test(&doc, p(10., -1.), 0.5), Some(ellipse));
    assert_eq!(hit_test(&doc, p(0., 0.), f64::NAN), None);
    Ok(())
}

#[test]
fn stroke_arrow_text_and_callout_hits_and_handles() -> Result<(), AnnotateError> {
    let start = p(0., 0.);
    let end = p(20., 0.);
    for (kind, hit, count, handle, target) in [
        (Line { start, end }, p(10., 0.), 2, Start, p(1., 2.)),
        (Arrow { start, end }, p(14., 3.), 2, End, p(9., 5.)),
        (
            Freehand {
                points: vec![start, end],
            },
            p(10., 0.),
            8,
            Right,
            p(30., 0.),
        ),
        (
            Highlighter {
                points: vec![start],
            },
            start,
            8,
            BottomRight,
            p(5., 5.),
        ),
        (
            TextBox {
                rect: rect(),
                font_size: 8.,
                text: "abc".into(),
            },
            p(5., 4.),
            8,
            Bottom,
            p(10., 20.),
        ),
        (
            Callout {
                center: start,
                radius: 4.,
                number: 0,
            },
            start,
            2,
            Radius,
            p(6., 0.),
        ),
    ] {
        let mut doc = Doc::default();
        let id = doc.add(kind, Style::default())?;
        assert_eq!(hit_test(&doc, hit, 0.), Some(id));
        let mut item = doc.annotations()[0].clone();
        assert_eq!(handles(&item).len(), count);
        apply_handle_drag(&mut item, handle, target)?;
        assert!(
            handles(&item)
                .iter()
                .any(|h| h.point == target && h.kind == handle)
        );
        translate(&mut item, 3., 4.)?;
        assert!(hit_test_handle(&item, p(target.x + 3., target.y + 4.), 0.).is_some());
        let before = item.clone();
        assert!(apply_handle_drag(&mut item, handle, p(f64::NAN, 0.)).is_err());
        assert!(translate(&mut item, f64::INFINITY, 0.).is_err());
        assert_eq!(item, before);
    }
    Ok(())
}

#[test]
fn dragging_across_opposite_corner_normalizes_and_caps_radius() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    doc.add(
        RoundedRect {
            rect: rect(),
            corner_radius: 5.,
        },
        Style::default(),
    )?;
    let mut item = doc.annotations()[0].clone();
    assert_eq!(
        hit_test_handle(&item, p(0.1, 0.1), 1.).map(|h| h.kind),
        Some(TopLeft)
    );
    apply_handle_drag(&mut item, TopLeft, p(23., 14.))?;
    assert_eq!(
        item.kind,
        RoundedRect {
            rect: ImageRect {
                min: p(20., 10.),
                max: p(23., 14.)
            },
            corner_radius: 1.5
        }
    );
    Ok(())
}

#[test]
fn crop_keeps_crossings_wide_parallel_strokes_and_arrow_wings() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let mut line = |y, stroke_width| {
        doc.add(
            Line {
                start: p(0., y),
                end: p(30., y),
            },
            Style {
                stroke_width,
                ..Default::default()
            },
        )
    };
    let across = line(15., 1.)?;
    let grazing = line(9., 4.)?;
    line(6., 4.)?;
    let arrow = doc.add(
        Arrow {
            start: p(0., 8.),
            end: p(21., 8.),
        },
        Style::default(),
    )?;
    doc.add(
        Rect(ImageRect {
            min: p(0., 0.),
            max: p(40., 40.),
        }),
        Style::default(),
    )?;
    let partial = doc.add(
        Ellipse(ImageRect {
            min: p(15., 15.),
            max: p(25., 25.),
        }),
        Style::default(),
    )?;
    transform_annotations(
        &mut doc,
        Crop(PixelRect {
            x: 10,
            y: 10,
            width: 10,
            height: 10,
        }),
    )?;
    assert_eq!(
        doc.annotations().iter().map(|a| a.id).collect::<Vec<_>>(),
        [across, grazing, arrow, partial]
    );
    assert_eq!(
        doc.annotations()[0].kind,
        Line {
            start: p(-10., 5.),
            end: p(20., 5.)
        }
    );
    assert_eq!(
        doc.annotations()[3].kind,
        Ellipse(ImageRect {
            min: p(5., 5.),
            max: p(15., 15.)
        })
    );
    Ok(())
}

#[test]
fn rotations_and_flips_normalize_rectangles_and_keep_text_upright() -> Result<(), AnnotateError> {
    let s = size(30, 40);
    for (transform, min, max) in [
        (RotateCw90(s), p(30., 0.), p(40., 20.)),
        (RotateCcw90(s), p(0., 10.), p(10., 30.)),
        (Rotate180(s), p(10., 30.), p(30., 40.)),
        (FlipHorizontal(s), p(10., 0.), p(30., 10.)),
        (FlipVertical(s), p(0., 30.), p(20., 40.)),
    ] {
        let mut doc = Doc::default();
        doc.add(
            TextBox {
                rect: rect(),
                text: "AB".into(),
                font_size: 9.,
            },
            Style::default(),
        )?;
        transform_annotations(&mut doc, transform)?;
        assert_eq!(
            doc.annotations()[0].kind,
            TextBox {
                rect: ImageRect { min, max },
                text: "AB".into(),
                font_size: 9.
            }
        );
    }
    Ok(())
}

#[test]
fn resize_scales_dimensions_with_floor_and_corner_cap() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    for kind in [
        RoundedRect {
            rect: rect(),
            corner_radius: 4.,
        },
        TextBox {
            rect: rect(),
            font_size: 10.,
            text: "a".into(),
        },
        Callout {
            center: p(3., 4.),
            radius: 2.,
            number: 0,
        },
        Freehand {
            points: vec![p(1., 2.)],
        },
    ] {
        doc.add(kind, Style::default())?;
    }
    transform_annotations(
        &mut doc,
        Resize {
            from: size(20, 10),
            to: size(80, 10),
        },
    )?;
    assert!(doc.annotations().iter().all(|a| a.style.stroke_width == 2.));
    assert!(matches!(
        doc.annotations()[0].kind,
        RoundedRect {
            corner_radius: 5.,
            ..
        }
    ));
    assert!(matches!(
        doc.annotations()[1].kind,
        TextBox { font_size: 20., .. }
    ));
    assert_eq!(
        doc.annotations()[2].kind,
        Callout {
            center: p(12., 4.),
            radius: 4.,
            number: 1
        }
    );
    assert_eq!(
        doc.annotations()[3].kind,
        Freehand {
            points: vec![p(4., 2.)]
        }
    );
    transform_annotations(
        &mut doc,
        Resize {
            from: size(1000, 1000),
            to: size(1, 1),
        },
    )?;
    assert!(
        doc.annotations()
            .iter()
            .all(|a| a.style.stroke_width == 0.1)
    );
    assert!(
        matches!(doc.annotations()[0].kind, RoundedRect { corner_radius, .. } if corner_radius > 0. && corner_radius <= 0.005)
    );
    assert!(matches!(
        doc.annotations()[1].kind,
        TextBox { font_size: 0.1, .. }
    ));
    assert!(matches!(
        doc.annotations()[2].kind,
        Callout { radius: 0.1, .. }
    ));
    Ok(())
}

#[test]
fn invalid_or_cancelled_transform_never_publishes_partial_results() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    doc.add(Rect(rect()), Style::default())?;
    doc.add(
        Freehand {
            points: vec![p(f64::MAX, 1.)],
        },
        Style::default(),
    )?;
    let original = doc.clone();
    let transform = Resize {
        from: size(1, 1),
        to: size(2, 2),
    };
    assert_eq!(
        transform_annotations(&mut doc, transform),
        Err(AnnotateError::InvalidGeometry)
    );
    assert_eq!(doc, original);
    let token = CancelToken::new();
    token.cancel();
    assert_eq!(
        transform_annotations_with_cancel(&mut doc, transform, &token),
        Err(AnnotateError::Cancelled)
    );
    assert_eq!(doc, original);
    Ok(())
}
