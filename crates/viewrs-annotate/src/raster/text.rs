use ab_glyph::{Font, FontRef, Glyph, GlyphId, OutlinedGlyph, ScaleFont, point};
use tiny_skia::{Pixmap, Rect};
use viewrs_core::{CancelToken, ImagePoint};

use super::RasterFontRef;
use crate::{AnnotateError, AnnotationKind, check_cancelled};

/// 字符基线和 em 边长均以原图像素为单位，font_index 指向传入的字体链。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub character: char,
    pub font_index: usize,
    pub baseline: ImagePoint,
    pub em_size: f32,
}

/// 预览沿用合成器的字体回退、换行和序号居中规则，不生成像素。
pub fn layout_annotation_text(
    kind: &AnnotationKind,
    fonts: &[RasterFontRef],
    cancel: &CancelToken,
) -> Result<Vec<PositionedGlyph>, AnnotateError> {
    check_cancelled(cancel)?;
    let mut faces = Faces::default();
    faces.load(fonts, cancel)?;
    let mut glyphs = Vec::new();
    faces.layout(kind, cancel, |index, face, character, glyph, _| {
        let units = face.units_per_em().ok_or(AnnotateError::InvalidFont)?;
        glyphs
            .try_reserve(1)
            .map_err(|_| AnnotateError::AllocationFailed)?;
        glyphs.push(PositionedGlyph {
            character,
            font_index: index,
            baseline: ImagePoint {
                x: glyph.position.x.into(),
                y: glyph.position.y.into(),
            },
            em_size: glyph.scale.y * units / face.height_unscaled(),
        });
        Ok(())
    })?;
    Ok(glyphs)
}

type Emit<'a, 'f> =
    dyn FnMut(usize, &FontRef<'f>, char, Glyph, Rect) -> Result<(), AnnotateError> + 'a;

#[derive(Default)]
pub(crate) struct Faces<'a>(Vec<(usize, FontRef<'a>)>);

impl<'a> Faces<'a> {
    pub(crate) fn load(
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
        for (index, data) in fonts.iter().enumerate() {
            check_cancelled(cancel)?;
            if let Ok(face) = FontRef::try_from_slice_and_index(&data.bytes, data.face_index)
                && face.height_unscaled() > 0.0
            {
                self.0.push((index, face));
            }
        }
        if self.0.is_empty() && !fonts.is_empty() {
            return Err(AnnotateError::InvalidFont);
        }
        Ok(())
    }

    fn glyph(&self, ch: char) -> Result<(usize, &FontRef<'a>, GlyphId), AnnotateError> {
        for (index, face) in &self.0 {
            let id = face.glyph_id(ch);
            if id.0 != 0 && (ch.is_whitespace() || face.outline(id).is_some()) {
                return Ok((*index, face, id));
            }
        }
        Err(AnnotateError::MissingGlyph(ch))
    }

    pub(crate) fn validate_text(
        &self,
        text: &str,
        cancel: &CancelToken,
    ) -> Result<(), AnnotateError> {
        for ch in text.chars() {
            check_cancelled(cancel)?;
            if !matches!(ch, '\n' | '\r') {
                self.glyph(ch)?;
            }
        }
        Ok(())
    }

    pub(crate) fn draw(
        &self,
        canvas: &mut Pixmap,
        kind: &AnnotationKind,
        color: [u8; 4],
        cancel: &CancelToken,
    ) -> Result<(), AnnotateError> {
        self.layout(kind, cancel, |_, face, _, glyph, clip| {
            if let Some(outline) = face.outline_glyph(glyph) {
                draw_glyph(canvas, &outline, clip, color, cancel)?;
            } else if matches!(kind, AnnotationKind::Callout { .. }) {
                return Err(AnnotateError::InvalidFont);
            }
            Ok(())
        })
    }

    fn layout(
        &self,
        kind: &AnnotationKind,
        cancel: &CancelToken,
        mut emit: impl FnMut(usize, &FontRef<'a>, char, Glyph, Rect) -> Result<(), AnnotateError>,
    ) -> Result<(), AnnotateError> {
        match kind {
            AnnotationKind::TextBox {
                rect,
                text,
                font_size,
            } => self.layout_box(
                super::rectangle(*rect)?,
                text,
                *font_size as f32,
                cancel,
                &mut emit,
            ),
            AnnotationKind::Callout {
                center,
                radius,
                number,
            } => self.layout_number(
                super::xy(*center)?,
                *radius as f32,
                *number,
                cancel,
                &mut emit,
            ),
            _ => Err(AnnotateError::InvalidGeometry),
        }
    }

    fn layout_box(
        &self,
        rect: Rect,
        text: &str,
        size: f32,
        cancel: &CancelToken,
        emit: &mut Emit<'_, 'a>,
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
            let (index, face, id) = self.glyph(ch)?;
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
            emit(index, face, ch, glyph, rect)?;
            x += advance;
        }
        Ok(())
    }

    fn layout_number(
        &self,
        (cx, cy): (f32, f32),
        radius: f32,
        number: u32,
        cancel: &CancelToken,
        emit: &mut Emit<'_, 'a>,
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
            let (index, face, id) = self.glyph(ch)?;
            let glyph = id.with_scale_and_position(64.0, point(width, 0.0));
            let bounds = face
                .outline_glyph(glyph)
                .ok_or(AnnotateError::MissingGlyph(ch))?
                .px_bounds();
            left = left.min(bounds.min.x);
            top = top.min(bounds.min.y);
            right = right.max(bounds.max.x);
            bottom = bottom.max(bounds.max.y);
            glyphs.push((index, face, ch, id, width));
            width += face.as_scaled(64.0).h_advance(id);
        }
        let scale = radius * 1.4 / (right - left).max(bottom - top);
        let clip = Rect::from_ltrb(cx - radius, cy - radius, cx + radius, cy + radius)
            .ok_or(AnnotateError::InvalidGeometry)?;
        for (index, face, ch, id, x) in glyphs {
            check_cancelled(cancel)?;
            let origin = point(
                cx + (x - (left + right) * 0.5) * scale,
                cy - (top + bottom) * 0.5 * scale,
            );
            let glyph = id.with_scale_and_position(64.0 * scale, origin);
            emit(index, face, ch, glyph, clip)?;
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
