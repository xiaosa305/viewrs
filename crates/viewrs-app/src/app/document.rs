use std::sync::Arc;

use eframe::egui;
use viewrs_annotate::{AnnotateCommand, AnnotationDocument};
use viewrs_codec::DecodedImage;
use viewrs_core::{Command, CommandStack, ImageSize, RgbaBuffer};
use viewrs_edit::EditCommand;

use super::worker::{Job, Worker};
use crate::i18n::Key;

pub(super) struct DocumentState {
    pub pixels: RgbaBuffer,
    pub annotations: AnnotationDocument,
}

pub(super) enum DocumentCommand {
    Edit(EditCommand),
    #[cfg_attr(not(test), allow(dead_code))]
    Annotate(AnnotateCommand),
    GeometryAndAnnotate {
        edit: EditCommand,
        annotate: AnnotateCommand,
    },
}

impl DocumentCommand {
    fn transition(&mut self, state: &mut DocumentState, apply: bool) -> Result<(), Key> {
        fn run<T>(cmd: &mut impl Command<T>, target: &mut T, apply: bool) -> Result<(), Key> {
            if apply {
                cmd.apply(target)
            } else {
                cmd.undo(target)
            }
            .map_err(|_| Key::EditFailed)
        }

        match self {
            Self::Edit(edit) => run(edit, &mut state.pixels, apply),
            Self::Annotate(annotate) => run(annotate, &mut state.annotations, apply),
            Self::GeometryAndAnnotate { edit, annotate } => {
                // 几何命令只使用 replace_all。先交换标注快照，像素失败时反向交换无需再次分配。
                run(annotate, &mut state.annotations, apply)?;
                if let Err(error) = run(edit, &mut state.pixels, apply) {
                    run(annotate, &mut state.annotations, !apply)?;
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
    pub fn new(source: &DecodedImage) -> Self {
        Self {
            state: DocumentState {
                pixels: source.as_rgba_buffer().clone(),
                annotations: AnnotationDocument::default(),
            },
            history: CommandStack::default(),
        }
    }
}

pub(super) struct EditSession {
    pub source: Arc<DecodedImage>,
    pub size: ImageSize,
    pub texture: egui::TextureHandle,
    pub original: egui::TextureHandle,
    pub working: Option<WorkingDocument>,
    pub worker: Worker,
    dirty_before_job: bool,
}

impl EditSession {
    pub fn new(source: Arc<DecodedImage>, texture: egui::TextureHandle) -> Self {
        Self {
            size: source.size(),
            source,
            original: texture.clone(),
            texture,
            working: None,
            worker: Worker::default(),
            dirty_before_job: false,
        }
    }

    pub fn discard(&mut self) {
        self.working = None;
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

    pub fn start(&mut self, ctx: &egui::Context, job: Job) -> Result<(), Key> {
        self.dirty_before_job = self.is_dirty();
        self.worker
            .start(ctx.clone(), self.source.clone(), &mut self.working, job)
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Result<(), Key>> {
        let result = self.worker.poll(ctx, &mut self.working)?;
        Some(result.map(|pixels| {
            if let Some(work) = &self.working {
                self.size = work.state.pixels.size();
                self.texture = load_texture(ctx, pixels);
            }
        }))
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
