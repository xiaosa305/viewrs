use std::{collections::HashSet, sync::Arc};

use viewrs_annotate::{AnnotationDocument, AnnotationKind};
use viewrs_codec::DecodedMedia;
use viewrs_core::ImagePoint;

use super::{
    Key, Viewrs,
    document::{DocumentCommand, DocumentState, Snapshot, WorkingDocument},
};

const EDIT_BYTES: usize = 512 * 1024 * 1024;

// 标注按有效对象及其文本、笔迹缓冲区计费。历史的堆数据由命令栈维护。
fn annotation_bytes(doc: &AnnotationDocument) -> usize {
    doc.annotations()
        .iter()
        .fold(size_of_val(doc.annotations()), |total, item| {
            total.saturating_add(match &item.kind {
                AnnotationKind::TextBox { text, .. } => text.capacity(),
                AnnotationKind::Freehand { points } | AnnotationKind::Highlighter { points } => {
                    points.capacity().saturating_mul(size_of::<ImagePoint>())
                }
                _ => 0,
            })
        })
}

fn history_bytes(count: usize, heap: usize) -> usize {
    heap.saturating_add(count.saturating_mul(size_of::<DocumentCommand>()))
}

pub(super) fn available<'a>(
    active: &Arc<Snapshot>,
    background: impl Iterator<Item = (&'a Arc<Snapshot>, &'a WorkingDocument)>,
) -> usize {
    let mut seen = HashSet::new();
    let mut source_bytes = |source: &Arc<Snapshot>| {
        let id = match source.media.as_ref() {
            DecodedMedia::Static(image) => Arc::as_ptr(image).cast::<()>(),
            _ => Arc::as_ptr(&source.media).cast::<()>(),
        };
        let mut bytes = if seen.insert(id) {
            source.media.byte_size()
        } else {
            0
        };
        if matches!(source.media.as_ref(), DecodedMedia::Vector(_))
            && seen.insert(Arc::as_ptr(source).cast::<()>())
        {
            bytes = bytes.saturating_add(source.raster_bytes());
        }
        bytes
    };
    let mut remaining = EDIT_BYTES.saturating_sub(source_bytes(active));
    let mut pixels = HashSet::new();
    for (source, work) in background {
        remaining = remaining
            .saturating_sub(source_bytes(source))
            .saturating_sub(annotation_bytes(&work.state.annotations))
            .saturating_sub(history_bytes(
                work.history.len(),
                work.history.current_bytes(),
            ));
        if pixels.insert(Arc::as_ptr(&work.state.pixels)) {
            remaining = remaining.saturating_sub(work.state.pixels.byte_size());
        }
    }
    remaining
}

impl Viewrs {
    pub(super) fn refresh_edit_budget(&mut self) {
        if let Some(session) = self.session() {
            let remaining = available(&session.source, self.background_documents());
            if let Some(image) = &mut self.viewer.current_image {
                image.session.work_limit = remaining;
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ChangeBudget {
    remaining: usize,
    occupied: usize,
    command_limit: usize,
    replay: bool,
}

impl Default for ChangeBudget {
    fn default() -> Self {
        Self {
            remaining: EDIT_BYTES,
            occupied: 0,
            command_limit: viewrs_core::DEFAULT_MAX_BYTES,
            replay: false,
        }
    }
}

impl WorkingDocument {
    pub fn begin_change(&mut self, limit: usize, replay: bool) {
        let history = &self.history;
        let occupied = if replay {
            history_bytes(history.len(), history.current_bytes())
        } else {
            history_bytes(history.undo_len().saturating_add(1), history.undo_bytes())
        };
        self.state.budget = ChangeBudget {
            remaining: limit,
            occupied,
            command_limit: history.limits().max_bytes,
            replay,
        };
    }
}

impl ChangeBudget {
    pub fn for_command(mut self, previous_bytes: usize) -> Result<Self, Key> {
        // 原始和交换后的单条命令都须能留在栈中，否则撤销或重做会清空历史。
        if previous_bytes > self.command_limit {
            return Err(Key::EditBudgetExceeded);
        }
        if self.replay {
            self.occupied = self.occupied.saturating_sub(previous_bytes);
        }
        Ok(self)
    }

    pub fn fits_annotation(self, state: &DocumentState, incoming: usize) -> bool {
        let annotations = annotation_bytes(&state.annotations);
        let bound = state
            .pixels
            .byte_size()
            .saturating_add(annotations)
            .saturating_add(incoming)
            .saturating_add(size_of::<viewrs_annotate::Annotation>());
        bound <= self.remaining.saturating_sub(self.occupied) && annotations <= self.command_limit
    }

    pub fn check(self, state: &DocumentState, command: usize, stored: usize) -> Result<(), Key> {
        let bytes = state
            .pixels
            .byte_size()
            .saturating_add(annotation_bytes(&state.annotations))
            .saturating_add(command);
        if bytes > self.remaining.saturating_sub(self.occupied) || stored > self.command_limit {
            Err(Key::EditBudgetExceeded)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::worker::EditRequest;
    use viewrs_annotate::{AnnotateCommand, Annotation};
    use viewrs_codec::{
        AnimationFrame, DecodedAnimation, ImageFormat, LoopCount, decode_media_bytes,
    };
    use viewrs_core::{CancelToken, ImageSize, RgbaBuffer};
    use viewrs_edit::ResampleFilter;

    fn pixels(width: u32) -> RgbaBuffer {
        RgbaBuffer::new_filled(ImageSize { width, height: 1 }, [0; 4]).unwrap()
    }

    fn stroke() -> DocumentCommand {
        DocumentCommand::Annotate(AnnotateCommand::add(
            AnnotationKind::Freehand {
                points: vec![ImagePoint { x: 0., y: 0. }; 12],
            },
            Default::default(),
        ))
    }

    #[test]
    fn whole_animation_and_shared_work_pixels_are_charged_once() {
        let media = Arc::new(DecodedMedia::Animated(DecodedAnimation {
            icc_status: viewrs_codec::ColorProfileStatus::None,
            frames: (0..2)
                .map(|_| AnimationFrame {
                    buffer: pixels(2),
                    delay_ms: 100,
                })
                .collect(),
            loop_count: LoopCount::Infinite,
            raw_exif: Some(vec![0; 3]),
            format: ImageFormat::Gif,
        }));
        let first = Arc::new(Snapshot::new(media.clone(), 0, None).unwrap());
        let second = Arc::new(Snapshot::new(media, 1, None).unwrap());
        let work = WorkingDocument::new(first.as_rgba_buffer().unwrap());
        let mut other = WorkingDocument::new(second.as_rgba_buffer().unwrap());
        other.state.pixels = work.state.pixels.clone();
        assert_eq!(
            available(&first, [(&first, &work), (&second, &other)].into_iter()),
            EDIT_BYTES - 19 - 8
        );
    }

    #[test]
    fn separately_rasterized_svg_snapshots_share_only_the_vector_source() {
        let media = Arc::new(decode_media_bytes(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="2" height="1"/></svg>"#,
            Some(ImageFormat::Svg), &Default::default(), &CancelToken::new()
        ).unwrap());
        let first = Arc::new(Snapshot::new(media.clone(), 0, Some(pixels(2))).unwrap());
        let second = Arc::new(Snapshot::new(media.clone(), 0, Some(pixels(4))).unwrap());
        let work = WorkingDocument::new(first.as_rgba_buffer().unwrap());
        assert_eq!(
            available(&first, [(&first, &work)].into_iter()),
            EDIT_BYTES - media.byte_size() - 8 - 8
        );
        assert_eq!(
            available(&second, [(&first, &work)].into_iter()),
            EDIT_BYTES - media.byte_size() - 8 - 8 - 16
        );
    }

    #[test]
    fn failed_annotation_and_replay_preserve_content_revision_and_both_stacks() {
        let mut work = WorkingDocument::new(&pixels(2));
        let required = 8
            + size_of::<DocumentCommand>()
            + size_of::<Annotation>()
            + 12 * size_of::<ImagePoint>();
        let original = work.state.annotations.clone();
        work.begin_change(required - 1, false);
        assert_eq!(
            work.history.execute(stroke(), &mut work.state),
            Err(Key::EditBudgetExceeded)
        );
        assert_eq!(work.state.annotations, original);
        assert!(work.history.is_empty() && !work.history.is_dirty());

        work.begin_change(required, false);
        work.history.execute(stroke(), &mut work.state).unwrap();
        work.history.mark_saved();
        let saved = work.state.annotations.clone();
        let stats = work.history.stats();
        work.begin_change(0, true);
        assert_eq!(
            work.history.undo(&mut work.state),
            Err(Key::EditBudgetExceeded)
        );
        assert_eq!(work.state.annotations, saved);
        assert_eq!(work.history.stats(), stats);
        assert!(!work.history.is_dirty());

        work.begin_change(required, true);
        work.history.undo(&mut work.state).unwrap();
        let before = work.history.stats();
        work.begin_change(required - 1, true);
        assert_eq!(
            work.history.redo(&mut work.state),
            Err(Key::EditBudgetExceeded)
        );
        assert!(work.state.annotations.annotations().is_empty());
        assert_eq!(work.history.stats(), before);
        work.begin_change(required - 1, false);
        assert_eq!(
            work.history.execute(stroke(), &mut work.state),
            Err(Key::EditBudgetExceeded)
        );
        assert_eq!(work.history.stats(), before);
        work.begin_change(required, true);
        work.history.redo(&mut work.state).unwrap();
        assert_eq!(work.state.annotations, saved);
        assert!(!work.history.is_dirty());
    }

    #[test]
    fn oversized_swap_cannot_clear_existing_history_or_break_future_undo() {
        let mut work = WorkingDocument::new(&pixels(2));
        work.history
            .set_limits(viewrs_core::HistoryLimits::new(12, None));
        let flip = EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal)
            .prepare(&work.state, &CancelToken::new())
            .unwrap();
        work.begin_change(EDIT_BYTES, false);
        work.history.execute(flip, &mut work.state).unwrap();
        let before = work.history.stats();
        let resize = EditRequest::Resize(
            ImageSize {
                width: 4,
                height: 1,
            },
            ResampleFilter::Nearest,
        )
        .prepare(&work.state, &CancelToken::new())
        .unwrap();
        work.begin_change(EDIT_BYTES, false);
        assert_eq!(
            work.history.execute(resize, &mut work.state),
            Err(Key::EditBudgetExceeded)
        );
        assert_eq!(work.history.stats(), before);
        assert_eq!(work.state.pixels.width(), 2);
        work.begin_change(EDIT_BYTES, true);
        assert!(work.history.undo(&mut work.state).unwrap());
    }

    #[test]
    fn resizing_counts_both_buffers_and_cannot_clear_history_on_failure() {
        let mut work = WorkingDocument::new(&pixels(2));
        let size = ImageSize {
            width: 4,
            height: 1,
        };
        let resize = |work: &WorkingDocument| {
            EditRequest::Resize(size, ResampleFilter::Nearest)
                .prepare(&work.state, &CancelToken::new())
                .unwrap()
        };
        let required = 8 + 16 + size_of::<DocumentCommand>();
        work.begin_change(required - 1, false);
        assert_eq!(
            work.history.execute(resize(&work), &mut work.state),
            Err(Key::EditBudgetExceeded)
        );
        assert_eq!(work.state.pixels.width(), 2);
        assert!(work.history.is_empty());
        work.begin_change(required, false);
        work.history
            .execute(resize(&work), &mut work.state)
            .unwrap();
        work.history.mark_saved();
        work.begin_change(required, true);
        work.history.undo(&mut work.state).unwrap();
        assert_eq!(work.state.pixels.width(), 2);
        assert_eq!(work.history.current_bytes(), 16);
        work.begin_change(required, true);
        work.history.redo(&mut work.state).unwrap();
        assert_eq!(work.state.pixels.width(), 4);
        assert_eq!(work.history.current_bytes(), 8);
        assert!(!work.history.is_dirty());
    }
}
