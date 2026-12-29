use super::target::{self, Plan, Target};
use crate::{app::viewer::decode_error, i18n::Key};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use viewrs_annotate::{AnnotateError, RasterFontRef, rasterize_text_watermark_with_cancel};
use viewrs_codec::{
    DecodeLimits, DecodeOptions, ExifPolicy, ExifWriteStatus, ExportOptions,
    decode_path_with_options,
};
use viewrs_core::{BatchJobSpec, CancelToken, ImageSize, RgbaBuffer, WatermarkSpec};
use viewrs_edit::{ResampleFilter, apply_image_watermark_with_cancel, resize};

pub(super) enum Watermark {
    Text {
        text: String,
        font_size: f64,
        color: [u8; 4],
        size: ImageSize,
    },
    Image(PathBuf),
}

pub(super) struct Job {
    pub inputs: Vec<PathBuf>,
    pub open_paths: Vec<PathBuf>,
    pub spec: BatchJobSpec,
    pub options: ExportOptions,
    pub extension: &'static str,
    pub filter: ResampleFilter,
    pub watermark: Option<Watermark>,
    pub fonts: Arc<[RasterFontRef]>,
    pub icc_enabled: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Item {
    Done,
    Warning(Key),
    Skipped,
    Failed(Key),
}

pub(super) struct Prepared {
    job: Job,
    plan: Plan,
    mark: Option<(RgbaBuffer, WatermarkSpec)>,
}

impl Prepared {
    pub(super) fn overwrite_paths(&self) -> &[PathBuf] {
        &self.plan.overwrites
    }
}

impl Job {
    fn decode_options(&self) -> DecodeOptions {
        DecodeOptions {
            icc_enabled: self.icc_enabled,
        }
    }

    fn prepare_watermark(
        &self,
        cancel: &CancelToken,
    ) -> Result<Option<(RgbaBuffer, WatermarkSpec)>, Key> {
        let spec = match (&self.watermark, self.spec.watermark) {
            (None, None) => return Ok(None),
            (Some(_), Some(spec)) if (0.0..=1.0).contains(&spec.opacity) && spec.opacity > 0.0 => {
                spec
            }
            _ => return Err(Key::BatchWatermarkFailed),
        };
        let image = match &self.watermark {
            Some(Watermark::Text {
                text,
                font_size,
                color,
                size,
            }) => rasterize_text_watermark_with_cancel(
                text,
                *font_size,
                *color,
                *size,
                &self.fonts,
                cancel,
            )
            .map_err(|error| match error {
                AnnotateError::MissingGlyph(_) => Key::MissingGlyph,
                AnnotateError::Cancelled => Key::Cancelled,
                _ => Key::BatchWatermarkFailed,
            })?,
            Some(Watermark::Image(path)) => {
                let limits = DecodeLimits {
                    max_alloc_bytes: 64 * 1024 * 1024,
                    ..Default::default()
                };
                decode_path_with_options(path, &limits, self.decode_options(), cancel)
                    .map_err(|_| Key::BatchWatermarkFailed)?
                    .into_rgba_buffer()
            }
            None => return Err(Key::BatchWatermarkFailed),
        };
        for row in image.as_bytes().chunks_exact(image.width() as usize * 4) {
            if cancel.is_cancelled() {
                return Err(Key::Cancelled);
            }
            if row
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| f32::from(pixel[3]) * spec.opacity >= 0.5)
            {
                return Ok(Some((image, spec)));
            }
        }
        Err(Key::BatchWatermarkFailed)
    }
}

pub(super) fn preflight(mut job: Job, cancel: &CancelToken) -> Result<Prepared, Key> {
    if cancel.is_cancelled() {
        return Err(Key::Cancelled);
    }
    let first = job.inputs.first().ok_or(Key::InvalidPath)?;
    if job.spec.output_dir.is_none() {
        job.spec.output_dir = Some(
            first
                .parent()
                .ok_or(Key::InvalidPath)?
                .join("viewrs-output"),
        );
    }
    let mark = std::panic::catch_unwind(|| job.prepare_watermark(cancel))
        .map_err(|_| Key::BatchWatermarkFailed)??;
    let plan = target::plan(&job, cancel)?;
    if cancel.is_cancelled() {
        return Err(Key::Cancelled);
    }
    Ok(Prepared { job, plan, mark })
}

fn process(
    job: &Job,
    source: &Path,
    target: &Target,
    mark: Option<&(RgbaBuffer, WatermarkSpec)>,
    cancel: &CancelToken,
) -> Result<Item, Key> {
    let limits = DecodeLimits::default();
    let decoded = decode_path_with_options(source, &limits, job.decode_options(), cancel)
        .map_err(decode_error)?;
    let mut options = job.options.clone();
    if options.exif_policy == ExifPolicy::PreserveNormalized {
        options.raw_exif = decoded.raw_exif().map(<[u8]>::to_vec);
    }
    let mut image = decoded.into_rgba_buffer();
    if let Some(spec) = job.spec.resize {
        let size = spec
            .output_size(image.size())
            .ok_or(Key::BatchResizeFailed)?;
        if size.width > limits.max_width
            || size.height > limits.max_height
            || u64::from(size.width) * u64::from(size.height) > limits.max_alloc_bytes / 4
        {
            return Err(Key::TooLarge);
        }
        if image.size() != size {
            image = resize(&image, size, job.filter, cancel).map_err(|_| Key::BatchResizeFailed)?;
        }
    }
    if let Some((watermark, spec)) = mark {
        image = apply_image_watermark_with_cancel(&image, watermark, *spec, cancel)
            .map_err(|_| Key::BatchWatermarkFailed)?;
    }
    let outcome = target.save(source, &image, &options, cancel)?;
    Ok(match outcome.exif_status {
        ExifWriteStatus::SkippedUnsupportedFormat
        | ExifWriteStatus::FallbackStrippedMalformed
        | ExifWriteStatus::FallbackStrippedTooLarge => {
            Item::Warning(crate::app::export::exif_message(outcome.exif_status))
        }
        _ => Item::Done,
    })
}

pub(super) fn run(prepared: Prepared, cancel: &CancelToken, mut report: impl FnMut(&Path, Item)) {
    let Prepared { job, plan, mark } = prepared;
    let locks = plan.lock_inputs(cancel);
    for (source, target) in job.inputs.iter().zip(plan.targets) {
        if cancel.is_cancelled() {
            break;
        }
        let result = match target {
            Ok(None) => Ok(Item::Skipped),
            Ok(Some(target)) => std::panic::catch_unwind(|| {
                target.check_source(source, locks.is_ok())?;
                process(&job, source, &target, mark.as_ref(), cancel)
            })
            .unwrap_or(Err(Key::BatchWorkerError)),
            Err(error) => Err(error),
        };
        match result {
            Ok(item) => report(source, item),
            Err(_) if cancel.is_cancelled() => break,
            Err(error) => report(source, Item::Failed(error)),
        }
    }
}
