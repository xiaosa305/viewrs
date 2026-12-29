use crate::{EditError, ResampleFilter, check_cancelled, resize};
use viewrs_core::{BatchResizeSpec, CancelToken, RgbaBuffer, WatermarkAnchor, WatermarkSpec};

fn blend(dst: &mut [u8; 4], src: [u8; 4], opacity: f64) {
    let ink = f64::from(src[3]) * opacity;
    if ink == 0.0 {
        return;
    }
    let base = f64::from(dst[3]) * (1.0 - ink / 255.0);
    let alpha = ink + base;
    for c in 0..3 {
        dst[c] = ((f64::from(src[c]) * ink + f64::from(dst[c]) * base) / alpha).round() as u8;
    }
    dst[3] = alpha.round() as u8;
}

/// Composites straight RGBA8 without mutating either input on cancellation.
/// Margins leave at least one usable pixel on each axis.
pub fn apply_image_watermark_with_cancel(
    source: &RgbaBuffer,
    watermark: &RgbaBuffer,
    spec: WatermarkSpec,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    use WatermarkAnchor::*;
    check_cancelled(cancel)?;
    if !(0.0..=1.0).contains(&spec.opacity) {
        return Err(EditError::InvalidParameter);
    }
    let mx = spec.margin.min((source.width() - 1) / 2);
    let my = spec.margin.min((source.height() - 1) / 2);
    let width = source.width() - 2 * mx;
    let height = source.height() - 2 * my;
    let scaled;
    let mark = if watermark.width() > width || watermark.height() > height {
        let size = BatchResizeSpec::Fixed {
            width,
            height,
            keep_aspect: true,
        }
        .output_size(watermark.size())
        .ok_or(EditError::InvalidDimensions)?;
        scaled = resize(watermark, size, ResampleFilter::Bilinear, cancel)?;
        // A sparse mark can disappear entirely during downsampling.
        let mut visible = false;
        for row in scaled.as_bytes().chunks_exact(size.width as usize * 4) {
            check_cancelled(cancel)?;
            if row
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| f32::from(pixel[3]) * spec.opacity >= 0.5)
            {
                visible = true;
                break;
            }
        }
        if !visible && spec.opacity > 0.0 {
            return Err(EditError::InvalidParameter);
        }
        &scaled
    } else {
        watermark
    };
    let dx = width - mark.width();
    let dy = height - mark.height();
    let left = mx
        + match spec.anchor {
            TopLeft | CenterLeft | BottomLeft | Tile => 0,
            TopCenter | Center | BottomCenter => dx / 2,
            TopRight | CenterRight | BottomRight => dx,
        };
    let top = my
        + match spec.anchor {
            TopLeft | TopCenter | TopRight | Tile => 0,
            CenterLeft | Center | CenterRight => dy / 2,
            BottomLeft | BottomCenter | BottomRight => dy,
        };
    let (w, h) = if spec.anchor == Tile {
        (width, height)
    } else {
        (mark.width(), mark.height())
    };
    let mut output = Vec::new();
    output
        .try_reserve_exact(source.byte_size())
        .map_err(|_| EditError::AllocationFailed)?;
    let ink = mark.as_bytes().as_chunks::<4>().0;
    let stride = source.width() as usize * 4;
    for (y, row) in source.as_bytes().chunks_exact(stride).enumerate() {
        check_cancelled(cancel)?;
        let start = output.len();
        output.extend_from_slice(row);
        if !(top..top + h).contains(&(y as u32)) {
            continue;
        }
        let pixels = output[start..].as_chunks_mut::<4>().0;
        let line = ((y as u32 - top) % mark.height()) as usize * mark.width() as usize;
        for (x, pixel) in pixels[left as usize..(left + w) as usize]
            .iter_mut()
            .enumerate()
        {
            if x % 4096 == 0 {
                check_cancelled(cancel)?;
            }
            blend(
                pixel,
                ink[line + x % mark.width() as usize],
                spec.opacity.into(),
            );
        }
    }
    check_cancelled(cancel)?;
    Ok(RgbaBuffer::new(source.size(), output)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use WatermarkAnchor::*;
    use viewrs_core::ImageSize;

    fn image(width: u32, height: u32, color: [u8; 4]) -> RgbaBuffer {
        RgbaBuffer::new_filled(ImageSize { width, height }, color).unwrap()
    }

    #[test]
    fn grid_and_tiling_respect_margins() {
        let source = image(5, 5, [0; 4]);
        let mark = image(1, 1, [255; 4]);
        for (index, anchor) in [
            TopLeft,
            TopCenter,
            TopRight,
            CenterLeft,
            Center,
            CenterRight,
            BottomLeft,
            BottomCenter,
            BottomRight,
            Tile,
        ]
        .into_iter()
        .enumerate()
        {
            let output = apply_image_watermark_with_cancel(
                &source,
                &mark,
                WatermarkSpec {
                    anchor,
                    margin: 1,
                    opacity: 1.0,
                },
                &CancelToken::new(),
            )
            .unwrap();
            for (i, p) in output.as_bytes().as_chunks::<4>().0.iter().enumerate() {
                let expected = if anchor == Tile {
                    (1..=3).contains(&(i % 5)) && (1..=3).contains(&(i / 5))
                } else {
                    i == 6 + index % 3 + index / 3 * 5
                };
                assert_eq!(p[3] == 255, expected);
            }
        }
    }

    #[test]
    fn straight_alpha_and_opacity() {
        let source = image(1, 1, [0, 0, 255, 128]);
        let mark = image(1, 1, [255, 0, 0, 255]);
        let apply = |opacity| {
            apply_image_watermark_with_cancel(
                &source,
                &mark,
                WatermarkSpec {
                    anchor: Center,
                    margin: 0,
                    opacity,
                },
                &CancelToken::new(),
            )
        };
        assert_eq!(apply(0.0).unwrap(), source);
        assert_eq!(apply(0.5).unwrap().as_bytes(), [170, 0, 85, 192]);
        assert_eq!(apply(1.0).unwrap(), mark);
        assert_eq!(apply(f32::NAN), Err(EditError::InvalidParameter));
    }

    #[test]
    fn downscales_large_marks_on_tiny_images_and_cancels() {
        let mark = image(64, 32, [255, 0, 0, 128]);
        let cancel = CancelToken::new();
        let apply = |n, margin| {
            apply_image_watermark_with_cancel(
                &image(n, n, [0; 4]),
                &mark,
                WatermarkSpec {
                    anchor: BottomRight,
                    margin,
                    opacity: 1.0,
                },
                &cancel,
            )
        };
        let result = apply(16, 0).unwrap();
        assert_eq!(
            result
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count(),
            16 * 8
        );
        assert_eq!(apply(1, u32::MAX).unwrap().as_bytes(), [255, 0, 0, 128]);
        assert!(apply(16, u32::MAX).is_ok());
        cancel.cancel();
        assert_eq!(apply(1, 0), Err(EditError::Cancelled));
    }
}
