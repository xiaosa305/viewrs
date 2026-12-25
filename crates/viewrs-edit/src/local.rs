use viewrs_core::{CancelToken, ImagePoint, ImageSize, PixelRect, RgbaBuffer};

use crate::{
    EditError, check_cancelled,
    resize::{premultiply, straight},
};

#[derive(Clone, Debug, PartialEq)]
pub enum PixelRegion {
    Rect(PixelRect),
    BrushStroke {
        points: Vec<ImagePoint>,
        radius: f64,
    },
}

fn bounds(
    points: &[ImagePoint],
    radius: f64,
    size: ImageSize,
    cancel: &CancelToken,
) -> Result<PixelRect, EditError> {
    if points.is_empty() || !radius.is_finite() || radius <= 0.0 {
        return Err(EditError::InvalidParameter);
    }
    let (mut x, mut y, mut right, mut bottom) = (size.width, size.height, 0, 0);
    for p in points {
        check_cancelled(cancel)?;
        if !p.x.is_finite() || !p.y.is_finite() {
            return Err(EditError::InvalidParameter);
        }
        x = x.min((p.x - radius).floor() as u32);
        y = y.min((p.y - radius).floor() as u32);
        right = right.max((p.x + radius).ceil() as u32).min(size.width);
        bottom = bottom.max((p.y + radius).ceil() as u32).min(size.height);
    }
    if right <= x || bottom <= y {
        return Err(EditError::EmptyRegion);
    }
    Ok(PixelRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

// 按线段各自的外接矩形扫描，像素中心到有限线段的距离同时涵盖圆头与单点。
fn brush_mask(
    rect: PixelRect,
    points: &[ImagePoint],
    radius: f64,
    cancel: &CancelToken,
) -> Result<Vec<bool>, EditError> {
    let count = rect.width as usize * rect.height as usize;
    let mut mask = Vec::new();
    mask.try_reserve_exact(count)
        .map_err(|_| EditError::AllocationFailed)?;
    mask.resize(count, false);
    let mut hit = false;
    let mut a = points[0];
    for &b in points {
        check_cancelled(cancel)?;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length = dx.hypot(dy);
        if !length.is_finite() {
            return Err(EditError::InvalidParameter);
        }
        let (ux, uy) = if length == 0.0 {
            (0.0, 0.0)
        } else {
            (dx / length, dy / length)
        };
        let x0 = ((a.x.min(b.x) - radius).floor() as u32).max(rect.x);
        let x1 = ((a.x.max(b.x) + radius).ceil() as u32).min(rect.x + rect.width);
        let y0 = ((a.y.min(b.y) - radius).floor() as u32).max(rect.y);
        let y1 = ((a.y.max(b.y) + radius).ceil() as u32).min(rect.y + rect.height);
        for y in y0..y1 {
            check_cancelled(cancel)?;
            for x in x0..x1 {
                if x.is_multiple_of(4096) {
                    check_cancelled(cancel)?;
                }
                let px = x as f64 + 0.5 - a.x;
                let py = y as f64 + 0.5 - a.y;
                let t = (px * ux + py * uy).clamp(0.0, length);
                if (px - t * ux).hypot(py - t * uy) <= radius {
                    mask[(y - rect.y) as usize * rect.width as usize + (x - rect.x) as usize] =
                        true;
                    hit = true;
                }
            }
        }
        a = b;
    }
    if !hit {
        return Err(EditError::EmptyRegion);
    }
    Ok(mask)
}

fn filtered_patch(
    source: &RgbaBuffer,
    region: &PixelRegion,
    amount: u32,
    cancel: &CancelToken,
    filter: fn(&mut RgbaBuffer, usize, &CancelToken) -> Result<(), EditError>,
) -> Result<(PixelRect, RgbaBuffer), EditError> {
    check_cancelled(cancel)?;
    if amount == 0 {
        return Err(EditError::InvalidParameter);
    }
    let (rect, mask) = match region {
        PixelRegion::Rect(rect) => (
            rect.clip_to(source.size()).ok_or(EditError::EmptyRegion)?,
            None,
        ),
        PixelRegion::BrushStroke { points, radius } => {
            let rect = bounds(points, *radius, source.size(), cancel)?;
            (rect, Some(brush_mask(rect, points, *radius, cancel)?))
        }
    };
    let mut patch = source.extract_region(rect)?;
    filter(&mut patch, amount as usize, cancel)?;
    if let Some(mask) = mask {
        let original = source.as_bytes().as_chunks::<4>().0;
        let pixels = patch.as_bytes_mut().as_chunks_mut::<4>().0;
        let width = rect.width as usize;
        for (i, selected) in mask.into_iter().enumerate() {
            if i.is_multiple_of(4096) {
                check_cancelled(cancel)?;
            }
            if !selected {
                pixels[i] = original[(rect.y as usize + i / width) * source.width() as usize
                    + rect.x as usize
                    + i % width];
            }
        }
    }
    check_cancelled(cancel)?;
    Ok((rect, patch))
}

fn mosaic(patch: &mut RgbaBuffer, block: usize, cancel: &CancelToken) -> Result<(), EditError> {
    if block == 1 {
        return Ok(());
    }
    let width = patch.width() as usize;
    let height = patch.height() as usize;
    let pixels = patch.as_bytes_mut().as_chunks_mut::<4>().0;
    for y in (0..height).step_by(block) {
        let bottom = y.saturating_add(block).min(height);
        for x in (0..width).step_by(block) {
            let right = x.saturating_add(block).min(width);
            let mut sum = [0.0; 4];
            for row in y..bottom {
                check_cancelled(cancel)?;
                for &pixel in &pixels[row * width + x..row * width + right] {
                    let sample = premultiply(pixel);
                    for c in 0..4 {
                        sum[c] += sample[c];
                    }
                }
            }
            let count = ((bottom - y) * (right - x)) as f64;
            let mean = straight(sum.map(|v| v / count));
            for row in y..bottom {
                check_cancelled(cancel)?;
                pixels[row * width + x..row * width + right].fill(mean);
            }
        }
    }
    Ok(())
}

fn blur_line(
    line: &[[u8; 4]],
    radius: usize,
    pixels: &mut [[u8; 4]],
    stride: usize,
    cancel: &CancelToken,
) -> Result<(), EditError> {
    let mut sum = [0.0; 4];
    let (mut left, mut right) = (0, 0);
    for i in 0..line.len() {
        if i.is_multiple_of(4096) {
            check_cancelled(cancel)?;
        }
        while right <= i.saturating_add(radius) && right < line.len() {
            if right.is_multiple_of(4096) {
                check_cancelled(cancel)?;
            }
            let sample = premultiply(line[right]);
            for c in 0..4 {
                sum[c] += sample[c];
            }
            right += 1;
        }
        if left < i.saturating_sub(radius) {
            let sample = premultiply(line[left]);
            for c in 0..4 {
                sum[c] -= sample[c];
            }
            left += 1;
        }
        pixels[i * stride] = straight(sum.map(|v| v / (right - left) as f64));
    }
    Ok(())
}

fn blur(patch: &mut RgbaBuffer, radius: usize, cancel: &CancelToken) -> Result<(), EditError> {
    let width = patch.width() as usize;
    let height = patch.height() as usize;
    let pixels = patch.as_bytes_mut().as_chunks_mut::<4>().0;
    let mut line = Vec::new();
    line.try_reserve_exact(width.max(height))
        .map_err(|_| EditError::AllocationFailed)?;
    for _ in 0..3 {
        for row in pixels.chunks_exact_mut(width) {
            check_cancelled(cancel)?;
            line.clear();
            line.extend_from_slice(row);
            blur_line(&line, radius, row, 1, cancel)?;
        }
        #[cfg(test)]
        CANCEL_AFTER_ROWS.with(|flag| {
            if flag.replace(false) {
                cancel.cancel()
            }
        });
        for x in 0..width {
            check_cancelled(cancel)?;
            line.clear();
            line.extend(pixels[x..].iter().step_by(width).copied());
            blur_line(&line, radius, &mut pixels[x..], width, cancel)?;
        }
    }
    Ok(())
}

pub(crate) fn mosaic_patch(
    source: &RgbaBuffer,
    region: &PixelRegion,
    block_size: u32,
    cancel: &CancelToken,
) -> Result<(PixelRect, RgbaBuffer), EditError> {
    filtered_patch(source, region, block_size, cancel, mosaic)
}

pub(crate) fn blur_patch(
    source: &RgbaBuffer,
    region: &PixelRegion,
    radius: u32,
    cancel: &CancelToken,
) -> Result<(PixelRect, RgbaBuffer), EditError> {
    filtered_patch(source, region, radius, cancel, blur)
}

/// 以裁剪后的包围盒左上角为分块原点，仅覆盖遮罩内像素。
pub fn apply_mosaic(
    target: &mut RgbaBuffer,
    region: &PixelRegion,
    block_size: u32,
    cancel: &CancelToken,
) -> Result<(), EditError> {
    let (rect, patch) = mosaic_patch(target, region, block_size, cancel)?;
    check_cancelled(cancel)?;
    Ok(target.blit_region(rect.x, rect.y, &patch)?)
}

/// 在裁剪后的包围盒内进行三轮水平和垂直盒式模糊，仅覆盖遮罩内像素。
pub fn apply_blur(
    target: &mut RgbaBuffer,
    region: &PixelRegion,
    radius: u32,
    cancel: &CancelToken,
) -> Result<(), EditError> {
    let (rect, patch) = blur_patch(target, region, radius, cancel)?;
    check_cancelled(cancel)?;
    Ok(target.blit_region(rect.x, rect.y, &patch)?)
}

#[cfg(test)]
thread_local! {
    static CANCEL_AFTER_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> PixelRegion {
        PixelRegion::Rect(PixelRect {
            x: 1,
            y: 1,
            width: 3,
            height: 3,
        })
    }

    fn impulse() -> RgbaBuffer {
        let mut image = RgbaBuffer::new_filled(
            ImageSize {
                width: 5,
                height: 5,
            },
            [0, 0, 0, 255],
        )
        .unwrap();
        image.as_bytes_mut()[12 * 4] = 255;
        image
    }

    #[test]
    fn rectangle_single_dot_and_segment_only_replace_selected_pixels() {
        let regions = [
            rect(),
            PixelRegion::BrushStroke {
                points: vec![ImagePoint { x: 2.5, y: 2.5 }],
                radius: 1.1,
            },
            PixelRegion::BrushStroke {
                points: vec![ImagePoint { x: 0.5, y: 0.5 }, ImagePoint { x: 4.5, y: 4.5 }],
                radius: 0.4,
            },
        ];
        for op in [apply_mosaic, apply_blur] {
            for (id, region) in regions.iter().enumerate() {
                let mut image = impulse();
                let before = image.clone();
                op(&mut image, region, 5, &CancelToken::new()).unwrap();
                for (i, (old, new)) in before
                    .as_bytes()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(image.as_bytes().as_chunks::<4>().0.iter())
                    .enumerate()
                {
                    let (x, y) = (i % 5, i / 5);
                    let selected = match id {
                        0 => (1..4).contains(&x) && (1..4).contains(&y),
                        1 => x.abs_diff(2) + y.abs_diff(2) <= 1,
                        _ => x == y,
                    };
                    if selected {
                        assert_ne!(old, new);
                    } else {
                        assert_eq!(old, new);
                    }
                }
            }
        }
    }

    #[test]
    fn mosaic_clips_partial_blocks_and_averages_in_premultiplied_space() {
        let mut image = RgbaBuffer::new(
            ImageSize {
                width: 3,
                height: 1,
            },
            vec![200, 0, 0, 255, 0, 0, 255, 0, 5, 6, 7, 255],
        )
        .unwrap();
        let region = PixelRegion::Rect(PixelRect {
            x: 0,
            y: 0,
            width: u32::MAX,
            height: 5,
        });
        apply_mosaic(&mut image, &region, 2, &CancelToken::new()).unwrap();
        assert_eq!(
            image.as_bytes(),
            [200, 0, 0, 128, 200, 0, 0, 128, 5, 6, 7, 255]
        );
    }

    #[test]
    fn blur_three_rounds_use_truncated_windows() {
        let mut image = RgbaBuffer::new(
            ImageSize {
                width: 3,
                height: 1,
            },
            vec![0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255],
        )
        .unwrap();
        let region = PixelRegion::Rect(PixelRect {
            x: 0,
            y: 0,
            width: 3,
            height: 1,
        });
        apply_blur(&mut image, &region, 1, &CancelToken::new()).unwrap();
        // [128,85,128] -> [107,114,107] -> [111,109,111]
        assert_eq!(
            image.as_bytes(),
            [111, 0, 0, 255, 109, 0, 0, 255, 111, 0, 0, 255]
        );
    }

    #[test]
    fn failures_and_cancellation_do_not_publish_partial_work() {
        let mut image = impulse();
        let original = image.clone();
        for op in [apply_mosaic, apply_blur] {
            let token = CancelToken::new();
            let invalid = PixelRegion::BrushStroke {
                points: vec![ImagePoint {
                    x: f64::NAN,
                    y: 1.0,
                }],
                radius: 1.0,
            };
            assert_eq!(
                op(&mut image, &invalid, 1, &token),
                Err(EditError::InvalidParameter)
            );
            assert_eq!(
                op(&mut image, &rect(), 0, &token),
                Err(EditError::InvalidParameter)
            );
            let empty = PixelRegion::BrushStroke {
                points: vec![ImagePoint { x: 0.0, y: 0.0 }],
                radius: 0.1,
            };
            assert_eq!(
                op(&mut image, &empty, 1, &token),
                Err(EditError::EmptyRegion)
            );
            token.cancel();
            assert_eq!(
                op(&mut image, &rect(), 2, &token),
                Err(EditError::Cancelled)
            );
            assert_eq!(image, original);
        }
        CANCEL_AFTER_ROWS.with(|flag| flag.set(true));
        assert_eq!(
            apply_blur(&mut image, &rect(), 1, &CancelToken::new()),
            Err(EditError::Cancelled)
        );
        assert_eq!(image, original);
    }
}
