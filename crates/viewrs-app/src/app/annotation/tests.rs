use super::*;
use viewrs_core::{CommandStack, ExecuteOutcome, ViewportSize, ZoomLimits};

const SIZE: ImageSize = ImageSize {
    width: 320,
    height: 240,
};
const A: ImagePoint = ImagePoint { x: 20.0, y: 20.0 };
const B: ImagePoint = ImagePoint { x: 180.0, y: 100.0 };

fn create(
    tool: Tool,
    tools: &mut AnnotationTools,
    doc: &mut AnnotationDocument,
    history: &mut CommandStack<AnnotateCommand>,
) {
    tools.tool = tool;
    tools.begin(doc, A, SIZE, 1.0);
    tools.motion(ImagePoint { x: 30.0, y: -10.0 });
    let request = tools.release(doc, B, false).unwrap();
    history.execute(request, doc).unwrap();
    tools.applied(doc);
}

#[test]
fn creates_all_shapes_and_restores_assigned_callout_number() {
    let mut doc = AnnotationDocument::default();
    let mut tools = AnnotationTools::default();
    let mut history = CommandStack::default();
    for tool in [
        Tool::Rectangle,
        Tool::RoundedRect,
        Tool::Ellipse,
        Tool::Line,
        Tool::Arrow,
        Tool::Freehand,
        Tool::Highlighter,
        Tool::TextBox,
        Tool::Callout,
        Tool::Callout,
    ] {
        create(tool, &mut tools, &mut doc, &mut history);
        if tool == Tool::TextBox {
            assert!(tools.editing());
            tools.inline.as_mut().unwrap().text = "文字".to_owned();
            let request = tools.commit_text(&doc).unwrap();
            history.execute(request, &mut doc).unwrap();
            tools.applied(&doc);
        }
    }
    let kinds = doc
        .annotations()
        .iter()
        .map(|item| &item.kind)
        .collect::<Vec<_>>();
    assert!(
        matches!(kinds.as_slice(),[Kind::Rect(_),Kind::RoundedRect{..},Kind::Ellipse(_),Kind::Line{..},Kind::Arrow{..},Kind::Freehand{points:pen},Kind::Highlighter{points:marker},Kind::TextBox{text,..},Kind::Callout{number:1,..},Kind::Callout{number:2,..}] if pen==marker && pen[1].y == -10.0 && text=="文字")
    );
    let before = doc.clone();
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.next_callout_number(), 2);
    history.redo(&mut doc).unwrap();
    assert_eq!(doc, before);
}

#[test]
fn grouped_drag_restores_geometry_separately_from_next_handle_drag() {
    let mut doc = AnnotationDocument::default();
    let mut tools = AnnotationTools::default();
    let mut history = CommandStack::default();
    create(Tool::Rectangle, &mut tools, &mut doc, &mut history);
    let before = doc.clone();
    tools.tool = Tool::Select;
    tools.begin(&doc, ImagePoint { x: 80.0, y: 22.0 }, SIZE, 1.0);
    assert_eq!(tools.selected(), Some(doc.annotations()[0].id));
    let drag = tools.moved(&doc, ImagePoint { x: 90.0, y: 25.0 }).unwrap();
    history.execute(drag, &mut doc).unwrap();
    let last = tools
        .release(&doc, ImagePoint { x: 100.0, y: 32.0 }, false)
        .unwrap();
    assert_eq!(
        history.execute(last, &mut doc).unwrap(),
        ExecuteOutcome::Merged
    );
    let moved = doc.clone();
    assert!(matches!(
        doc.annotations()[0].kind,
        Kind::Rect(ImageRect {
            min: ImagePoint { x: 40.0, y: 30.0 },
            ..
        })
    ));
    tools.begin(&doc, ImagePoint { x: 40.0, y: 30.0 }, SIZE, 1.0);
    let resize = tools.release(&doc, A, false).unwrap();
    assert_eq!(
        history.execute(resize, &mut doc).unwrap(),
        ExecuteOutcome::Recorded
    );
    assert!(matches!(
        doc.annotations()[0].kind,
        Kind::Rect(ImageRect {
            min: A,
            max: ImagePoint { x: 200.0, y: 110.0 }
        })
    ));
    history.undo(&mut doc).unwrap();
    assert_eq!(doc, moved);
    history.undo(&mut doc).unwrap();
    assert_eq!(doc, before);
    tools.begin(&doc, ImagePoint { x: 290.0, y: 200.0 }, SIZE, 1.0);
    assert_eq!(tools.selected(), None);
}

#[test]
fn interrupted_drag_and_inline_shortcuts_do_not_remove_or_move_text() {
    let mut doc = AnnotationDocument::default();
    let mut tools = AnnotationTools::default();
    let mut history = CommandStack::default();
    create(Tool::TextBox, &mut tools, &mut doc, &mut history);
    assert!(tools.key(egui::Key::Delete, &doc).is_none());
    assert!(tools.key(egui::Key::Backspace, &doc).is_none());
    tools.commit_text(&doc);
    let center = ImagePoint { x: 100.0, y: 60.0 };
    tools.begin(&doc, center, SIZE, 1.0);
    tools.cancel_drag();
    assert!(tools.release(&doc, B, false).is_none());
    tools.begin(&doc, center, SIZE, 1.0);
    assert!(tools.release(&doc, center, true).is_none());
    assert!(tools.editing());
    let editor_id = tools.inline.as_ref().unwrap().id;
    let ctx = egui::Context::default();
    let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 240.0));
    let transform = ViewportTransform::actual_size(
        SIZE,
        ViewportSize {
            width: 320.0,
            height: 240.0,
        },
        1.0,
        ZoomLimits::default(),
    )
    .unwrap();
    let mut frame = |events| {
        let mut request = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(canvas),
                ..Default::default()
            },
            |ui| {
                if let Some(command) = tools.paint(ui, canvas, transform, SIZE, &doc) {
                    assert!(request.is_none());
                    request = Some(command);
                }
            },
        );
        output.textures_delta.clear();
        request
    };
    let enter = |modifiers| Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    assert!(frame(vec![]).is_none());
    assert!(
        frame(vec![
            Event::Text("B\\".to_owned()),
            enter(egui::Modifiers::NONE),
            Event::Text("T".to_owned())
        ])
        .is_none()
    );
    let command = frame(vec![enter(
        egui::Modifiers::COMMAND | egui::Modifiers::CTRL,
    )])
    .unwrap();
    history.execute(command, &mut doc).unwrap();
    tools.applied(&doc);
    assert!(matches!(&doc.annotations()[0].kind,Kind::TextBox{text,..} if text=="B\\\nT"));
    assert!(!tools.editing());
    assert!(egui::TextEdit::load_state(&ctx, editor_id).is_none());
    assert!(!ctx.memory(|m| m.has_focus(editor_id)));
}

#[test]
fn property_drags_merge_per_press_and_idle_frames_preserve_translucent_colors() {
    use viewrs_annotate::AnnotationStyle;
    use viewrs_core::Language;
    let mut doc = AnnotationDocument::default();
    let id = doc
        .add(
            Kind::Rect(ImageRect { min: A, max: B }),
            AnnotationStyle {
                stroke: [173, 53, 27, 91],
                fill: Some([37, 91, 223, 3]),
                stroke_width: 7.0,
                opacity: 0.75,
            },
        )
        .unwrap();
    let mut tools = AnnotationTools {
        selected: Some(id),
        ..Default::default()
    };
    let mut history = CommandStack::default();
    let ctx = egui::Context::default();
    let mut frame = |events: Vec<Event>,
                     doc: &mut AnnotationDocument,
                     history: &mut CommandStack<AnnotateCommand>| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1500.0, 120.0))),
                ..Default::default()
            },
            |ui| {
                ui.horizontal(|ui| {
                    if let Some(command) = tools.parameters(ui, Language::EnUs, doc) {
                        history.execute(command, doc).unwrap();
                    }
                });
            },
        );
        output.textures_delta.clear();
        output.shapes.iter().find_map(|shape| {
            if let egui::Shape::Text(t) = &shape.shape
                && t.galley.text().parse::<f64>().is_ok()
            {
                Some(t.pos + t.galley.size() * 0.5)
            } else {
                None
            }
        })
    };
    let original = doc.clone();
    let start = frame(vec![], &mut doc, &mut history).unwrap();
    assert_eq!(doc, original);
    assert!(history.is_empty());
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for n in 1..=2 {
        frame(
            vec![Event::PointerMoved(start), button(start, true)],
            &mut doc,
            &mut history,
        );
        for dx in [12.0, 24.0, 36.0] {
            frame(
                vec![Event::PointerMoved(start + egui::vec2(dx, 0.0))],
                &mut doc,
                &mut history,
            );
        }
        frame(
            vec![button(start + egui::vec2(36.0, 0.0), false)],
            &mut doc,
            &mut history,
        );
        assert_eq!(history.undo_len(), n);
    }
    assert!(doc.annotations()[0].style.stroke_width > 7.0);
    history.undo(&mut doc).unwrap();
    assert!(doc.annotations()[0].style.stroke_width > 7.0);
    history.undo(&mut doc).unwrap();
    assert_eq!(doc, original);
}

#[test]
fn reset_preserves_an_inline_draft_and_never_reverts_a_committed_item() {
    let mut doc = AnnotationDocument::default();
    let mut tools = AnnotationTools::default();
    let mut history = CommandStack::default();
    create(Tool::TextBox, &mut tools, &mut doc, &mut history);
    tools.inline.as_mut().unwrap().text = "draft".into();
    assert!(!tools.can_reset());
    tools.reset();
    assert_eq!(tools.inline.as_ref().unwrap().text, "draft");
    let command = tools.commit_text(&doc).unwrap();
    history.execute(command, &mut doc).unwrap();
    tools.applied(&doc);
    let saved = doc.clone();
    let depth = history.undo_len();
    assert!(tools.can_reset());
    tools.reset();
    assert!(tools.selected().is_none() && !tools.can_reset());
    assert_eq!(doc, saved);
    assert_eq!(history.undo_len(), depth);
}
