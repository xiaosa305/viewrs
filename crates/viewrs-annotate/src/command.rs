use viewrs_core::Command;

use crate::{
    AnnotateError, Annotation, AnnotationDocument, AnnotationId, AnnotationKind, AnnotationStyle,
};

#[derive(Debug)]
pub struct AnnotateCommand {
    operation: Operation,
    applied: bool,
}

#[derive(Debug)]
enum Operation {
    Add {
        pending: Option<Annotation>,
        id: Option<AnnotationId>,
    },
    Remove {
        id: AnnotationId,
        removed: Option<(usize, Annotation)>,
    },
    Update {
        other: Annotation,
        group: Option<u64>,
    },
    Reorder {
        id: AnnotationId,
        index: usize,
    },
    ReplaceAll(AnnotationDocument),
}

fn position(doc: &AnnotationDocument, id: AnnotationId) -> Result<usize, AnnotateError> {
    doc.annotations
        .iter()
        .position(|item| item.id == id)
        .ok_or(AnnotateError::NotFound)
}

fn reserve_insert(
    doc: &mut AnnotationDocument,
    index: usize,
    id: AnnotationId,
) -> Result<(), AnnotateError> {
    if id.0 >= doc.next_id
        || index > doc.annotations.len()
        || doc.annotations.iter().any(|item| item.id == id)
    {
        return Err(AnnotateError::InvalidCommand);
    }
    doc.annotations
        .try_reserve(1)
        .map_err(|_| AnnotateError::AllocationFailed)
}

impl AnnotateCommand {
    fn new(operation: Operation) -> Self {
        Self {
            operation,
            applied: false,
        }
    }

    pub fn add(kind: AnnotationKind, style: AnnotationStyle) -> Self {
        Self::new(Operation::Add {
            pending: Some(Annotation {
                id: AnnotationId(0),
                kind,
                style,
            }),
            id: None,
        })
    }

    pub fn remove(id: AnnotationId) -> Self {
        Self::new(Operation::Remove { id, removed: None })
    }

    /// 仅同一对象、同一显式分组的连续更新可合并。普通更新传 None。
    pub fn update(annotation: Annotation, group: Option<u64>) -> Self {
        Self::new(Operation::Update {
            other: annotation,
            group,
        })
    }

    /// index 为移动后的最终下标，0 表示最底层。
    pub fn reorder(id: AnnotationId, index: usize) -> Self {
        Self::new(Operation::Reorder { id, index })
    }

    pub fn replace_all(document: AnnotationDocument) -> Self {
        Self::new(Operation::ReplaceAll(document))
    }

    fn transition(
        &mut self,
        doc: &mut AnnotationDocument,
        apply: bool,
    ) -> Result<(), AnnotateError> {
        if self.applied == apply {
            return Err(AnnotateError::InvalidCommand);
        }
        match &mut self.operation {
            Operation::Add { pending, id } => match (*id, apply) {
                (None, true) => *id = Some(doc.append(pending)?),
                (Some(id), true) => {
                    let item = pending.as_ref().ok_or(AnnotateError::InvalidCommand)?;
                    let next = if let AnnotationKind::Callout { number, .. } = item.kind {
                        if number != doc.next_callout_number {
                            return Err(AnnotateError::InvalidCommand);
                        }
                        number
                            .checked_add(1)
                            .ok_or(AnnotateError::CounterExhausted)?
                    } else {
                        doc.next_callout_number
                    };
                    reserve_insert(doc, doc.annotations.len(), id)?;
                    doc.annotations
                        .push(pending.take().ok_or(AnnotateError::InvalidCommand)?);
                    doc.next_callout_number = next;
                }
                (Some(id), false) => {
                    let last = doc
                        .annotations
                        .last()
                        .filter(|item| item.id == id)
                        .ok_or(AnnotateError::InvalidCommand)?;
                    if let AnnotationKind::Callout { number, .. } = last.kind {
                        if number.checked_add(1) != Some(doc.next_callout_number) {
                            return Err(AnnotateError::InvalidCommand);
                        }
                        doc.next_callout_number = number;
                    }
                    *pending = doc.annotations.pop();
                }
                _ => return Err(AnnotateError::InvalidCommand),
            },
            Operation::Remove { id, removed } => {
                if apply {
                    let index = position(doc, *id)?;
                    *removed = Some((index, doc.annotations.remove(index)));
                } else {
                    let (index, _) = removed.as_ref().ok_or(AnnotateError::InvalidCommand)?;
                    reserve_insert(doc, *index, *id)?;
                    let (index, item) = removed.take().ok_or(AnnotateError::InvalidCommand)?;
                    doc.annotations.insert(index, item);
                }
            }
            Operation::Update { other, .. } => {
                other.validate()?;
                let index = position(doc, other.id)?;
                let current = &mut doc.annotations[index];
                let number = |a: &Annotation| match a.kind {
                    AnnotationKind::Callout { number, .. } => Some(number),
                    _ => None,
                };
                if number(current) != number(other) {
                    return Err(AnnotateError::InvalidCommand);
                }
                std::mem::swap(current, other);
            }
            Operation::Reorder { id, index } => {
                let old = position(doc, *id)?;
                if *index >= doc.annotations.len() {
                    return Err(AnnotateError::InvalidCommand);
                }
                let item = doc.annotations.remove(old);
                doc.annotations.insert(*index, item);
                *index = old;
            }
            Operation::ReplaceAll(other) => {
                let next_id = doc.next_id.max(other.next_id);
                std::mem::swap(doc, other);
                doc.next_id = next_id;
            }
        }
        self.applied = apply;
        Ok(())
    }
}

impl Command<AnnotationDocument> for AnnotateCommand {
    type Error = AnnotateError;

    fn apply(&mut self, doc: &mut AnnotationDocument) -> Result<(), AnnotateError> {
        self.transition(doc, true)
    }

    fn undo(&mut self, doc: &mut AnnotationDocument) -> Result<(), AnnotateError> {
        self.transition(doc, false)
    }

    fn estimated_bytes(&self) -> usize {
        match &self.operation {
            Operation::Add { pending, .. } => pending.as_ref().map_or(0, Annotation::heap_bytes),
            Operation::Remove { removed, .. } => {
                removed.as_ref().map_or(0, |(_, item)| item.heap_bytes())
            }
            Operation::Update { other, .. } => other.heap_bytes(),
            Operation::Reorder { .. } => 0,
            Operation::ReplaceAll(other) => {
                other.annotations.capacity() * size_of::<Annotation>()
                    + other
                        .annotations
                        .iter()
                        .map(Annotation::heap_bytes)
                        .sum::<usize>()
            }
        }
    }

    fn try_merge(&mut self, next: &mut Self) -> bool {
        // 首次更新已保存拖拽开始前的对象，目标中保留最后一次更新的结果。
        self.applied
            && next.applied
            && matches!(
                (&self.operation, &next.operation),
                (Operation::Update { other: a, group: Some(x) }, Operation::Update { other: b, group: Some(y) })
                if a.id == b.id && x == y
            )
    }
}
