use std::f64::consts::PI;

use viewrs_core::{CancelToken, ImageSize, RgbaBuffer};

use crate::{EditError, check_cancelled};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResampleFilter {
    Nearest,
    Bilinear,
    Bicubic,
    Lanczos3,
}

impl ResampleFilter {
    fn weight(self, distance: f64) -> f64 {
        let x = distance.abs();
        match self {
            Self::Nearest => f64::from(x <= 0.5),
            Self::Bilinear => (1.0 - x).max(0.0),
            Self::Bicubic if x < 1.0 => 1.0 + x * x * (1.5 * x - 2.5),
            Self::Bicubic if x < 2.0 => 0.5 * (2.0 - x).powi(2) * (1.0 - x),
            Self::Lanczos3 if x == 0.0 => 1.0,
            Self::Lanczos3 if x < 3.0 => {
                let t = PI * x;
                t.sin() * (t / 3.0).sin() * 3.0 / (t * t)
            }
            _ => 0.0,
        }
    }
}

fn nearest_index(pos: usize, from: usize, to: usize) -> usize {
    // 使用整数计算像素中心，避免恰好落在两像素中间时的浮点偏差。
    (((2 * pos as u128 + 1) * from as u128) / (2 * to as u128)) as usize
}

fn nearest(
    source: &RgbaBuffer,
    result: &mut RgbaBuffer,
    cancel: &CancelToken,
) -> Result<(), EditError> {
    let sw = source.width() as usize;
    let sh = source.height() as usize;
    let dw = result.width() as usize;
    let dh = result.height() as usize;
    let input = source.as_bytes().as_chunks::<4>().0;
    let output = result.as_bytes_mut().as_chunks_mut::<4>().0;
    for (y, row) in output.chunks_exact_mut(dw).enumerate() {
        check_cancelled(cancel)?;
        let offset = nearest_index(y, sh, dh) * sw;
        for (x, pixel) in row.iter_mut().enumerate() {
            if x.is_multiple_of(4096) {
                check_cancelled(cancel)?;
            }
            *pixel = input[offset + nearest_index(x, sw, dw)];
        }
    }
    check_cancelled(cancel)
}

pub(crate) fn premultiply([r, g, b, a]: [u8; 4]) -> [f64; 4] {
    let alpha = f64::from(a);
    [
        f64::from(r) * alpha,
        f64::from(g) * alpha,
        f64::from(b) * alpha,
        alpha,
    ]
}

pub(crate) fn straight([r, g, b, a]: [f64; 4]) -> [u8; 4] {
    let alpha = a.round() as u8;
    if alpha == 0 {
        return [0; 4];
    }
    [
        (r / a).round() as u8,
        (g / a).round() as u8,
        (b / a).round() as u8,
        alpha,
    ]
}

struct Axis {
    from: usize,
    to: usize,
    lines: usize,
    horizontal: bool,
}

impl Axis {
    fn index(&self, pos: usize, line: usize, length: usize) -> usize {
        if self.horizontal {
            line * length + pos
        } else {
            pos * self.lines + line
        }
    }

    fn convolve(
        &self,
        filter: ResampleFilter,
        cancel: &CancelToken,
        read: impl Fn(usize) -> [f64; 4],
        mut write: impl FnMut(usize, [f64; 4]),
    ) -> Result<(), EditError> {
        let ratio = self.from as f64 / self.to as f64;
        // 缩小时扩大核的覆盖范围以抑制混叠，越界部分截去后重新归一化。
        let scale = ratio.max(1.0);
        let radius = scale
            * match filter {
                ResampleFilter::Nearest => 0.5,
                ResampleFilter::Bilinear => 1.0,
                ResampleFilter::Bicubic => 2.0,
                ResampleFilter::Lanczos3 => 3.0,
            };
        let mut weights = Vec::new();
        for pos in 0..self.to {
            check_cancelled(cancel)?;
            let center = (pos as f64 + 0.5) * ratio - 0.5;
            let start = (center - radius).ceil() as usize;
            let end = ((center + radius).floor() as usize)
                .saturating_add(1)
                .min(self.from);
            weights.clear();
            weights
                .try_reserve(end - start)
                .map_err(|_| EditError::AllocationFailed)?;
            let mut total = 0.0;
            for i in start..end {
                if i.is_multiple_of(4096) {
                    check_cancelled(cancel)?;
                }
                let w = filter.weight((i as f64 - center) / scale);
                weights.push(w);
                total += w;
            }
            for line in 0..self.lines {
                if line.is_multiple_of(1024) {
                    check_cancelled(cancel)?;
                }
                let mut sum = [0.0; 4];
                for (i, &w) in weights.iter().enumerate() {
                    if i.is_multiple_of(4096) && i != 0 {
                        check_cancelled(cancel)?;
                    }
                    let sample = read(self.index(start + i, line, self.from));
                    for c in 0..4 {
                        sum[c] += sample[c] * w;
                    }
                }
                write(self.index(pos, line, self.to), sum.map(|v| v / total));
            }
        }
        check_cancelled(cancel)
    }
}

/// 以像素中心采样。在预乘空间完成两次卷积后再转回直通 RGBA8。
pub fn resize(
    source: &RgbaBuffer,
    size: ImageSize,
    filter: ResampleFilter,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, EditError> {
    check_cancelled(cancel)?;
    let mut result = RgbaBuffer::new_filled(size, [0; 4])?;
    if filter == ResampleFilter::Nearest || source.size() == size {
        nearest(source, &mut result, cancel)?;
        return Ok(result);
    }
    let sw = source.width() as usize;
    let sh = source.height() as usize;
    let dw = size.width as usize;
    let dh = size.height as usize;
    // 先做能产生较小中间图的方向。交叉尺寸乘积使用 u64。
    let horizontal_first =
        size.width as u64 * source.height() as u64 <= size.height as u64 * source.width() as u64;
    let (first, second) = if horizontal_first {
        (
            Axis {
                from: sw,
                to: dw,
                lines: sh,
                horizontal: true,
            },
            Axis {
                from: sh,
                to: dh,
                lines: dw,
                horizontal: false,
            },
        )
    } else {
        (
            Axis {
                from: sh,
                to: dh,
                lines: sw,
                horizontal: false,
            },
            Axis {
                from: sw,
                to: dw,
                lines: dh,
                horizontal: true,
            },
        )
    };
    let input = source.as_bytes().as_chunks::<4>().0;
    let output = result.as_bytes_mut().as_chunks_mut::<4>().0;
    let read = |i: usize| premultiply(input[i]);
    let write = |i: usize, pixel| output[i] = straight(pixel);
    if first.from == first.to {
        second.convolve(filter, cancel, read, write)?;
    } else if second.from == second.to {
        first.convolve(filter, cancel, read, write)?;
    } else {
        let count = first
            .to
            .checked_mul(first.lines)
            .ok_or(EditError::InvalidDimensions)?;
        let mut temp = Vec::new();
        temp.try_reserve_exact(count)
            .map_err(|_| EditError::AllocationFailed)?;
        temp.resize(count, [0.0f32; 4]);
        first.convolve(filter, cancel, read, |i, p| temp[i] = p.map(|v| v as f32))?;
        second.convolve(filter, cancel, |i| temp[i].map(f64::from), write)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILTERS: [ResampleFilter; 4] = [
        ResampleFilter::Nearest,
        ResampleFilter::Bilinear,
        ResampleFilter::Bicubic,
        ResampleFilter::Lanczos3,
    ];

    #[test]
    fn both_axis_orders_and_single_pixel_edges_preserve_constant_color() {
        let color = [97, 216, 42, 103];
        let image = RgbaBuffer::new_filled(
            ImageSize {
                width: 3,
                height: 7,
            },
            color,
        )
        .unwrap();
        for filter in FILTERS {
            for (width, height) in [(1, 1), (13, 2), (1, 22), (7, 17)] {
                let size = ImageSize { width, height };
                let output = resize(&image, size, filter, &CancelToken::new()).unwrap();
                assert_eq!(output.size(), size);
                assert!(
                    output
                        .as_bytes()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|p| *p == color)
                );
            }
        }
    }

    #[test]
    fn half_pixel_impulse_distinguishes_all_kernels() {
        let mut image = RgbaBuffer::new_filled(
            ImageSize {
                width: 6,
                height: 1,
            },
            [0, 0, 0, 255],
        )
        .unwrap();
        image.as_bytes_mut()[2 * 4] = 255;
        for (filter, expected) in FILTERS.into_iter().zip([0, 128, 143, 156]) {
            let output = resize(
                &image,
                ImageSize {
                    width: 7,
                    height: 1,
                },
                filter,
                &CancelToken::new(),
            )
            .unwrap();
            assert_eq!(output.as_bytes()[3 * 4], expected, "{filter:?}");
        }
    }

    #[test]
    fn transparent_neighbors_do_not_bleed_and_minification_averages() {
        let image = RgbaBuffer::new(
            ImageSize {
                width: 2,
                height: 1,
            },
            vec![200, 40, 0, 255, 0, 0, 255, 0],
        )
        .unwrap();
        for filter in &FILTERS[1..] {
            for width in [1, 3] {
                let result = resize(
                    &image,
                    ImageSize { width, height: 1 },
                    *filter,
                    &CancelToken::new(),
                )
                .unwrap();
                let offset = width as usize / 2 * 4;
                assert_eq!(&result.as_bytes()[offset..offset + 4], [200, 40, 0, 128]);
            }
        }
    }

    #[test]
    fn invalid_dimensions_and_cancelled_resize_return_errors() {
        let image = RgbaBuffer::new_filled(
            ImageSize {
                width: 1,
                height: 1,
            },
            [10; 4],
        )
        .unwrap();
        let token = CancelToken::new();
        for width in [0, u32::MAX] {
            assert_eq!(
                resize(
                    &image,
                    ImageSize {
                        width,
                        height: u32::MAX
                    },
                    ResampleFilter::Nearest,
                    &token
                ),
                Err(EditError::InvalidDimensions)
            );
        }
        token.cancel();
        assert_eq!(
            resize(&image, image.size(), ResampleFilter::Lanczos3, &token),
            Err(EditError::Cancelled)
        );
    }
}
