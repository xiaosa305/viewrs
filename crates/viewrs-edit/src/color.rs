use viewrs_core::{CancelToken, RgbaBuffer};

use crate::{EditError, analysis::rec709_luma, check_cancelled};

/// Zero is neutral. Exposure is in [-5, 5] EV, sharpen in [0, 100],
/// and the remaining controls in [-100, 100].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorAdjustments {
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub sharpen: f32,
}

impl ColorAdjustments {
    pub fn clamp(self) -> Self {
        fn bounded(value: f32, min: f32, max: f32) -> f32 {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                0.0
            }
        }
        Self {
            exposure: bounded(self.exposure, -5.0, 5.0),
            brightness: bounded(self.brightness, -100.0, 100.0),
            contrast: bounded(self.contrast, -100.0, 100.0),
            saturation: bounded(self.saturation, -100.0, 100.0),
            temperature: bounded(self.temperature, -100.0, 100.0),
            tint: bounded(self.tint, -100.0, 100.0),
            sharpen: bounded(self.sharpen, 0.0, 100.0),
        }
    }

    pub fn is_identity(&self) -> bool {
        self.clamp() == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FilterPreset {
    #[default]
    Original,
    Grayscale,
    Sepia,
    Cool,
    Warm,
    HighContrast,
}

fn map_rgb(
    source: &RgbaBuffer,
    cancel: &CancelToken,
    transform: impl Fn(usize, usize, [f32; 3]) -> [f32; 3],
) -> Result<RgbaBuffer, EditError> {
    check_cancelled(cancel)?;
    let mut output = RgbaBuffer::new_filled(source.size(), [0; 4])?;
    let width = source.width() as usize;
    let pixels = source.as_bytes().as_chunks::<4>().0;
    for (y, row) in output
        .as_bytes_mut()
        .as_chunks_mut::<4>()
        .0
        .chunks_exact_mut(width)
        .enumerate()
    {
        check_cancelled(cancel)?;
        for (x, out) in row.iter_mut().enumerate() {
            if x.is_multiple_of(4096) {
                check_cancelled(cancel)?;
            }
            let [r, g, b, a] = pixels[y * width + x];
            let rgb = transform(x, y, [r, g, b].map(f32::from));
            out[..3].copy_from_slice(&rgb.map(|value| value.clamp(0.0, 255.0).round() as u8));
            out[3] = a;
        }
        #[cfg(test)]
        if CANCEL_AFTER_ROW.with(|flag| flag.replace(false)) {
            cancel.cancel();
        }
    }
    check_cancelled(cancel)?;
    Ok(output)
}

pub fn apply_color_adjustments_with_cancel(
    source: &RgbaBuffer,
    adjustments: &ColorAdjustments,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    let settings = adjustments.clamp();
    let exposure = settings.exposure.exp2();
    let brightness = settings.brightness * 2.55;
    let contrast = 1.0 + settings.contrast / 100.0;
    let saturation = 1.0 + settings.saturation / 100.0;
    let offsets = [
        settings.temperature * 0.5,
        -settings.tint * 0.5,
        -settings.temperature * 0.5,
    ];
    let sharpen = settings.sharpen / 100.0;
    let width = source.width() as usize;
    let height = source.height() as usize;
    let pixels = source.as_bytes().as_chunks::<4>().0;
    map_rgb(source, cancel, |x, y, mut rgb| {
        if sharpen > 0.0 {
            // Four-neighbor Laplacian. Repeat the nearest edge pixel outside the image.
            let neighbors = [
                y * width + x.saturating_sub(1),
                y * width + (x + 1).min(width - 1),
                y.saturating_sub(1) * width + x,
                (y + 1).min(height - 1) * width + x,
            ];
            for (channel, value) in rgb.iter_mut().enumerate() {
                let sum = neighbors
                    .iter()
                    .map(|&i| f32::from(pixels[i][channel]))
                    .sum::<f32>();
                *value += sharpen * (4.0 * *value - sum);
            }
        }
        for (value, offset) in rgb.iter_mut().zip(offsets) {
            *value = (*value * exposure + brightness - 127.5) * contrast + 127.5 + offset;
        }
        if saturation == 1.0 {
            return rgb;
        }
        let luma = rec709_luma(rgb);
        rgb.map(|value| luma + (value - luma) * saturation)
    })
}

pub fn apply_filter_preset_with_cancel(
    source: &RgbaBuffer,
    preset: FilterPreset,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    let mut settings = ColorAdjustments::default();
    match preset {
        FilterPreset::Original => {}
        FilterPreset::Grayscale => settings.saturation = -100.0,
        FilterPreset::Sepia => {
            return map_rgb(source, cancel, |_, _, [r, g, b]| {
                [
                    0.393 * r + 0.769 * g + 0.189 * b,
                    0.349 * r + 0.686 * g + 0.168 * b,
                    0.272 * r + 0.534 * g + 0.131 * b,
                ]
            });
        }
        FilterPreset::Cool => settings.temperature = -30.0,
        FilterPreset::Warm => settings.temperature = 30.0,
        FilterPreset::HighContrast => settings.contrast = 30.0,
    }
    apply_color_adjustments_with_cancel(source, &settings, cancel)
}

#[cfg(test)]
thread_local! {
    static CANCEL_AFTER_ROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditCommand;
    use viewrs_core::ImageSize;

    #[test]
    fn cancellation_after_first_row_never_publishes_a_partial_command() {
        let image = RgbaBuffer::new_filled(
            ImageSize {
                width: 3,
                height: 2,
            },
            [99, 120, 70, 64],
        )
        .unwrap();
        let original = image.clone();
        let settings = ColorAdjustments {
            exposure: 2.0,
            sharpen: 100.0,
            ..Default::default()
        };
        CANCEL_AFTER_ROW.with(|flag| flag.set(true));
        assert!(matches!(
            EditCommand::color_adjust(&image, &settings, &CancelToken::new()),
            Err(EditError::Cancelled)
        ));
        CANCEL_AFTER_ROW.with(|flag| flag.set(true));
        assert!(matches!(
            EditCommand::filter_preset(&image, FilterPreset::Sepia, &CancelToken::new()),
            Err(EditError::Cancelled)
        ));
        assert_eq!(image, original);
    }
}
