use ab_glyph::{Font, FontRef, GlyphId, OutlinedGlyph, ScaleFont, point};
use tiny_skia::{Pixmap, Rect};
use viewrs_core::CancelToken;

use super::RasterFontRef;
use crate::{AnnotateError, check_cancelled};

#[derive(Default)]
pub(super) struct Faces<'a>(Vec<FontRef<'a>>);

impl<'a> Faces<'a> {
    pub(super) fn load(
        &mut self,
        fonts: &'a [RasterFontRef],
        cancel: &CancelToken,
    ) -> Result<(), AnnotateError> {
        if !self.0.is_empty() {
            return Ok(());
        }
        self.0
            .try_reserve_exact(fonts.len())
            .map_err(|_| AnnotateError::AllocationFailed)?;
        for data in fonts {
            check_cancelled(cancel)?;
            if let Ok(face) = FontRef::try_from_slice_and_index(&data.bytes, data.face_index)
                && face.height_unscaled() > 0.0
            {
                self.0.push(face);
            }
        }
        if self.0.is_empty() && !fonts.is_empty() {
            return Err(AnnotateError::InvalidFont);
        }
        Ok(())
    }

    fn glyph(&self, ch: char) -> Result<(&FontRef<'a>, GlyphId), AnnotateError> {
        for face in &self.0 {
            let id = face.glyph_id(ch);
            if id.0 != 0 && (ch.is_whitespace() || face.outline(id).is_some()) {
                return Ok((face, id));
            }
        }
        Err(AnnotateError::MissingGlyph(ch))
    }

    pub(super) fn draw_box(
        &self,
        canvas: &mut Pixmap,
        rect: Rect,
        text: &str,
        size: f32,
        color: [u8; 4],
        cancel: &CancelToken,
    ) -> Result<(), AnnotateError> {
        if !size.is_finite() || size <= 0.0 {
            return Err(AnnotateError::InvalidGeometry);
        }
        let (mut x, mut y) = (rect.left(), rect.top());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            check_cancelled(cancel)?;
            if y >= rect.bottom() {
                break;
            }
            if ch == '\r' || ch == '\n' {
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                x = rect.left();
                y += size;
                continue;
            }
            let (face, id) = self.glyph(ch)?;
            let scaled = face.as_scaled(size);
            let advance = scaled.h_advance(id);
            if x > rect.left() && x + advance > rect.right() {
                x = rect.left();
                y += size;
                if y >= rect.bottom() {
                    break;
                }
            }
            let glyph = id.with_scale_and_position(size, point(x, y + scaled.ascent()));
            if let Some(outline) = face.outline_glyph(glyph) {
                draw_glyph(canvas, &outline, rect, color, cancel)?;
            }
            x += advance;
        }
        Ok(())
    }

    pub(super) fn draw_number(
        &self,
        canvas: &mut Pixmap,
        (cx, cy): (f32, f32),
        radius: f32,
        number: u32,
        color: [u8; 4],
        cancel: &CancelToken,
    ) -> Result<(), AnnotateError> {
        let digits = number.to_string();
        let mut width = 0.0;
        let mut glyphs = Vec::new();
        let (mut left, mut top, mut right, mut bottom) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        // 以实际字形边界居中，避免不同字体的基线和左右留白造成数字偏移。
        for ch in digits.chars() {
            check_cancelled(cancel)?;
            let (face, id) = self.glyph(ch)?;
            let glyph = id.with_scale_and_position(64.0, point(width, 0.0));
            let bounds = face
                .outline_glyph(glyph)
                .ok_or(AnnotateError::MissingGlyph(ch))?
                .px_bounds();
            left = left.min(bounds.min.x);
            top = top.min(bounds.min.y);
            right = right.max(bounds.max.x);
            bottom = bottom.max(bounds.max.y);
            glyphs.push((face, id, width));
            width += face.as_scaled(64.0).h_advance(id);
        }
        let scale = radius * 1.4 / (right - left).max(bottom - top);
        let clip = Rect::from_ltrb(cx - radius, cy - radius, cx + radius, cy + radius)
            .ok_or(AnnotateError::InvalidGeometry)?;
        for (face, id, x) in glyphs {
            check_cancelled(cancel)?;
            let origin = point(
                cx + (x - (left + right) * 0.5) * scale,
                cy - (top + bottom) * 0.5 * scale,
            );
            let glyph = id.with_scale_and_position(64.0 * scale, origin);
            let outline = face
                .outline_glyph(glyph)
                .ok_or(AnnotateError::InvalidFont)?;
            draw_glyph(canvas, &outline, clip, color, cancel)?;
        }
        Ok(())
    }
}

fn draw_glyph(
    canvas: &mut Pixmap,
    glyph: &OutlinedGlyph,
    clip: Rect,
    color: [u8; 4],
    cancel: &CancelToken,
) -> Result<(), AnnotateError> {
    let bounds = glyph.px_bounds();
    let left = clip.left().max(0.0);
    let top = clip.top().max(0.0);
    let right = clip.right().min(canvas.width() as f32);
    let bottom = clip.bottom().min(canvas.height() as f32);
    if bounds.max.x <= left
        || bounds.max.y <= top
        || bounds.min.x >= right
        || bounds.min.y >= bottom
        || left >= right
        || top >= bottom
    {
        return Ok(());
    }
    // ab_glyph 在裁剪前为整字形分配 f32 覆盖率，单字形暂存限制为 64 MiB。
    let area = bounds.width() * bounds.height();
    if !area.is_finite() || area <= 0.0 || area > 16_777_216.0 {
        return Err(AnnotateError::InvalidGeometry);
    }
    let width = canvas.width() as usize;
    let pixels = canvas.data_mut().as_chunks_mut::<4>().0;
    glyph.draw(|x, y, coverage| {
        if coverage <= 0.0 || cancel.is_cancelled() {
            return;
        }
        let px = bounds.min.x + x as f32;
        let py = bounds.min.y + y as f32;
        if px < left || py < top || px >= right || py >= bottom {
            return;
        }
        let dst = &mut pixels[py as usize * width + px as usize];
        let a = (color[3] as f32 * coverage.min(1.0)).round() as u16;
        for c in 0..3 {
            dst[c] = ((color[c] as u16 * a + dst[c] as u16 * (255 - a) + 127) / 255) as u8;
        }
        dst[3] = (a + (dst[3] as u16 * (255 - a) + 127) / 255) as u8;
    });
    check_cancelled(cancel)
}
