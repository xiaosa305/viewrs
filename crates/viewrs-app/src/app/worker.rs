use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui;
use viewrs_annotate::{AnnotateCommand, GeometryTransform, transform_annotations_with_cancel};
use viewrs_codec::DecodedImage;
use viewrs_core::{CancelToken, ImageSize, PixelRect};
use viewrs_edit::{EditCommand, FlipAxis, PixelRegion, QuarterTurn, ResampleFilter};

use super::document::{DocumentCommand, DocumentState, WorkingDocument};
use crate::i18n::Key;

pub(super) enum EditRequest {
    Crop(PixelRect),
    Rotate(QuarterTurn),
    Flip(FlipAxis),
    Resize(ImageSize, ResampleFilter),
    Mosaic(PixelRegion, u32),
    Blur(PixelRegion, u32),
}

impl EditRequest {
    pub fn prepare(
        self,
        state: &DocumentState,
        cancel: &CancelToken,
    ) -> Result<DocumentCommand, Key> {
        let source = &state.pixels;
        let size = source.size();
        let (edit, transform) = match self {
            Self::Crop(rect) => (
                EditCommand::crop(source, rect, cancel).map_err(|_| Key::EditFailed)?,
                GeometryTransform::Crop(rect),
            ),
            Self::Rotate(turn) => (
                EditCommand::rotate(source, turn),
                match turn {
                    QuarterTurn::Cw90 => GeometryTransform::RotateCw90(size),
                    QuarterTurn::Ccw90 => GeometryTransform::RotateCcw90(size),
                    QuarterTurn::Cw180 => GeometryTransform::Rotate180(size),
                },
            ),
            Self::Flip(axis) => (
                EditCommand::flip(source, axis),
                match axis {
                    FlipAxis::Horizontal => GeometryTransform::FlipHorizontal(size),
                    FlipAxis::Vertical => GeometryTransform::FlipVertical(size),
                },
            ),
            Self::Resize(to, filter) => (
                EditCommand::resize(source, to, filter, cancel).map_err(|_| Key::EditFailed)?,
                GeometryTransform::Resize { from: size, to },
            ),
            Self::Mosaic(region, block) => {
                return EditCommand::mosaic(source, &region, block, cancel)
                    .map(DocumentCommand::Edit)
                    .map_err(|_| Key::EditFailed);
            }
            Self::Blur(region, radius) => {
                return EditCommand::blur(source, &region, radius, cancel)
                    .map(DocumentCommand::Edit)
                    .map_err(|_| Key::EditFailed);
            }
        };
        let mut annotations = state.annotations.clone();
        transform_annotations_with_cancel(&mut annotations, transform, cancel)
            .map_err(|_| Key::EditFailed)?;
        Ok(DocumentCommand::GeometryAndAnnotate {
            edit,
            annotate: AnnotateCommand::replace_all(annotations),
        })
    }
}

pub(super) enum Job {
    Prepare,
    Undo,
    Redo,
    Edit(EditRequest),
}

pub(super) enum JobOutput {
    Prepared,
    Pixels(egui::ColorImage),
}

impl Job {
    fn run(self, work: &mut WorkingDocument, cancel: &CancelToken) -> Result<JobOutput, Key> {
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        let WorkingDocument { state, history } = work;
        state.cancel = cancel.clone();
        match self {
            Self::Prepare => return Ok(JobOutput::Prepared),
            Self::Undo => {
                history.undo(state)?;
            }
            Self::Redo => {
                history.redo(state)?;
            }
            Self::Edit(request) => {
                let prepared = request.prepare(state, cancel);
                if cancel.is_cancelled() {
                    return Err(Key::Cancelled);
                }
                history.execute(prepared?, state)?;
            }
        }
        // 历史提交后即使收到取消也必须交还与当前修订一致的显示缓冲。
        let pixels = &state.pixels;
        Ok(JobOutput::Pixels(egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            pixels.as_bytes(),
        )))
    }
}

struct Completion {
    id: u64,
    working: WorkingDocument,
    result: Result<JobOutput, Key>,
}

struct Running {
    handle: JoinHandle<Option<Completion>>,
    cancel: CancelToken,
}

#[derive(Default)]
pub(super) struct Worker {
    id: u64,
    running: Option<Running>,
}

impl Worker {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn start(
        &mut self,
        ctx: egui::Context,
        source: Arc<DecodedImage>,
        working: &mut Option<WorkingDocument>,
        job: Job,
    ) -> Result<(), Key> {
        if self.busy() {
            return Err(Key::Busy);
        }
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let id = self.id.wrapping_add(1);
        // 创建线程成功后才移交文档，避免启动失败丢失历史。
        let (send, recv) = mpsc::channel::<Option<WorkingDocument>>();
        let handle = thread::Builder::new()
            .name("viewrs-document".into())
            .spawn(move || {
                let mut working = recv
                    .recv()
                    .ok()?
                    .unwrap_or_else(|| WorkingDocument::new(&source));
                let result = catch_unwind(AssertUnwindSafe(|| job.run(&mut working, &token)))
                    .unwrap_or(Err(Key::EditFailed));
                ctx.request_repaint();
                Some(Completion {
                    id,
                    working,
                    result,
                })
            })
            .map_err(|_| Key::EditFailed)?;
        if let Err(err) = send.send(working.take()) {
            *working = err.0;
            let _ = handle.join();
            return Err(Key::EditFailed);
        }
        self.id = id;
        self.running = Some(Running { handle, cancel });
        Ok(())
    }

    pub fn cancel(&self) {
        if let Some(task) = &self.running {
            task.cancel.cancel();
        }
    }

    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        working: &mut Option<WorkingDocument>,
    ) -> Option<Result<JobOutput, Key>> {
        if !self.running.as_ref()?.handle.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(50));
            return None;
        }
        let finished = self.running.take()?.handle.join();
        let Ok(Some(completion)) = finished else {
            return Some(Err(Key::EditFailed));
        };
        if completion.id != self.id {
            return Some(Err(Key::Cancelled));
        }
        *working = Some(completion.working);
        Some(completion.result)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(task) = self.running.take() {
            let _ = task.handle.join();
        }
    }
}
