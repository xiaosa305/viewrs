use viewrs_core::{ImagePoint, ImageRect};

use crate::AnnotateError;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AnnotationId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnnotationStyle {
    pub stroke: [u8; 4],
    pub fill: Option<[u8; 4]>,
    pub stroke_width: f64,
    pub opacity: f64,
}

impl Default for AnnotationStyle {
    fn default() -> Self {
        Self {
            stroke: [0, 0, 0, 255],
            fill: None,
            stroke_width: 1.0,
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationKind {
    Rect(ImageRect),
    RoundedRect {
        rect: ImageRect,
        corner_radius: f64,
    },
    Ellipse(ImageRect),
    Line {
        start: ImagePoint,
        end: ImagePoint,
    },
    Arrow {
        start: ImagePoint,
        end: ImagePoint,
    },
    Freehand {
        points: Vec<ImagePoint>,
    },
    Highlighter {
        points: Vec<ImagePoint>,
    },
    TextBox {
        rect: ImageRect,
        text: String,
        font_size: f64,
    },
    Callout {
        center: ImagePoint,
        radius: f64,
        number: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub id: AnnotationId,
    pub kind: AnnotationKind,
    pub style: AnnotationStyle,
}

pub(crate) fn finite(point: ImagePoint) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn valid_rect(rect: ImageRect) -> bool {
    finite(rect.min)
        && finite(rect.max)
        && positive(rect.max.x - rect.min.x)
        && positive(rect.max.y - rect.min.y)
}

impl Annotation {
    pub(crate) fn validate(&self) -> Result<(), AnnotateError> {
        use AnnotationKind::*;
        let valid = match &self.kind {
            Rect(rect) | Ellipse(rect) => valid_rect(*rect),
            RoundedRect {
                rect,
                corner_radius,
            } => {
                valid_rect(*rect)
                    && positive(*corner_radius)
                    && *corner_radius
                        <= (rect.max.x - rect.min.x).min(rect.max.y - rect.min.y) / 2.0
            }
            Line { start, end } | Arrow { start, end } => {
                finite(*start)
                    && finite(*end)
                    && start != end
                    && (end.x - start.x).hypot(end.y - start.y).is_finite()
            }
            Freehand { points } | Highlighter { points } => {
                !points.is_empty() && points.iter().copied().all(finite)
            }
            TextBox {
                rect, font_size, ..
            } => valid_rect(*rect) && positive(*font_size),
            Callout { center, radius, .. } => finite(*center) && positive(*radius),
        };
        if !valid
            || !positive(self.style.stroke_width)
            || !(0.0..=1.0).contains(&self.style.opacity)
        {
            return Err(AnnotateError::InvalidGeometry);
        }
        Ok(())
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        match &self.kind {
            AnnotationKind::Freehand { points } | AnnotationKind::Highlighter { points } => {
                points.capacity() * size_of::<ImagePoint>()
            }
            AnnotationKind::TextBox { text, .. } => text.capacity(),
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnnotationDocument {
    pub(crate) annotations: Vec<Annotation>,
    pub(crate) next_id: u64,
    pub(crate) next_callout_number: u32,
}

impl Default for AnnotationDocument {
    fn default() -> Self {
        Self {
            annotations: Vec::new(),
            next_id: 1,
            next_callout_number: 1,
        }
    }
}

impl AnnotationDocument {
    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }

    pub fn next_callout_number(&self) -> u32 {
        self.next_callout_number
    }

    /// 自动分配 ID，气泡的输入编号由文档当前序号替换。
    pub fn add(
        &mut self,
        kind: AnnotationKind,
        style: AnnotationStyle,
    ) -> Result<AnnotationId, AnnotateError> {
        let mut annotation = Some(Annotation {
            id: AnnotationId(0),
            kind,
            style,
        });
        self.append(&mut annotation)
    }

    pub(crate) fn append(
        &mut self,
        pending: &mut Option<Annotation>,
    ) -> Result<AnnotationId, AnnotateError> {
        let annotation = pending.as_ref().ok_or(AnnotateError::InvalidCommand)?;
        annotation.validate()?;
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(AnnotateError::CounterExhausted)?;
        let next_number = if matches!(annotation.kind, AnnotationKind::Callout { .. }) {
            self.next_callout_number
                .checked_add(1)
                .ok_or(AnnotateError::CounterExhausted)?
        } else {
            self.next_callout_number
        };
        self.annotations
            .try_reserve(1)
            .map_err(|_| AnnotateError::AllocationFailed)?;
        let mut annotation = pending.take().ok_or(AnnotateError::InvalidCommand)?;
        let id = AnnotationId(self.next_id);
        annotation.id = id;
        if let AnnotationKind::Callout { number, .. } = &mut annotation.kind {
            *number = self.next_callout_number;
        }
        self.annotations.push(annotation);
        self.next_id = next_id;
        self.next_callout_number = next_number;
        Ok(id)
    }
}
