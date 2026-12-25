use viewrs_annotate::{
    AnnotateCommand as Cmd, AnnotateError, AnnotationDocument as Doc, AnnotationId,
    AnnotationKind::{self, *},
    AnnotationStyle,
};
use viewrs_core::{Command, CommandStack, ExecuteOutcome, ImagePoint};

#[test]
fn merged_updates_charge_the_inactive_string_capacity() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let mut stack = CommandStack::default();
    let textbox = |capacity| {
        let mut text = String::with_capacity(capacity);
        text.push('A');
        let bytes = text.capacity();
        let kind = TextBox {
            rect: viewrs_core::ImageRect {
                min: ImagePoint { x: 0., y: 0. },
                max: ImagePoint { x: 10., y: 10. },
            },
            text,
            font_size: 10.,
        };
        (kind, bytes)
    };
    let (original, before) = textbox(42);
    doc.add(original, AnnotationStyle::default())?;
    let mut item = doc.annotations()[0].clone();
    item.kind = textbox(100).0;
    stack.execute(Cmd::update(item, Some(3)), &mut doc)?;
    let mut item = doc.annotations()[0].clone();
    let (last, after) = textbox(200);
    item.kind = last;
    stack.execute(Cmd::update(item, Some(3)), &mut doc)?;
    assert_eq!(stack.current_bytes(), before);
    stack.undo(&mut doc)?;
    assert_eq!(stack.current_bytes(), after);
    stack.redo(&mut doc)?;
    assert_eq!(stack.current_bytes(), before);
    Ok(())
}

fn badge() -> AnnotationKind {
    Callout {
        center: ImagePoint { x: 1.0, y: 2.0 },
        radius: 5.0,
        number: 0,
    }
}

#[test]
fn add_redo_reuses_identity_branch_reuses_only_number() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let mut stack = CommandStack::default();
    let add = || Cmd::add(badge(), AnnotationStyle::default());
    stack.execute(add(), &mut doc)?;
    stack.execute(add(), &mut doc)?;
    let second = doc.clone();
    assert!(stack.undo(&mut doc)?);
    assert_eq!(doc.next_callout_number(), 2);
    assert!(stack.redo(&mut doc)?);
    assert_eq!(doc, second);
    stack.undo(&mut doc)?;
    stack.execute(add(), &mut doc)?;
    assert!(!stack.can_redo());
    assert!(doc.annotations()[1].id.0 > second.annotations()[1].id.0);
    assert!(matches!(
        doc.annotations()[1].kind,
        Callout { number: 2, .. }
    ));
    assert_eq!(doc.next_callout_number(), 3);
    Ok(())
}

#[test]
fn only_same_object_and_explicit_group_merge() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    doc.add(badge(), AnnotationStyle::default())?;
    doc.add(badge(), AnnotationStyle::default())?;
    let original = doc.clone();
    let mut stack = CommandStack::default();
    let update = |doc: &mut Doc, stack: &mut CommandStack<Cmd>, index: usize, width, group| {
        let mut item = doc.annotations()[index].clone();
        item.style.stroke_width = width;
        stack.execute(Cmd::update(item, group), doc)
    };
    assert_eq!(
        update(&mut doc, &mut stack, 0, 2.0, Some(7))?,
        ExecuteOutcome::Recorded
    );
    assert_eq!(
        update(&mut doc, &mut stack, 0, 4.0, Some(7))?,
        ExecuteOutcome::Merged
    );
    stack.undo(&mut doc)?;
    assert_eq!(doc, original);
    stack.redo(&mut doc)?;
    assert_eq!(doc.annotations()[0].style.stroke_width, 4.0);
    for (i, group) in [(1, Some(7)), (1, Some(8)), (1, None), (1, None)] {
        assert_eq!(
            update(&mut doc, &mut stack, i, 3.0, group)?,
            ExecuteOutcome::Recorded
        );
    }
    Ok(())
}

#[test]
fn reorder_remove_and_replace_restore_order_counters_and_heap_usage() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let mut stack = CommandStack::default();
    let mut points = Vec::with_capacity(64);
    points.push(ImagePoint { x: 0.0, y: 0.0 });
    let bytes = points.capacity() * size_of::<ImagePoint>();
    let id = doc.add(Freehand { points }, AnnotationStyle::default())?;
    doc.add(badge(), AnnotationStyle::default())?;
    let original = doc.clone();
    stack.execute(Cmd::reorder(id, 1), &mut doc)?;
    assert_eq!(doc.annotations()[1].id, id);
    stack.execute(Cmd::remove(id), &mut doc)?;
    assert_eq!(stack.current_bytes(), bytes);
    assert_eq!(doc.annotations().len(), 1);
    stack.undo(&mut doc)?;
    assert_eq!(stack.current_bytes(), 0);
    stack.undo(&mut doc)?;
    assert_eq!(doc, original);
    stack.redo(&mut doc)?;
    stack.redo(&mut doc)?;
    let mut replacement = Doc::default();
    for _ in 0..4 {
        replacement.add(badge(), AnnotationStyle::default())?;
    }
    stack.execute(Cmd::replace_all(replacement.clone()), &mut doc)?;
    assert_eq!(doc, replacement);
    assert!(stack.current_bytes() > bytes);
    stack.undo(&mut doc)?;
    assert_eq!(doc.next_callout_number(), 2);
    stack.redo(&mut doc)?;
    assert_eq!(doc, replacement);
    stack.undo(&mut doc)?;
    stack.execute(Cmd::add(badge(), AnnotationStyle::default()), &mut doc)?;
    assert_eq!(doc.annotations()[1].id, AnnotationId(5));
    assert!(!stack.can_redo());
    Ok(())
}

#[test]
fn command_errors_preserve_both_sides_and_allow_retry() -> Result<(), AnnotateError> {
    let mut doc = Doc::default();
    let mut remove = Cmd::remove(AnnotationId(1));
    assert_eq!(remove.apply(&mut doc), Err(AnnotateError::NotFound));
    let id = doc.add(badge(), AnnotationStyle::default())?;
    let original = doc.clone();
    remove.apply(&mut doc)?;
    let mut empty = Doc::default();
    assert_eq!(remove.undo(&mut empty), Err(AnnotateError::InvalidCommand));
    assert_eq!(empty, Doc::default());
    let mut wrong = original.clone();
    assert_eq!(remove.undo(&mut wrong), Err(AnnotateError::InvalidCommand));
    assert_eq!(wrong, original);
    remove.undo(&mut doc)?;
    let mut invalid = doc.annotations()[0].clone();
    invalid.style.opacity = f64::NAN;
    assert_eq!(
        Cmd::update(invalid, None).apply(&mut doc),
        Err(AnnotateError::InvalidGeometry)
    );
    assert_eq!(
        Cmd::reorder(id, 1).apply(&mut doc),
        Err(AnnotateError::InvalidCommand)
    );
    assert_eq!(doc, original);
    Ok(())
}
