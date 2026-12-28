use viewrs_core::{CancelToken, ImageSize, RgbaBuffer};
use viewrs_edit::{
    ColorAdjustments, EditError, FilterPreset, apply_color_adjustments_with_cancel,
    apply_filter_preset_with_cancel, compute_histogram_with_cancel, sample_pixel,
};

fn sample() -> Result<RgbaBuffer, EditError> {
    Ok(RgbaBuffer::new(
        ImageSize {
            width: 2,
            height: 2,
        },
        vec![
            60, 100, 140, 0, 240, 100, 40, 64, 5, 10, 200, 128, 170, 60, 80, 255,
        ],
    )?)
}

#[test]
fn neutral_and_nonfinite_adjustments_preserve_every_byte() -> Result<(), EditError> {
    let image = sample()?;
    let token = CancelToken::new();
    let invalid = ColorAdjustments {
        exposure: f32::INFINITY,
        brightness: f32::NEG_INFINITY,
        contrast: f32::NAN,
        saturation: f32::NAN,
        temperature: f32::INFINITY,
        tint: f32::NAN,
        sharpen: f32::INFINITY,
    };
    for settings in [ColorAdjustments::default(), invalid] {
        assert!(settings.is_identity());
        assert_eq!(
            apply_color_adjustments_with_cancel(&image, &settings, &token)?,
            image
        );
    }
    assert_eq!(
        apply_filter_preset_with_cancel(&image, FilterPreset::Original, &token)?,
        image
    );
    Ok(())
}

#[test]
fn each_adjustment_changes_rgb_and_preserves_each_alpha() -> Result<(), EditError> {
    let image = sample()?;
    let token = CancelToken::new();
    let neutral = ColorAdjustments::default();
    for (settings, expected) in [
        (
            ColorAdjustments {
                exposure: 1.0,
                ..neutral
            },
            [120, 200, 255],
        ),
        (
            ColorAdjustments {
                brightness: 100.0,
                ..neutral
            },
            [255; 3],
        ),
        (
            ColorAdjustments {
                contrast: -100.0,
                ..neutral
            },
            [128; 3],
        ),
        (
            ColorAdjustments {
                saturation: -100.0,
                ..neutral
            },
            [94; 3],
        ),
        (
            ColorAdjustments {
                temperature: 50.0,
                ..neutral
            },
            [85, 100, 115],
        ),
        (
            ColorAdjustments {
                tint: 50.0,
                ..neutral
            },
            [60, 75, 140],
        ),
        (
            ColorAdjustments {
                sharpen: 100.0,
                ..neutral
            },
            [0, 190, 180],
        ),
    ] {
        assert!(!settings.is_identity());
        let output = apply_color_adjustments_with_cancel(&image, &settings, &token)?;
        assert_eq!(&output.as_bytes()[..3], expected, "{settings:?}");
        assert!(
            output
                .as_bytes()
                .iter()
                .skip(3)
                .step_by(4)
                .copied()
                .eq([0, 64, 128, 255])
        );
    }
    Ok(())
}

#[test]
fn controls_saturate_at_bounds_and_sharpen_repeats_edges() -> Result<(), EditError> {
    let settings = ColorAdjustments {
        exposure: 100.0,
        brightness: -300.0,
        contrast: 200.0,
        saturation: 150.0,
        temperature: -200.0,
        tint: 200.0,
        sharpen: 110.0,
    };
    assert_eq!(
        settings.clamp(),
        ColorAdjustments {
            exposure: 5.0,
            brightness: -100.0,
            contrast: 100.0,
            saturation: 100.0,
            temperature: -100.0,
            tint: 100.0,
            sharpen: 100.0
        }
    );
    let image = RgbaBuffer::new_filled(
        ImageSize {
            width: 1,
            height: 1,
        },
        [64, 10, 200, 128],
    )?;
    let token = CancelToken::new();
    let sharpen = ColorAdjustments {
        sharpen: 100.0,
        ..Default::default()
    };
    assert_eq!(
        apply_color_adjustments_with_cancel(&image, &sharpen, &token)?,
        image
    );
    let dark = ColorAdjustments {
        exposure: -10.0,
        sharpen: -10.0,
        ..Default::default()
    };
    assert_eq!(dark.clamp().exposure, -5.0);
    assert_eq!(dark.clamp().sharpen, 0.0);
    assert_eq!(
        apply_color_adjustments_with_cancel(&image, &dark, &token)?.as_bytes(),
        [2, 0, 6, 128]
    );
    Ok(())
}

#[test]
fn presets_have_distinct_tones_and_preserve_every_alpha() -> Result<(), EditError> {
    let image = sample()?;
    let token = CancelToken::new();
    for (preset, expected) in [
        (FilterPreset::Original, [60, 100, 140]),
        (FilterPreset::Grayscale, [94, 94, 94]),
        (FilterPreset::Sepia, [127, 113, 88]),
        (FilterPreset::Cool, [45, 100, 155]),
        (FilterPreset::Warm, [75, 100, 125]),
        (FilterPreset::HighContrast, [40, 92, 144]),
    ] {
        let output = apply_filter_preset_with_cancel(&image, preset, &token)?;
        assert_eq!(&output.as_bytes()[..3], expected, "{preset:?}");
        assert!(
            output
                .as_bytes()
                .iter()
                .skip(3)
                .step_by(4)
                .copied()
                .eq([0, 64, 128, 255])
        );
    }
    Ok(())
}

#[test]
fn histogram_uses_rec709_and_includes_transparent_pixels() -> Result<(), EditError> {
    let image = RgbaBuffer::new(
        ImageSize {
            width: 2,
            height: 2,
        },
        vec![
            255, 0, 0, 0, 0, 255, 0, 64, 0, 0, 255, 128, 255, 255, 255, 255,
        ],
    )?;
    let token = CancelToken::new();
    let histogram = compute_histogram_with_cancel(&image, &token)?;
    assert_eq!(histogram.total_pixels, 4);
    for bins in [&histogram.r, &histogram.g, &histogram.b, &histogram.luma] {
        assert_eq!(bins.iter().sum::<u32>(), 4);
    }
    for bin in [54, 182, 18, 255] {
        assert_eq!(histogram.luma[bin], 1);
    }
    assert_eq!(histogram.r[255], 2);
    assert_eq!(histogram.g[0], 2);
    assert_eq!(histogram.b[255], 2);
    token.cancel();
    assert_eq!(
        compute_histogram_with_cancel(&image, &token),
        Err(EditError::Cancelled)
    );
    Ok(())
}

#[test]
fn samples_use_unmodified_rgba_channels_and_reject_outside_coordinates() -> Result<(), EditError> {
    let image = sample()?;
    let pixel = sample_pixel(&image, 0, 1).ok_or(EditError::InvalidDimensions)?;
    assert_eq!((pixel.x, pixel.y, pixel.rgba), (0, 1, [5, 10, 200, 128]));
    assert_eq!(pixel.hex_rgb(), "#050AC8");
    assert_eq!(pixel.hex_rgba(), "#050AC880");
    assert_eq!(pixel.css_rgb(), "rgb(5, 10, 200)");
    assert_eq!(
        sample_pixel(&image, 1, 1).map(|p| p.rgba),
        Some([170, 60, 80, 255])
    );
    for (x, y) in [(2, 0), (0, 2), (u32::MAX, u32::MAX)] {
        assert!(sample_pixel(&image, x, y).is_none());
    }
    Ok(())
}
