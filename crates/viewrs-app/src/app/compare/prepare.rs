use super::super::{Key, document::Snapshot, egui, worker::composite, workspace::color_image};
use std::{
    sync::{Arc, Weak, mpsc},
    thread,
};
use viewrs_annotate::{AnnotationDocument, RasterFontRef};
use viewrs_codec::{CancelToken, DecodeLimits, DecodedMedia};
use viewrs_core::{ImageSize, RgbaBuffer};

pub(super) enum Input {
    Edited(Arc<RgbaBuffer>, AnnotationDocument, Arc<[RasterFontRef]>),
    Media(Arc<DecodedMedia>, usize),
}

impl Input {
    fn prepare(
        &self,
        limits: &DecodeLimits,
        target: Option<ImageSize>,
        cancel: &CancelToken,
    ) -> Result<egui::ColorImage, Key> {
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        let rendered;
        let source;
        let pixels = match self {
            Self::Edited(pixels, doc, fonts) if !doc.annotations().is_empty() => {
                rendered = composite(pixels, doc, fonts, cancel)?;
                &rendered
            }
            Self::Edited(pixels, _, _) => pixels.as_ref(),
            Self::Media(media, index) => {
                let mut frame = 0;
                let raster = match media.as_ref() {
                    DecodedMedia::Vector(svg) => Some(
                        svg.rasterize_svg_with_cancel(
                            target.ok_or(Key::DecodeError)?,
                            limits,
                            cancel,
                        )
                        .map_err(|_| Key::DecodeError)?,
                    ),
                    DecodedMedia::Animated(animation) => {
                        if *index < animation.frames.len() {
                            frame = *index;
                        }
                        None
                    }
                    _ => None,
                };
                source = Snapshot::new(media.clone(), frame, raster)?;
                source.as_rgba_buffer()?
            }
        };
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        Ok(color_image(pixels))
    }
}

type Output = Result<egui::ColorImage, Key>;
struct Job {
    source: Weak<Input>,
    target: Option<ImageSize>,
    cancel: CancelToken,
    result: mpsc::Sender<Output>,
}

pub(in crate::app) struct Worker {
    send: Option<mpsc::SyncSender<Job>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub(super) fn new(ctx: egui::Context, limits: DecodeLimits) -> std::io::Result<Self> {
        let (send, jobs) = mpsc::sync_channel::<Job>(4);
        let thread = thread::Builder::new()
            .name("viewrs-compare".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    if let Some(source) = job.source.upgrade() {
                        let result = std::panic::catch_unwind(|| {
                            source.prepare(&limits, job.target, &job.cancel)
                        })
                        .unwrap_or(Err(Key::DecodeError));
                        if !job.cancel.is_cancelled() {
                            let _ = job.result.send(result);
                        }
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            send: Some(send),
            thread: Some(thread),
        })
    }

    pub(super) fn submit(
        &self,
        input: &Arc<Input>,
        target: Option<ImageSize>,
        cancel: &CancelToken,
    ) -> Result<Option<mpsc::Receiver<Output>>, Key> {
        let (result, receiver) = mpsc::channel();
        let job = Job {
            source: Arc::downgrade(input),
            target,
            cancel: cancel.clone(),
            result,
        };
        match self.send.as_ref().ok_or(Key::DecodeError)?.try_send(job) {
            Ok(()) => Ok(Some(receiver)),
            Err(mpsc::TrySendError::Full(_)) => Ok(None),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(Key::DecodeError),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.send.take();
        if let Some(task) = self.thread.take() {
            let _ = task.join();
        }
    }
}
