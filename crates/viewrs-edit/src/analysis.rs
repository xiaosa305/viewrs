use viewrs_core::{CancelToken, RgbaBuffer};

use crate::{EditError, check_cancelled};

#[derive(Debug, Eq, PartialEq)]
pub struct RgbHistogram {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub luma: [u32; 256],
    pub total_pixels: u64,
}

pub(crate) fn rec709_luma([r, g, b]: [f32; 3]) -> f32 {
    (2126.0 * r + 7152.0 * g + 722.0 * b) / 10000.0
}

/// Includes the stored RGB values of fully transparent pixels.
pub fn compute_histogram_with_cancel(
    source: &RgbaBuffer,
    cancel: &CancelToken,
) -> Result<RgbHistogram, EditError> {
    check_cancelled(cancel)?;
    let mut histogram = RgbHistogram {
        r: [0; 256],
        g: [0; 256],
        b: [0; 256],
        luma: [0; 256],
        total_pixels: u64::from(source.width()) * u64::from(source.height()),
    };
    for row in source.as_bytes().chunks_exact(source.width() as usize * 4) {
        check_cancelled(cancel)?;
        for (x, &[r, g, b, _]) in row.as_chunks::<4>().0.iter().enumerate() {
            if x.is_multiple_of(4096) {
                check_cancelled(cancel)?;
            }
            let luma = rec709_luma([r, g, b].map(f32::from)).round() as usize;
            for bin in [
                &mut histogram.r[usize::from(r)],
                &mut histogram.g[usize::from(g)],
                &mut histogram.b[usize::from(b)],
                &mut histogram.luma[luma],
            ] {
                *bin = bin.checked_add(1).ok_or(EditError::InvalidDimensions)?;
            }
        }
    }
    check_cancelled(cancel)?;
    Ok(histogram)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelSample {
    pub x: u32,
    pub y: u32,
    pub rgba: [u8; 4],
}

pub fn sample_pixel(source: &RgbaBuffer, x: u32, y: u32) -> Option<PixelSample> {
    if x >= source.width() || y >= source.height() {
        return None;
    }
    let index = y as usize * source.width() as usize + x as usize;
    let rgba = source.as_bytes().as_chunks::<4>().0[index];
    Some(PixelSample { x, y, rgba })
}

impl PixelSample {
    pub fn hex_rgb(&self) -> String {
        let [r, g, b, _] = self.rgba;
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    pub fn hex_rgba(&self) -> String {
        let [r, g, b, a] = self.rgba;
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }

    pub fn css_rgb(&self) -> String {
        let [r, g, b, _] = self.rgba;
        format!("rgb({r}, {g}, {b})")
    }
}
