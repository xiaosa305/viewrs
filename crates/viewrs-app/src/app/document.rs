use std::sync::Arc;

use eframe::egui;
use viewrs_annotate::{AnnotateCommand, AnnotationDocument};
use viewrs_codec::{DecodedMedia, ImageFormat};
use viewrs_core::{CancelToken, Command, CommandStack, ImageSize, RgbaBuffer};
use viewrs_edit::{EditCommand, EditError};

use super::budget::{self, ChangeBudget};
use super::worker::{Job, JobOutput, Worker};
use crate::i18n::Key;

pub(super) struct DocumentState {
    pub pixels: Arc<RgbaBuffer>,
    pub annotations: AnnotationDocument,
    pub cancel: CancelToken,
    pub budget: ChangeBudget,
}

pub(super) enum DocumentCommand {
    Edit(EditCommand),
    Annotate(AnnotateCommand),
    GeometryAndAnnotate {
        edit: EditCommand,
        annotate: AnnotateCommand,
    },
}

impl DocumentCommand {
    fn transition(&mut self, state: &mut DocumentState, apply: bool) -> Result<(), Key> {
        let bytes = self.estimated_bytes();
        let budget = state.budget.for_command(bytes)?;
        let run_edit = |edit: &mut EditCommand, pixels: &mut RgbaBuffer| {
            if apply {
                edit.apply_with_cancel(pixels, &state.cancel)
            } else {
                edit.undo_with_cancel(pixels, &state.cancel)
            }
            .map_err(|error| {
                if error == EditError::Cancelled {
                    Key::Cancelled
                } else {
                    Key::EditFailed
                }
            })
        };
        let run_annotation =
            |cmd: &mut AnnotateCommand, annotations: &mut AnnotationDocument, apply: bool| {
                if apply {
                    cmd.apply(annotations)
                } else {
                    cmd.undo(annotations)
                }
                .map_err(|_| Key::EditFailed)
            };
        match self {
            Self::Edit(edit) => {
                // 局部补丁和同尺寸调色在交换前后的总字节数不变。
                budget.check(state, bytes, bytes)?;
                run_edit(edit, Arc::make_mut(&mut state.pixels))
            }
            Self::Annotate(annotate) => {
                // 单次标注至多新增一个对象。仅在接近限额时试算精确结果。
                if budget.fits_annotation(state, bytes) {
                    return run_annotation(annotate, &mut state.annotations, apply);
                }
                let previous = state.annotations.clone();
                run_annotation(annotate, &mut state.annotations, apply)?;
                let stored = annotate.estimated_bytes();
                if let Err(error) = budget.check(state, stored, stored) {
                    run_annotation(annotate, &mut state.annotations, !apply)?;
                    state.annotations = previous;
                    return Err(error);
                }
                Ok(())
            }
            Self::GeometryAndAnnotate { edit, annotate } => {
                // 几何命令只使用 replace_all。先交换标注快照，像素失败时反向交换无需再次分配。
                run_annotation(annotate, &mut state.annotations, apply)?;
                // 裁剪与缩放交换工作像素和命令缓冲区，转翻不持有像素。
                let next = edit.estimated_bytes();
                let snapshot = annotate.estimated_bytes();
                let stored = if next == 0 {
                    snapshot
                } else {
                    snapshot.saturating_add(state.pixels.byte_size())
                };
                let result = budget
                    .check(state, snapshot.saturating_add(next), stored)
                    .and_then(|()| run_edit(edit, Arc::make_mut(&mut state.pixels)));
                if let Err(error) = result {
                    run_annotation(annotate, &mut state.annotations, !apply)?;
                    return Err(error);
                }
                Ok(())
            }
        }
    }
}

impl Command<DocumentState> for DocumentCommand {
    type Error = Key;

    fn apply(&mut self, target: &mut DocumentState) -> Result<(), Key> {
        self.transition(target, true)
    }

    fn undo(&mut self, target: &mut DocumentState) -> Result<(), Key> {
        self.transition(target, false)
    }

    fn estimated_bytes(&self) -> usize {
        match self {
            Self::Edit(edit) => edit.estimated_bytes(),
            Self::Annotate(annotate) => annotate.estimated_bytes(),
            Self::GeometryAndAnnotate { edit, annotate } => edit
                .estimated_bytes()
                .saturating_add(annotate.estimated_bytes()),
        }
    }

    fn try_merge(&mut self, next: &mut Self) -> bool {
        match (self, next) {
            (Self::Annotate(previous), Self::Annotate(next)) => previous.try_merge(next),
            _ => false,
        }
    }
}

pub(super) struct WorkingDocument {
    pub state: DocumentState,
    pub history: CommandStack<DocumentCommand>,
}

impl WorkingDocument {
    pub fn new(source: &RgbaBuffer) -> Self {
        Self {
            state: DocumentState {
                pixels: Arc::new(source.clone()),
                annotations: AnnotationDocument::default(),
                cancel: CancelToken::new(),
                budget: ChangeBudget::default(),
            },
            history: CommandStack::default(),
        }
    }
}

pub(super) struct Snapshot {
    pub media: Arc<DecodedMedia>,
    pub frame: usize,
    raster: Option<RgbaBuffer>,
    size: ImageSize,
}

impl Snapshot {
    pub fn new(
        media: Arc<DecodedMedia>,
        frame: usize,
        raster: Option<RgbaBuffer>,
    ) -> Result<Self, Key> {
        let size = Self::pixels(&media, frame, raster.as_ref())?.size();
        Ok(Self {
            media,
            frame,
            raster,
            size,
        })
    }

    fn pixels<'a>(
        media: &'a DecodedMedia,
        frame: usize,
        raster: Option<&'a RgbaBuffer>,
    ) -> Result<&'a RgbaBuffer, Key> {
        match media {
            DecodedMedia::Static(image) => Ok(image.as_rgba_buffer()),
            DecodedMedia::Animated(animation) => animation
                .frames
                .get(frame)
                .map(|f| &f.buffer)
                .ok_or(Key::DecodeError),
            DecodedMedia::Vector(_) => raster.ok_or(Key::DecodeError),
        }
    }

    pub fn as_rgba_buffer(&self) -> Result<&RgbaBuffer, Key> {
        Self::pixels(&self.media, self.frame, self.raster.as_ref())
    }

    pub fn raster_bytes(&self) -> usize {
        self.raster.as_ref().map_or(0, RgbaBuffer::byte_size)
    }

    pub fn size(&self) -> ImageSize {
        self.size
    }

    pub fn format(&self) -> ImageFormat {
        match self.media.as_ref() {
            DecodedMedia::Static(image) => image.format(),
            DecodedMedia::Animated(animation) => animation.format,
            DecodedMedia::Vector(_) => ImageFormat::Svg,
        }
    }

    pub fn animated(&self) -> bool {
        matches!(self.media.as_ref(), DecodedMedia::Animated(_))
    }

    pub fn raw_exif(&self) -> Option<&[u8]> {
        match self.media.as_ref() {
            DecodedMedia::Static(image) => image.raw_exif(),
            DecodedMedia::Animated(animation) => animation.raw_exif.as_deref(),
            DecodedMedia::Vector(_) => None,
        }
    }
}

#[derive(Clone)]
pub(super) enum CommittedPixels {
    Source(Arc<Snapshot>),
    Edited(Arc<RgbaBuffer>),
}

impl CommittedPixels {
    pub fn pixels(&self) -> Result<&RgbaBuffer, Key> {
        match self {
            Self::Source(source) => source.as_rgba_buffer(),
            Self::Edited(pixels) => Ok(pixels),
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Source(a), Self::Source(b)) => Arc::ptr_eq(a, b),
            (Self::Edited(a), Self::Edited(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

pub(super) struct EditSession {
    pub source: Arc<Snapshot>,
    pub exif_removed: bool,
    pub size: ImageSize,
    pub texture: egui::TextureHandle,
    pub original: egui::TextureHandle,
    pub working: Option<WorkingDocument>,
    pub worker: Worker,
    pub work_limit: usize,
    dirty_before_job: bool,
    preview: Option<AnnotationDocument>,
}

impl EditSession {
    pub fn new(ctx: &egui::Context, (source, pixels): (Snapshot, egui::ColorImage)) -> Self {
        let texture = load_texture(ctx, pixels);
        let source = Arc::new(source);
        Self {
            work_limit: budget::available(&source, std::iter::empty()),
            size: source.size(),
            exif_removed: false,
            source,
            original: texture.clone(),
            texture,
            working: None,
            worker: Worker::default(),
            dirty_before_job: false,
            preview: None,
        }
    }

    pub fn restore(
        ctx: &egui::Context,
        source: Arc<Snapshot>,
        work: WorkingDocument,
        original: egui::ColorImage,
        edited: egui::ColorImage,
    ) -> Self {
        Self {
            work_limit: budget::available(&source, std::iter::empty()),
            size: work.state.pixels.size(),
            exif_removed: false,
            source,
            original: load_texture(ctx, original),
            texture: load_texture(ctx, edited),
            working: Some(work),
            worker: Worker::default(),
            dirty_before_job: false,
            preview: None,
        }
    }

    pub fn has_edits(&self) -> bool {
        self.is_dirty() || self.can_undo() || self.can_redo()
    }

    pub fn committed(&self) -> CommittedPixels {
        match &self.working {
            Some(work) => CommittedPixels::Edited(work.state.pixels.clone()),
            None => CommittedPixels::Source(self.source.clone()),
        }
    }

    pub fn discard(&mut self) {
        self.working = None;
        self.preview = None;
        self.texture = self.original.clone();
        self.size = self.source.size();
        self.dirty_before_job = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.working
            .as_ref()
            .map_or(self.dirty_before_job, |work| work.history.is_dirty())
    }

    pub fn can_undo(&self) -> bool {
        self.working
            .as_ref()
            .is_some_and(|work| work.history.can_undo())
    }

    pub fn can_redo(&self) -> bool {
        self.working
            .as_ref()
            .is_some_and(|work| work.history.can_redo())
    }

    pub fn undo(&mut self, ctx: &egui::Context) -> Result<(), Key> {
        if self.can_undo() {
            self.start(ctx, Job::Undo)?;
        }
        Ok(())
    }

    pub fn redo(&mut self, ctx: &egui::Context) -> Result<(), Key> {
        if self.can_redo() {
            self.start(ctx, Job::Redo)?;
        }
        Ok(())
    }

    pub fn annotations(&self) -> Option<&AnnotationDocument> {
        self.working
            .as_ref()
            .map(|work| &work.state.annotations)
            .or(self.preview.as_ref())
    }

    pub fn start(&mut self, ctx: &egui::Context, mut job: Job) -> Result<(), Key> {
        if matches!(job, Job::Edit(_) | Job::Prepare)
            && self.working.is_none()
            && self.source.as_rgba_buffer()?.byte_size() > self.work_limit
        {
            return Err(Key::EditBudgetExceeded);
        }
        if self.exif_removed
            && let Job::Export { request, .. } = &mut job
        {
            request.options.exif_policy = viewrs_codec::ExifPolicy::Strip;
        }
        self.dirty_before_job = self.is_dirty();
        let preview = self
            .working
            .as_ref()
            .map(|work| work.state.annotations.clone());
        self.worker.start(
            ctx.clone(),
            self.source.clone(),
            &mut self.working,
            job,
            self.work_limit,
        )?;
        self.preview = preview;
        Ok(())
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Result<JobOutput, Key>> {
        let result = self.worker.poll(ctx, &mut self.working)?;
        if let Ok(JobOutput::Saved {
            original: true,
            outcome,
        }) = &result
            && !outcome.exif_preserved
        {
            self.exif_removed = true;
        }
        self.preview = None;
        Some(result)
    }
}

pub(super) fn load_texture(ctx: &egui::Context, pixels: egui::ColorImage) -> egui::TextureHandle {
    ctx.load_texture(
        "image",
        pixels,
        egui::TextureOptions {
            magnification: egui::TextureFilter::Nearest,
            ..egui::TextureOptions::LINEAR
        },
    )
}
