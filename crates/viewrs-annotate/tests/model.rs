use viewrs_annotate::{AnnotateError, AnnotationDocument, AnnotationKind::*, AnnotationStyle};
use viewrs_core::{ImagePoint, ImageRect};

#[test]
fn nine_kinds_keep_order_and_assign_ids_and_callout_numbers() -> Result<(), AnnotateError> {
    let mut doc = AnnotationDocument::default();
    let start = ImagePoint { x: 1.0, y: 2.0 };
    let end = ImagePoint { x: 10.0, y: 12.0 };
    let rect = ImageRect {
        min: start,
        max: end,
    };
    let badge = Callout {
        center: start,
        radius: 4.0,
        number: 99,
    };
    for (index, kind) in [
        Rect(rect),
        RoundedRect {
            rect,
            corner_radius: 3.0,
        },
        Ellipse(rect),
        Line { start, end },
        Arrow { start, end },
        Freehand {
            points: vec![start],
        },
        Highlighter {
            points: vec![start, end],
        },
        TextBox {
            rect,
            text: "第一行\n第二行".into(),
            font_size: 5.0,
        },
        badge.clone(),
        badge,
    ]
    .into_iter()
    .enumerate()
    {
        let id = doc.add(kind, AnnotationStyle::default())?;
        assert_eq!(id.0, (index + 1) as u64);
        assert_eq!(doc.annotations()[index].id, id);
    }
    assert!(matches!(
        doc.annotations()[8].kind,
        Callout { number: 1, .. }
    ));
    assert!(matches!(
        doc.annotations()[9].kind,
        Callout { number: 2, .. }
    ));
    assert_eq!(doc.next_callout_number(), 3);
    Ok(())
}

#[test]
fn invalid_inputs_do_not_consume_identifiers_or_numbers() {
    let mut doc = AnnotationDocument::default();
    let p = ImagePoint { x: 0.0, y: 0.0 };
    for kind in [
        Freehand { points: vec![] },
        Highlighter {
            points: vec![ImagePoint {
                x: f64::INFINITY,
                y: 0.0,
            }],
        },
        Line { start: p, end: p },
        Callout {
            center: p,
            radius: -1.0,
            number: 7,
        },
    ] {
        assert_eq!(
            doc.add(kind, AnnotationStyle::default()),
            Err(AnnotateError::InvalidGeometry)
        );
    }
    for opacity in [f64::NAN, -0.1, 1.1] {
        let style = AnnotationStyle {
            opacity,
            ..Default::default()
        };
        assert_eq!(
            doc.add(Freehand { points: vec![p] }, style),
            Err(AnnotateError::InvalidGeometry)
        );
    }
    assert_eq!(doc, AnnotationDocument::default());
}
