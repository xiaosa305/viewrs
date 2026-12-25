use std::convert::Infallible;

use viewrs_core::{Command, CommandStack, ExecuteOutcome, HistoryLimits, HistoryStats};

#[derive(Default)]
struct Document {
    image_version: u32,
    labels: Vec<char>,
}

struct PixelEditCmd(u32);
struct AnnotateCmd(char);

enum Edit {
    Pixel(PixelEditCmd),
    Annotate(AnnotateCmd),
}

impl Command<Document> for Edit {
    type Error = Infallible;

    fn apply(&mut self, doc: &mut Document) -> Result<(), Self::Error> {
        match self {
            Self::Pixel(cmd) => std::mem::swap(&mut doc.image_version, &mut cmd.0),
            Self::Annotate(cmd) => doc.labels.push(cmd.0),
        }
        Ok(())
    }

    fn undo(&mut self, doc: &mut Document) -> Result<(), Self::Error> {
        match self {
            Self::Pixel(cmd) => std::mem::swap(&mut doc.image_version, &mut cmd.0),
            Self::Annotate(cmd) => assert_eq!(doc.labels.pop(), Some(cmd.0)),
        }
        Ok(())
    }

    fn estimated_bytes(&self) -> usize {
        match self {
            Self::Pixel(_) => 4096,
            Self::Annotate(_) => 8,
        }
    }
}

#[track_caller]
fn check(stack: &CommandStack<Edit>, undo: usize, redo: usize, bytes: usize) {
    assert_eq!(
        stack.stats(),
        HistoryStats {
            undo_count: undo,
            redo_count: redo,
            current_bytes: bytes,
            max_bytes: 4112,
            max_steps: None,
        }
    );
    assert_eq!(stack.current_bytes(), bytes);
    assert!(bytes <= stack.limits().max_bytes);
}

#[test]
fn mixed_edits_share_order_branch_and_memory_budget() {
    use Edit::{Annotate, Pixel};
    let mut stack = CommandStack::new(HistoryLimits::new(4112, None));
    let mut doc = Document::default();
    let recorded = Ok(ExecuteOutcome::Recorded);

    assert_eq!(
        stack.execute(Annotate(AnnotateCmd('a')), &mut doc),
        recorded
    );
    assert_eq!(stack.execute(Pixel(PixelEditCmd(1)), &mut doc), recorded);
    assert_eq!(
        stack.execute(Annotate(AnnotateCmd('b')), &mut doc),
        recorded
    );
    check(&stack, 3, 0, 4112);
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.labels, ['a']);
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.image_version, 0);
    check(&stack, 1, 2, 4112);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.image_version, 1);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.labels, ['a', 'b']);
    check(&stack, 3, 0, 4112);

    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(
        stack.execute(Annotate(AnnotateCmd('c')), &mut doc),
        recorded
    );
    assert_eq!(stack.redo(&mut doc), Ok(false));
    assert_eq!(doc.labels, ['a', 'c']);
    check(&stack, 3, 0, 4112);
    assert_eq!(stack.execute(Pixel(PixelEditCmd(2)), &mut doc), recorded);
    assert_eq!(doc.image_version, 2);
    check(&stack, 2, 0, 4104);
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(stack.undo(&mut doc), Ok(false));
    assert_eq!(doc.image_version, 1);
    assert_eq!(doc.labels, ['a']);
    check(&stack, 0, 2, 4104);
}
