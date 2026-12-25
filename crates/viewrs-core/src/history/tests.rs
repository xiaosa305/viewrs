use std::{cell::RefCell, rc::Rc};

use super::*;
use ExecuteOutcome::{AppliedWithoutHistory, Merged, Recorded};

#[derive(Default)]
struct Document {
    value: i32,
    blocked: bool,
}

struct Edit {
    delta: i32,
    bytes: usize,
    swapped_bytes: usize,
    mergeable: bool,
    applied: bool,
    drops: Option<Rc<RefCell<Vec<i32>>>>,
}

fn edit(delta: i32, bytes: usize) -> Edit {
    Edit {
        delta,
        bytes,
        swapped_bytes: bytes,
        mergeable: false,
        applied: false,
        drops: None,
    }
}

impl Edit {
    fn mergeable(mut self) -> Self {
        self.mergeable = true;
        self
    }
}

impl Drop for Edit {
    fn drop(&mut self) {
        if let Some(drops) = &self.drops {
            drops.borrow_mut().push(self.delta);
        }
    }
}

impl Command<Document> for Edit {
    type Error = &'static str;

    fn apply(&mut self, target: &mut Document) -> Result<(), Self::Error> {
        assert!(!self.applied);
        if target.blocked {
            return Err("apply");
        }
        target.value += self.delta;
        self.applied = true;
        Ok(())
    }

    fn undo(&mut self, target: &mut Document) -> Result<(), Self::Error> {
        assert!(self.applied);
        if target.blocked {
            return Err("undo");
        }
        target.value -= self.delta;
        self.applied = false;
        Ok(())
    }

    fn estimated_bytes(&self) -> usize {
        if self.applied {
            self.bytes
        } else {
            self.swapped_bytes
        }
    }

    fn try_merge(&mut self, next: &mut Self) -> bool {
        assert!(self.applied && next.applied);
        if !self.mergeable || !next.mergeable {
            return false;
        }
        self.delta += next.delta;
        self.bytes += next.bytes + 1;
        self.swapped_bytes += next.swapped_bytes;
        true
    }
}

#[track_caller]
fn check(
    stack: &CommandStack<Edit>,
    undo: usize,
    redo: usize,
    bytes: usize,
    base: u64,
    saved: Option<u64>,
) {
    let limits = stack.limits();
    assert_eq!(
        stack.stats(),
        HistoryStats {
            undo_count: undo,
            redo_count: redo,
            current_bytes: bytes,
            max_bytes: limits.max_bytes,
            max_steps: limits.max_steps,
        }
    );
    assert_eq!(stack.current_bytes(), bytes);
    assert!(bytes <= limits.max_bytes);
    assert!(limits.max_steps.is_none_or(|max| stack.len() <= max));
    assert_eq!((stack.undo_len(), stack.redo_len()), (undo, redo));
    assert_eq!((stack.can_undo(), stack.can_redo()), (undo > 0, redo > 0));
    assert_eq!(stack.len(), undo + redo);
    assert_eq!(stack.is_empty(), undo + redo == 0);
    assert_eq!(stack.entries.len(), undo + redo);
    assert_eq!(stack.cursor, undo);
    assert_eq!(stack.base_revision, base);
    assert_eq!(stack.saved_revision, saved);

    let mut revision = base;
    let mut current = base;
    let mut total = 0;
    for (index, entry) in stack.entries.iter().enumerate() {
        assert!(entry.revision > revision);
        revision = entry.revision;
        assert_eq!(entry.command.applied, index < undo);
        if index < undo {
            current = revision;
        }
        assert_eq!(entry.accounted_bytes, entry.command.estimated_bytes());
        total += entry.accounted_bytes;
    }
    assert_eq!(total, bytes);
    assert!(stack.next_revision > revision);
    assert_eq!(stack.current_revision(), current);
    assert_eq!(stack.is_dirty(), saved != Some(current));
}

#[test]
fn default_stack_round_trips_to_initial_and_saved_revisions() {
    let mut stack = CommandStack::with_default_limits();
    let mut doc = Document::default();
    assert_eq!(DEFAULT_MAX_BYTES, 256 * 1024 * 1024);
    assert_eq!(DEFAULT_MAX_STEPS, Some(100));
    assert_eq!(
        stack.limits(),
        HistoryLimits::new(DEFAULT_MAX_BYTES, DEFAULT_MAX_STEPS)
    );
    assert_eq!(stack.limits(), CommandStack::<Edit>::default().limits());
    assert_eq!(stack.undo(&mut doc), Ok(false));
    assert_eq!(stack.redo(&mut doc), Ok(false));
    check(&stack, 0, 0, 0, 0, Some(0));

    assert_eq!(stack.execute(edit(1, 2), &mut doc), Ok(Recorded));
    check(&stack, 1, 0, 2, 0, Some(0));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 0);
    check(&stack, 0, 1, 2, 0, Some(0));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 1);
    check(&stack, 1, 0, 2, 0, Some(0));

    stack.mark_saved();
    assert_eq!(stack.execute(edit(2, 3), &mut doc), Ok(Recorded));
    check(&stack, 2, 0, 5, 0, Some(1));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    check(&stack, 1, 1, 5, 0, Some(1));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 0);
    check(&stack, 0, 2, 5, 0, Some(1));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 1);
    check(&stack, 1, 1, 5, 0, Some(1));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 3);
    check(&stack, 2, 0, 5, 0, Some(1));
}

#[test]
fn branching_drops_both_redos_and_invalidates_their_save_point() {
    let mut stack = CommandStack::default();
    let mut doc = Document::default();
    let drops = Rc::new(RefCell::new(Vec::new()));
    assert_eq!(stack.execute(edit(1, 1), &mut doc), Ok(Recorded));
    for delta in [2, 4] {
        let mut command = edit(delta, 3);
        command.drops = Some(Rc::clone(&drops));
        assert_eq!(stack.execute(command, &mut doc), Ok(Recorded));
    }
    stack.mark_saved();
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    check(&stack, 1, 2, 7, 0, Some(3));
    assert!(drops.borrow().is_empty());
    assert_eq!(stack.execute(edit(8, 5), &mut doc), Ok(Recorded));
    assert_eq!(doc.value, 9);
    drops.borrow_mut().sort_unstable();
    assert_eq!(*drops.borrow(), [2, 4]);
    assert_eq!(stack.current_revision(), 4);
    check(&stack, 2, 0, 6, 0, None);
    assert_eq!(stack.undo(&mut doc), Ok(true));
    check(&stack, 1, 1, 6, 0, None);
}

#[test]
fn clear_preserves_the_current_revision_and_clean_or_dirty_state() {
    for clean in [true, false] {
        let mut stack = CommandStack::default();
        let mut doc = Document::default();
        assert_eq!(stack.execute(edit(1, 1), &mut doc), Ok(Recorded));
        assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
        assert_eq!(stack.undo(&mut doc), Ok(true));
        if clean {
            stack.mark_saved();
        }
        stack.clear();
        check(&stack, 0, 0, 0, 1, clean.then_some(1));
        assert_eq!(stack.execute(edit(3, 3), &mut doc), Ok(Recorded));
        assert_eq!(stack.current_revision(), 3);
        check(&stack, 1, 0, 3, 1, clean.then_some(1));
    }
}

#[test]
fn unrecorded_edits_advance_the_base_even_when_previously_clean() {
    for (limits, bytes) in [
        (HistoryLimits::new(0, None), 0),
        (HistoryLimits::new(0, None), 1),
        (HistoryLimits::new(10, Some(0)), 1),
        (HistoryLimits::new(10, None), 11),
    ] {
        let mut stack = CommandStack::new(limits);
        let mut doc = Document::default();
        for base in 1..=2 {
            stack.mark_saved();
            assert_eq!(
                stack.execute(edit(1, bytes), &mut doc),
                Ok(AppliedWithoutHistory)
            );
            check(&stack, 0, 0, 0, base, None);
        }
        assert_eq!(doc.value, 2);
    }
}

#[test]
fn oversized_edit_discards_both_sides_without_merging() {
    let mut stack = CommandStack::new(HistoryLimits::new(4, None));
    let mut doc = Document::default();
    assert_eq!(
        stack.execute(edit(1, 1).mergeable(), &mut doc),
        Ok(Recorded)
    );
    assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(
        stack.execute(edit(4, usize::MAX).mergeable(), &mut doc),
        Ok(AppliedWithoutHistory)
    );
    assert_eq!(doc.value, 5);
    check(&stack, 0, 0, 0, 3, None);
}

#[test]
fn step_then_byte_eviction_advances_the_base_through_the_save_point() {
    let mut stack = CommandStack::new(HistoryLimits::new(8, Some(2)));
    let mut doc = Document::default();
    assert_eq!(stack.execute(edit(1, 1), &mut doc), Ok(Recorded));
    stack.mark_saved();
    assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
    assert_eq!(stack.execute(edit(4, 3), &mut doc), Ok(Recorded));
    check(&stack, 2, 0, 5, 1, Some(1));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 1);
    check(&stack, 0, 2, 5, 1, Some(1));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(stack.execute(edit(8, 6), &mut doc), Ok(Recorded));
    check(&stack, 1, 0, 6, 3, None);
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 7);
    check(&stack, 0, 1, 6, 3, None);
}

#[test]
fn undo_growth_evicts_oldest_undo_then_farthest_redo() {
    let mut stack = CommandStack::new(HistoryLimits::new(10, None));
    let mut doc = Document::default();
    let mut swap = edit(2, 1);
    swap.swapped_bytes = 8;
    for command in [edit(1, 2), swap, edit(4, 2), edit(8, 3)] {
        assert_eq!(stack.execute(command, &mut doc), Ok(Recorded));
    }
    stack.mark_saved();
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    check(&stack, 2, 2, 8, 0, Some(4));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 1);
    check(&stack, 0, 2, 10, 1, None);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    check(&stack, 1, 1, 3, 1, None);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 7);
    check(&stack, 2, 0, 3, 1, None);
}

#[test]
fn redo_growth_can_evict_itself_but_keep_the_next_redo() {
    let mut stack = CommandStack::default();
    let mut doc = Document::default();
    let mut swap = edit(1, 10);
    swap.swapped_bytes = 1;
    assert_eq!(stack.execute(swap, &mut doc), Ok(Recorded));
    stack.mark_saved();
    assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    stack.set_limits(HistoryLimits::new(3, None));
    check(&stack, 0, 2, 3, 0, Some(1));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    check(&stack, 0, 1, 2, 1, Some(1));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 3);
    check(&stack, 1, 0, 2, 1, Some(1));
}

#[test]
fn shrinking_limits_counts_both_sides_and_growing_never_resurrects_entries() {
    for limits in [HistoryLimits::new(4, None), HistoryLimits::new(10, Some(2))] {
        let mut stack = CommandStack::default();
        let mut doc = Document::default();
        for delta in 1..=5 {
            assert_eq!(stack.execute(edit(delta, 2), &mut doc), Ok(Recorded));
        }
        stack.mark_saved();
        for _ in 0..3 {
            assert_eq!(stack.undo(&mut doc), Ok(true));
        }
        check(&stack, 2, 3, 10, 0, Some(5));
        stack.set_limits(limits);
        assert_eq!(stack.limits(), limits);
        check(&stack, 0, 2, 4, 2, None);
        stack.set_limits(HistoryLimits::default());
        assert_eq!(stack.limits(), HistoryLimits::default());
        check(&stack, 0, 2, 4, 2, None);
        assert_eq!(stack.redo(&mut doc), Ok(true));
        assert_eq!(doc.value, 6);
        check(&stack, 1, 1, 4, 2, None);
    }
}

#[test]
fn disabling_history_removes_even_zero_byte_entries() {
    for limits in [HistoryLimits::new(0, None), HistoryLimits::new(1, Some(0))] {
        let mut stack = CommandStack::new(HistoryLimits::new(1, None));
        let mut doc = Document::default();
        for _ in 0..101 {
            assert_eq!(stack.execute(edit(1, 0), &mut doc), Ok(Recorded));
        }
        assert_eq!(stack.undo(&mut doc), Ok(true));
        stack.mark_saved();
        check(&stack, 100, 1, 0, 0, Some(100));
        stack.set_limits(limits);
        check(&stack, 0, 0, 0, 100, Some(100));
    }
}

#[test]
fn merge_after_branch_replaces_revision_and_replays_as_one_edit() {
    let mut stack = CommandStack::default();
    let mut doc = Document::default();
    assert_eq!(
        stack.execute(edit(1, 1).mergeable(), &mut doc),
        Ok(Recorded)
    );
    assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
    stack.mark_saved();
    assert_eq!(stack.undo(&mut doc), Ok(true));
    check(&stack, 1, 1, 3, 0, Some(2));
    assert_eq!(stack.execute(edit(4, 4).mergeable(), &mut doc), Ok(Merged));
    assert_eq!(stack.current_revision(), 3);
    assert_eq!(doc.value, 5);
    check(&stack, 1, 0, 6, 0, None);
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 0);
    check(&stack, 0, 1, 5, 0, None);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 5);
    check(&stack, 1, 0, 6, 0, None);
}

#[test]
fn save_point_blocks_merge_then_growth_evicts_older_and_finally_merged_entry() {
    let mut stack = CommandStack::new(HistoryLimits::new(6, None));
    let mut doc = Document::default();
    assert_eq!(
        stack.execute(edit(1, 3).mergeable(), &mut doc),
        Ok(Recorded)
    );
    stack.mark_saved();
    assert_eq!(
        stack.execute(edit(2, 2).mergeable(), &mut doc),
        Ok(Recorded)
    );
    check(&stack, 2, 0, 5, 0, Some(1));
    assert_eq!(stack.execute(edit(4, 3).mergeable(), &mut doc), Ok(Merged));
    assert_eq!(stack.current_revision(), 3);
    check(&stack, 1, 0, 6, 1, Some(1));
    assert_eq!(
        stack.execute(edit(8, 2).mergeable(), &mut doc),
        Ok(AppliedWithoutHistory)
    );
    assert_eq!(doc.value, 15);
    check(&stack, 0, 0, 0, 4, None);
}

#[test]
fn errors_preserve_the_branch_and_allow_retry() {
    let mut stack = CommandStack::default();
    let mut doc = Document {
        blocked: true,
        value: 0,
    };
    assert_eq!(stack.execute(edit(1, 1), &mut doc), Err("apply"));
    check(&stack, 0, 0, 0, 0, Some(0));
    doc.blocked = false;
    assert_eq!(stack.execute(edit(1, 1), &mut doc), Ok(Recorded));
    assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
    stack.mark_saved();
    assert_eq!(stack.undo(&mut doc), Ok(true));
    doc.blocked = true;
    assert_eq!(stack.execute(edit(4, usize::MAX), &mut doc), Err("apply"));
    check(&stack, 1, 1, 3, 0, Some(2));
    assert_eq!(stack.undo(&mut doc), Err("undo"));
    check(&stack, 1, 1, 3, 0, Some(2));
    assert_eq!(stack.redo(&mut doc), Err("apply"));
    check(&stack, 1, 1, 3, 0, Some(2));
    assert_eq!(doc.value, 1);
    assert_eq!(stack.next_revision, 3);
    doc.blocked = false;
    assert_eq!(stack.undo(&mut doc), Ok(true));
    assert_eq!(doc.value, 0);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(stack.redo(&mut doc), Ok(true));
    assert_eq!(doc.value, 3);
    check(&stack, 2, 0, 3, 0, Some(2));
}

#[test]
fn transient_byte_overflow_keeps_the_exact_remainder() {
    let mut stack = CommandStack::new(HistoryLimits::new(usize::MAX, None));
    let mut doc = Document::default();
    assert_eq!(stack.execute(edit(1, usize::MAX), &mut doc), Ok(Recorded));
    assert_eq!(stack.execute(edit(2, 3), &mut doc), Ok(Recorded));
    check(&stack, 1, 0, 3, 1, None);
    let mut swap = edit(4, 1);
    swap.swapped_bytes = usize::MAX;
    assert_eq!(stack.execute(swap, &mut doc), Ok(Recorded));
    assert_eq!(stack.undo(&mut doc), Ok(true));
    check(&stack, 0, 1, usize::MAX, 2, None);
    assert_eq!(stack.redo(&mut doc), Ok(true));
    check(&stack, 1, 0, 1, 2, None);
}

#[test]
fn revision_exhaustion_remaps_saved_base_or_entry() {
    for save_base in [true, false] {
        let mut stack = CommandStack {
            next_revision: u64::MAX - 2,
            ..CommandStack::default()
        };
        let mut doc = Document::default();
        assert_eq!(stack.execute(edit(1, 1), &mut doc), Ok(Recorded));
        stack.clear();
        if save_base {
            stack.mark_saved();
        }
        assert_eq!(stack.execute(edit(2, 2), &mut doc), Ok(Recorded));
        if !save_base {
            stack.mark_saved();
        }
        assert_eq!(stack.execute(edit(4, 4), &mut doc), Ok(Recorded));
        assert_eq!(stack.next_revision, 3);
        let saved = Some(if save_base { 0 } else { 1 });
        check(&stack, 2, 0, 6, 0, saved);
        assert_eq!(stack.undo(&mut doc), Ok(true));
        check(&stack, 1, 1, 6, 0, saved);
        assert_eq!(stack.undo(&mut doc), Ok(true));
        check(&stack, 0, 2, 6, 0, saved);
    }
}

#[test]
fn zero_limits_drop_undo_first_then_redos_from_farthest_to_nearest() {
    for limits in [HistoryLimits::new(0, None), HistoryLimits::new(10, Some(0))] {
        let mut stack = CommandStack::default();
        let mut doc = Document::default();
        let drops = Rc::new(RefCell::new(Vec::new()));
        for delta in 1..=3 {
            let mut command = edit(delta, 1);
            command.drops = Some(Rc::clone(&drops));
            assert_eq!(stack.execute(command, &mut doc), Ok(Recorded));
        }
        assert_eq!(stack.undo(&mut doc), Ok(true));
        assert_eq!(stack.undo(&mut doc), Ok(true));
        check(&stack, 1, 2, 3, 0, Some(0));
        stack.set_limits(limits);
        check(&stack, 0, 0, 0, 1, None);
        assert_eq!(*drops.borrow(), [1, 3, 2]);
    }
}
