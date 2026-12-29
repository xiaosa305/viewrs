use super::document::Snapshot;
use crate::i18n::Key;
use eframe::egui;
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use viewrs_codec::{CancelToken, DecodeError, DecodeLimits, DecodedMedia};
use viewrs_core::ImageSize;

pub(super) type Prepared = (Snapshot, egui::ColorImage);

struct Request {
    media: Arc<DecodedMedia>,
    size: Option<ImageSize>,
    frame: usize,
    cancel: CancelToken,
    generation: u64,
}

pub(super) struct Raster {
    pub(super) limits: DecodeLimits,
    generation: u64,
    active: Option<CancelToken>,
    requests: mpsc::Sender<Option<Request>>,
    results: mpsc::Receiver<(u64, Result<Prepared, Key>)>,
    worker: Option<thread::JoinHandle<()>>,
    desired: Option<(ImageSize, Instant)>,
    failed: bool,
}

impl Raster {
    pub fn new(limits: DecodeLimits, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
        let (requests, jobs) = mpsc::channel::<Option<Request>>();
        let (tx, results) = mpsc::channel();
        let worker = thread::Builder::new().spawn(move || {
            while let Ok(Some(job)) = jobs.recv() {
                if job.cancel.is_cancelled() {
                    continue;
                }
                let result = std::panic::catch_unwind(|| {
                    let raster = if let DecodedMedia::Vector(svg) = job.media.as_ref() {
                        Some(
                            svg.rasterize_svg_with_cancel(
                                job.size.ok_or(Key::DecodeError)?,
                                &limits,
                                &job.cancel,
                            )
                            .map_err(|e| {
                                if matches!(e, DecodeError::LimitExceeded) {
                                    Key::TooLarge
                                } else {
                                    Key::DecodeError
                                }
                            })?,
                        )
                    } else {
                        None
                    };
                    if job.cancel.is_cancelled() {
                        return Err(Key::Cancelled);
                    }
                    let source = Snapshot::new(job.media, job.frame, raster)?;
                    let pixels = source.as_rgba_buffer()?;
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        [pixels.width() as usize, pixels.height() as usize],
                        pixels.as_bytes(),
                    );
                    Ok((source, color))
                })
                .unwrap_or(Err(Key::DecodeError));
                if !job.cancel.is_cancelled() && tx.send((job.generation, result)).is_ok() {
                    wake();
                }
            }
        })?;
        Ok(Self {
            limits,
            generation: 0,
            active: None,
            requests,
            results,
            worker: Some(worker),
            desired: None,
            failed: false,
        })
    }

    pub fn target(&self, intrinsic: ImageSize, scale: f64) -> ImageSize {
        let w = f64::from(intrinsic.width);
        let h = f64::from(intrinsic.height);
        let area = self.limits.max_alloc_bytes / 4;
        let scale = scale
            .min(f64::from(self.limits.max_width) / w)
            .min(f64::from(self.limits.max_height) / h)
            .min((area as f64 / (w * h)).sqrt());
        let width = ((w * scale).round() as u32).clamp(1, self.limits.max_width.max(1));
        let height = ((h * scale).round() as u32).clamp(1, self.limits.max_height.max(1));
        let height = u64::from(height).min(area / u64::from(width)) as u32;
        ImageSize { width, height }
    }

    pub fn cancel(&mut self) {
        if let Some(token) = self.active.take() {
            token.cancel();
        }
        while self.results.try_recv().is_ok() {}
        self.desired = None;
        self.failed = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn running(&self) -> bool {
        self.active.is_some()
    }

    pub fn start(
        &mut self,
        media: Arc<DecodedMedia>,
        size: Option<ImageSize>,
        frame: usize,
    ) -> Result<(), Key> {
        let cancel = CancelToken::new();
        self.requests
            .send(Some(Request {
                media,
                size,
                frame,
                cancel: cancel.clone(),
                generation: self.generation,
            }))
            .map_err(|_| Key::DecodeError)?;
        self.active = Some(cancel);
        Ok(())
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        media: &Arc<DecodedMedia>,
        current: ImageSize,
        target: ImageSize,
        immediate: bool,
        now: Instant,
    ) -> Result<(), Key> {
        if self.desired.map(|(size, _)| size) != Some(target) || (immediate && self.failed) {
            self.cancel();
            self.desired = Some((target, now + Duration::from_millis(120)));
        }
        if current == target || self.active.is_some() || self.failed {
            return Ok(());
        }
        if let Some((_, deadline)) = self.desired
            && !immediate
            && deadline > now
        {
            ctx.request_repaint_after(deadline - now);
            return Ok(());
        }
        self.start(media.clone(), Some(target), 0)
    }

    pub fn poll(&mut self) -> Option<Result<Prepared, Key>> {
        while let Ok((generation, result)) = self.results.try_recv() {
            if self.active.is_some() && generation == self.generation {
                self.active = None;
                self.failed = result.is_err();
                return Some(result);
            }
        }
        None
    }

    pub fn shutdown(&mut self) {
        self.cancel();
        let _ = self.requests.send(None);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_svg_target_respects_dimensions_and_allocation() {
        let mut raster = Raster::new(
            DecodeLimits {
                max_width: 1000,
                max_height: 600,
                max_alloc_bytes: 320000,
                ..Default::default()
            },
            Arc::new(|| {}),
        )
        .unwrap();
        let size = ImageSize {
            width: 100,
            height: 50,
        };
        assert_eq!(
            raster.target(size, 1.5),
            ImageSize {
                width: 150,
                height: 75
            }
        );
        assert_eq!(
            raster.target(size, 8.),
            ImageSize {
                width: 400,
                height: 200
            }
        );
        assert_eq!(
            raster.target(
                ImageSize {
                    width: 1,
                    height: 300
                },
                8.
            ),
            ImageSize {
                width: 2,
                height: 600
            }
        );
        raster.shutdown();
    }

    #[test]
    fn svg_debounce_cancels_old_generation_and_ignores_already_queued_results() {
        let (tx, rx) = mpsc::channel();
        let mut raster = Raster::new(
            DecodeLimits::default(),
            Arc::new(move || {
                let _ = tx.send(());
            }),
        )
        .unwrap();
        let media=Arc::new(viewrs_codec::decode_media_bytes(br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#,None,&DecodeLimits::default(),&CancelToken::new()).unwrap());
        let ctx = egui::Context::default();
        let now = Instant::now();
        let size = ImageSize {
            width: 20,
            height: 10,
        };
        let enlarged = ImageSize {
            width: 80,
            height: 40,
        };
        let newest = ImageSize {
            width: 120,
            height: 60,
        };
        for ms in [0, 119] {
            raster
                .update(
                    &ctx,
                    &media,
                    size,
                    enlarged,
                    false,
                    now + Duration::from_millis(ms),
                )
                .unwrap();
            assert!(!raster.running());
        }
        raster
            .update(
                &ctx,
                &media,
                size,
                enlarged,
                false,
                now + Duration::from_millis(120),
            )
            .unwrap();
        let old = raster.active.clone().unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        raster
            .update(
                &ctx,
                &media,
                size,
                newest,
                false,
                now + Duration::from_millis(121),
            )
            .unwrap();
        assert!(old.is_cancelled());
        assert!(raster.poll().is_none());
        raster
            .update(
                &ctx,
                &media,
                size,
                newest,
                true,
                now + Duration::from_millis(122),
            )
            .unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(raster.poll().unwrap().unwrap().0.size(), newest);
        raster.shutdown();
    }
}
