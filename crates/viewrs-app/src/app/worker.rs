use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui;
use viewrs_annotate::{
    AnnotateCommand, AnnotateError, AnnotationDocument, GeometryTransform, RasterFontRef,
    composite_annotations, transform_annotations_with_cancel,
};
use viewrs_codec::{EncodeError, ExifPolicy, ExportOutcome, export_to_path};
use viewrs_core::{CancelToken, ImageSize, PixelRect, RgbaBuffer};
use viewrs_edit::{EditCommand, FlipAxis, PixelRegion, QuarterTurn, ResampleFilter};

use super::document::{DocumentCommand, DocumentState, Snapshot, WorkingDocument};
use super::export::{ExportRequest, check_target};
use crate::{i18n::Key, platform::Platform};

#[cfg(not(test))]
use crate::platform::System;
#[cfg(test)]
pub(super) use tests::TestPlatform as System;

pub(super) enum EditRequest {
    Crop(PixelRect),
    Rotate(QuarterTurn),
    Flip(FlipAxis),
    Resize(ImageSize, ResampleFilter),
    Mosaic(PixelRegion, u32),
    Blur(PixelRegion, u32),
    Color(super::color::Adjustment),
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
            Self::Color(adjustment) => {
                return adjustment
                    .command(source, cancel)
                    .map(DocumentCommand::Edit);
            }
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
    Pick {
        suggested: PathBuf,
        extension: &'static str,
    },
    Copy(Arc<[RasterFontRef]>),
    Export {
        source: PathBuf,
        request: ExportRequest,
        fonts: Arc<[RasterFontRef]>,
    },
}

pub(super) enum JobOutput {
    Prepared,
    Pixels(egui::ColorImage),
    Picked(Option<PathBuf>),
    Copied,
    Confirm(ExportRequest),
    Saved {
        outcome: ExportOutcome,
        original: bool,
    },
}

fn check_cancel(cancel: &CancelToken) -> Result<(), Key> {
    if cancel.is_cancelled() {
        Err(Key::Cancelled)
    } else {
        Ok(())
    }
}

fn compose(
    source: &Snapshot,
    work: Option<&WorkingDocument>,
    fonts: &[RasterFontRef],
    cancel: &CancelToken,
) -> Result<RgbaBuffer, Key> {
    let empty = AnnotationDocument::default();
    let (pixels, annotations) = work.map_or((source.as_rgba_buffer()?, &empty), |doc| {
        (&doc.state.pixels, &doc.state.annotations)
    });
    composite(pixels, annotations, fonts, cancel)
}

pub(super) fn composite(
    pixels: &RgbaBuffer,
    annotations: &AnnotationDocument,
    fonts: &[RasterFontRef],
    cancel: &CancelToken,
) -> Result<RgbaBuffer, Key> {
    composite_annotations(pixels, annotations, fonts, cancel).map_err(|error| match error {
        AnnotateError::Cancelled => Key::Cancelled,
        AnnotateError::MissingGlyph(_) => Key::MissingGlyph,
        _ => Key::CompositeFailed,
    })
}

impl Job {
    fn run<P: Platform>(
        self,
        source_image: &Snapshot,
        working: &mut Option<WorkingDocument>,
        cancel: &CancelToken,
        work_limit: usize,
    ) -> Result<JobOutput, Key> {
        check_cancel(cancel)?;
        match self {
            Self::Pick {
                suggested,
                extension,
            } => {
                let path = P::pick_save_path(&suggested, extension);
                check_cancel(cancel)?;
                Ok(JobOutput::Picked(path))
            }
            Self::Copy(fonts) => {
                let pixels = compose(source_image, working.as_ref(), &fonts, cancel)?;
                check_cancel(cancel)?;
                P::copy_rgba_to_clipboard(&pixels).map_err(|_| Key::CopyFailed)?;
                Ok(JobOutput::Copied)
            }
            Self::Export {
                source,
                mut request,
                fonts,
            } => {
                let confirm = check_target(&source, &mut request).map_err(|_| Key::InvalidPath)?;
                if source_image.animated() && request.original {
                    return Err(Key::AnimationProtected);
                }
                if confirm {
                    check_cancel(cancel)?;
                    return Ok(JobOutput::Confirm(request));
                }
                let pixels = compose(source_image, working.as_ref(), &fonts, cancel)?;
                check_cancel(cancel)?;
                // 合成可能耗时较长。再次确认目标没有在此期间变成原图或其他现有文件。
                let confirm = check_target(&source, &mut request).map_err(|_| Key::InvalidPath)?;
                if source_image.animated() && request.original {
                    return Err(Key::AnimationProtected);
                }
                if confirm {
                    check_cancel(cancel)?;
                    return Ok(JobOutput::Confirm(request));
                }
                let mut options = request.options;
                options.raw_exif = if options.exif_policy == ExifPolicy::PreserveNormalized {
                    source_image.raw_exif().map(<[u8]>::to_vec)
                } else {
                    None
                };
                let outcome =
                    export_to_path(&pixels, &request.path, &options, cancel).map_err(|error| {
                        match error {
                            EncodeError::Cancelled => Key::Cancelled,
                            _ => Key::ExportFailed,
                        }
                    })?;
                if let Some(work) = working {
                    work.history.mark_saved();
                }
                Ok(JobOutput::Saved {
                    outcome,
                    original: request.original,
                })
            }
            Self::Prepare => {
                let pixels = source_image.as_rgba_buffer()?;
                working.get_or_insert_with(|| WorkingDocument::new(pixels));
                check_cancel(cancel)?;
                Ok(JobOutput::Prepared)
            }
            Self::Undo | Self::Redo => {
                let work = working.as_mut().ok_or(Key::EditFailed)?;
                work.begin_change(work_limit, true);
                let WorkingDocument { state, history } = work;
                state.cancel = cancel.clone();
                if matches!(self, Self::Undo) {
                    history.undo(state)?;
                } else {
                    history.redo(state)?;
                }
                Ok(display_pixels(&state.pixels))
            }
            Self::Edit(request) => {
                let pixels = source_image.as_rgba_buffer()?;
                if let EditRequest::Resize(size, _) = &request {
                    let current = working.as_ref().map_or(pixels, |work| &work.state.pixels);
                    let output = (size.width as usize)
                        .saturating_mul(size.height as usize)
                        .saturating_mul(4);
                    if output.saturating_add(current.byte_size()) > work_limit {
                        return Err(Key::EditBudgetExceeded);
                    }
                }
                let mut fresh = working.is_none().then(|| WorkingDocument::new(pixels));
                let work = working.as_mut().or(fresh.as_mut()).ok_or(Key::EditFailed)?;
                work.begin_change(work_limit, false);
                let WorkingDocument { state, history } = work;
                state.cancel = cancel.clone();
                check_cancel(cancel)?;
                let prepared = request.prepare(state, cancel);
                check_cancel(cancel)?;
                history.execute(prepared?, state)?;
                let result = display_pixels(&state.pixels);
                if working.is_none() {
                    *working = fresh;
                }
                Ok(result)
            }
        }
    }
}

// 历史提交后即使收到取消也必须交还与当前修订一致的显示缓冲。
fn display_pixels(pixels: &RgbaBuffer) -> JobOutput {
    JobOutput::Pixels(egui::ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.as_bytes(),
    ))
}

struct Completion {
    id: u64,
    working: Option<WorkingDocument>,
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
        source: Arc<Snapshot>,
        working: &mut Option<WorkingDocument>,
        job: Job,
        work_limit: usize,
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
                let mut working = recv.recv().ok()?;
                let result = catch_unwind(AssertUnwindSafe(|| {
                    job.run::<System>(&source, &mut working, &token, work_limit)
                }))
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
        *working = completion.working;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::Album;
    use std::{io, path::Path};
    use viewrs_codec::{ExportOptions, decode_bytes};

    pub(in crate::app) struct TestPlatform;

    impl Platform for TestPlatform {
        fn fetch_latest_release() -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::Unsupported.into())
        }

        fn open_default_apps_settings() -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn open_external_url(_: &str) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn chinese_font(_: &[&str]) -> Option<egui::FontData> {
            None
        }
        fn move_to_trash(_: &Path) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn pick_folder(_: Option<&Path>) -> Option<PathBuf> {
            None
        }
        fn move_no_replace(source: &Path, target: &Path) -> io::Result<()> {
            crate::platform::System::move_no_replace(source, target)
        }
        fn pick_open_path() -> Option<PathBuf> {
            None
        }
        fn pick_save_path(_: &Path, _: &str) -> Option<PathBuf> {
            None
        }
        fn copy_text_to_clipboard(_text: &str) -> io::Result<()> {
            Ok(())
        }
        fn copy_rgba_to_clipboard(pixels: &RgbaBuffer) -> io::Result<()> {
            assert!(!pixels.as_bytes().is_empty());
            Ok(())
        }
    }

    #[test]
    fn rejected_first_edit_leaves_no_working_document_in_the_session() {
        let image = decode_bytes(
            b"P1\n2 1\n0 1\n",
            None,
            &Default::default(),
            &CancelToken::new(),
        )
        .unwrap();
        let source = Snapshot::new(
            Arc::new(viewrs_codec::DecodedMedia::Static(Arc::new(image))),
            0,
            None,
        )
        .unwrap();
        let ctx = egui::Context::default();
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [2, 1],
            source.as_rgba_buffer().unwrap().as_bytes(),
        );
        let mut session = crate::app::document::EditSession::new(&ctx, (source, color));
        session.work_limit = 7;
        assert_eq!(
            session.start(&ctx, Job::Prepare),
            Err(Key::EditBudgetExceeded)
        );
        assert!(!session.worker.busy());
        session.work_limit = 8;
        session
            .start(&ctx, Job::Edit(EditRequest::Flip(FlipAxis::Horizontal)))
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = session.poll(&ctx) {
                assert!(matches!(result, Err(Key::EditBudgetExceeded)));
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(session.working.is_none());
        assert!(!session.has_edits());
        assert_eq!(session.texture.id(), session.original.id());
    }

    #[test]
    fn cancelled_outputs_do_not_commit_and_overwriting_requires_confirmation() {
        let album = Album::new();
        let source = album.image("photo.pbm");
        let bytes = std::fs::read(&source).unwrap();
        let cancel = CancelToken::new();
        let image = decode_bytes(&bytes, None, &Default::default(), &cancel).unwrap();
        let image = Snapshot::new(
            Arc::new(viewrs_codec::DecodedMedia::Static(Arc::new(image))),
            0,
            None,
        )
        .unwrap();
        let mut work = None;
        let export = |path| Job::Export {
            source: source.clone(),
            request: ExportRequest::new(path, ExportOptions::default()),
            fonts: Arc::default(),
        };
        assert!(matches!(
            export(source.clone()).run::<TestPlatform>(&image, &mut work, &cancel, usize::MAX),
            Ok(JobOutput::Confirm(_))
        ));
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
        let path = album.0.join("copy.png");
        cancel.cancel();
        for job in [
            export(path.clone()),
            Job::Copy(Arc::default()),
            Job::Pick {
                suggested: path.clone(),
                extension: "png",
            },
        ] {
            assert!(matches!(
                job.run::<TestPlatform>(&image, &mut work, &cancel, usize::MAX),
                Err(Key::Cancelled)
            ));
        }
        assert!(!path.exists() && work.is_none());
    }
}
