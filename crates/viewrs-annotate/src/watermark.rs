use crate::{AnnotateError, AnnotationKind, RasterFontRef, check_cancelled, raster::Faces};
use tiny_skia::{IntSize, Pixmap};
use viewrs_core::{CancelToken, ImagePoint, ImageRect, ImageSize, PixelError, RgbaBuffer};

/// Renders a transparent text box with the same line wrapping and fallback as annotations.
/// The output is limited to 16,777,216 pixels (64 MiB of RGBA8).
pub fn rasterize_text_watermark_with_cancel(
    text: &str,
    font_size: f64,
    color: [u8; 4],
    size: ImageSize,
    fonts: &[RasterFontRef],
    cancel: &CancelToken,
) -> Result<RgbaBuffer, AnnotateError> {
    check_cancelled(cancel)?;
    let dimensions =
        IntSize::from_wh(size.width, size.height).ok_or(AnnotateError::InvalidGeometry)?;
    if !font_size.is_finite()
        || font_size <= 0.0
        || font_size > f32::MAX as f64
        || u64::from(size.width) * u64::from(size.height) > 16_777_216
    {
        return Err(AnnotateError::InvalidGeometry);
    }
    let mut faces = Faces::default();
    faces.load(fonts, cancel)?;
    faces.validate_text(text, cancel)?;
    let buffer = RgbaBuffer::new_filled(size, [0; 4]).map_err(|error| match error {
        PixelError::AllocationFailed => AnnotateError::AllocationFailed,
        _ => AnnotateError::InvalidGeometry,
    })?;
    let mut canvas =
        Pixmap::from_vec(buffer.into_raw(), dimensions).ok_or(AnnotateError::InvalidGeometry)?;
    let kind = AnnotationKind::TextBox {
        rect: ImageRect {
            min: ImagePoint { x: 0.0, y: 0.0 },
            max: ImagePoint {
                x: size.width.into(),
                y: size.height.into(),
            },
        },
        text: text.into(),
        font_size,
    };
    faces.draw(&mut canvas, &kind, color, cancel)?;
    let mut bytes = canvas.take();
    // A single ink color is known exactly, even for barely covered edge pixels.
    for row in bytes.chunks_exact_mut(size.width as usize * 4) {
        check_cancelled(cancel)?;
        for pixel in row.as_chunks_mut::<4>().0 {
            if pixel[3] != 0 {
                pixel[..3].copy_from_slice(&color[..3]);
            }
        }
    }
    RgbaBuffer::new(size, bytes).map_err(|_| AnnotateError::InvalidGeometry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_ink_uses_font_fallback_and_reports_missing_clipped_glyphs() {
        let fonts = [
            RasterFontRef {
                bytes: epaint_default_fonts::EGUI_ICONS.into(),
                face_index: 0,
            },
            RasterFontRef {
                bytes: epaint_default_fonts::HACK_REGULAR.into(),
                face_index: 0,
            },
        ];
        let cancel = CancelToken::new();
        let render = |text, width, height| {
            rasterize_text_watermark_with_cancel(
                text,
                16.0,
                [40, 80, 100, 128],
                ImageSize { width, height },
                &fonts,
                &cancel,
            )
        };
        let image = render("Test", 64, 24).unwrap();
        let pixels = image.as_bytes().as_chunks::<4>().0;
        assert!(pixels.contains(&[0; 4]));
        assert!(pixels.iter().any(|p| p[3] > 0));
        assert!(
            pixels
                .iter()
                .filter(|p| p[3] > 0)
                .all(|p| p[..3] == [40, 80, 100] && p[3] <= 128)
        );
        assert!(render("T", 1, 1).is_ok());
        assert_eq!(
            render("T\n\u{10ffff}", 1, 1),
            Err(AnnotateError::MissingGlyph('\u{10ffff}'))
        );
        assert_eq!(
            render("T", u32::MAX, u32::MAX),
            Err(AnnotateError::InvalidGeometry)
        );
        cancel.cancel();
        assert_eq!(render("T", 1, 1), Err(AnnotateError::Cancelled));
    }
}
