use viewrs_core::{CancelToken, Command, ImageSize, PixelRect, RgbaBuffer};

use crate::{
    EditError, FlipAxis, PixelRegion, QuarterTurn, ResampleFilter, crop_with_cancel, flip,
    local::{blur_patch, mosaic_patch},
    resize, rotate,
};

/// 命令针对构造时的图像版本，调用方须在该版本上首次执行。
#[derive(Debug)]
pub struct EditCommand {
    expected: ImageSize,
    applied: bool,
    operation: Operation,
}

#[derive(Debug)]
enum Operation {
    Replace(RgbaBuffer),
    Rotate(QuarterTurn),
    Flip(FlipAxis),
    Patch(Patch),
}

#[derive(Debug)]
struct Patch {
    rect: PixelRect,
    buffer: RgbaBuffer,
}

impl Patch {
    fn exchange(&mut self, target: &mut RgbaBuffer) -> Result<(), EditError> {
        let rect = self.rect;
        if rect.clip_to(target.size()) != Some(rect)
            || rect.width != self.buffer.width()
            || rect.height != self.buffer.height()
        {
            return Err(EditError::InvalidDimensions);
        }
        let stride = target.width() as usize * 4;
        let row_bytes = rect.width as usize * 4;
        for (i, row) in self
            .buffer
            .as_bytes_mut()
            .chunks_exact_mut(row_bytes)
            .enumerate()
        {
            let start = (rect.y as usize + i) * stride + rect.x as usize * 4;
            target.as_bytes_mut()[start..start + row_bytes].swap_with_slice(row);
        }
        Ok(())
    }
}

impl EditCommand {
    fn new(source: &RgbaBuffer, operation: Operation) -> Self {
        Self {
            expected: source.size(),
            applied: false,
            operation,
        }
    }

    pub fn crop(
        source: &RgbaBuffer,
        rect: PixelRect,
        cancel: &CancelToken,
    ) -> Result<Self, EditError> {
        let result = crop_with_cancel(source, rect, cancel)?;
        Ok(Self::new(source, Operation::Replace(result)))
    }

    pub fn resize(
        source: &RgbaBuffer,
        size: ImageSize,
        filter: ResampleFilter,
        cancel: &CancelToken,
    ) -> Result<Self, EditError> {
        let result = resize(source, size, filter, cancel)?;
        Ok(Self::new(source, Operation::Replace(result)))
    }

    pub fn rotate(source: &RgbaBuffer, turn: QuarterTurn) -> Self {
        Self::new(source, Operation::Rotate(turn))
    }

    pub fn flip(source: &RgbaBuffer, axis: FlipAxis) -> Self {
        Self::new(source, Operation::Flip(axis))
    }

    pub fn mosaic(
        source: &RgbaBuffer,
        region: &PixelRegion,
        block_size: u32,
        cancel: &CancelToken,
    ) -> Result<Self, EditError> {
        let (rect, buffer) = mosaic_patch(source, region, block_size, cancel)?;
        Ok(Self::new(source, Operation::Patch(Patch { rect, buffer })))
    }

    pub fn blur(
        source: &RgbaBuffer,
        region: &PixelRegion,
        radius: u32,
        cancel: &CancelToken,
    ) -> Result<Self, EditError> {
        let (rect, buffer) = blur_patch(source, region, radius, cancel)?;
        Ok(Self::new(source, Operation::Patch(Patch { rect, buffer })))
    }

    fn transition(&mut self, target: &mut RgbaBuffer, apply: bool) -> Result<(), EditError> {
        if self.applied == apply {
            return Err(EditError::InvalidParameter);
        }
        if target.size() != self.expected {
            return Err(EditError::InvalidDimensions);
        }
        match &mut self.operation {
            Operation::Replace(buffer) => std::mem::swap(buffer, target),
            Operation::Rotate(turn) => {
                let direction = if apply { *turn } else { turn.inverse() };
                *target = rotate(target, direction)?;
            }
            Operation::Flip(axis) => *target = flip(target, *axis)?,
            Operation::Patch(patch) => patch.exchange(target)?,
        }
        self.expected = target.size();
        self.applied = apply;
        Ok(())
    }
}

impl Command<RgbaBuffer> for EditCommand {
    type Error = EditError;

    fn apply(&mut self, target: &mut RgbaBuffer) -> Result<(), EditError> {
        self.transition(target, true)
    }

    fn undo(&mut self, target: &mut RgbaBuffer) -> Result<(), EditError> {
        self.transition(target, false)
    }

    fn estimated_bytes(&self) -> usize {
        match &self.operation {
            Operation::Replace(buffer) => buffer.byte_size(),
            Operation::Patch(patch) => patch.buffer.byte_size(),
            Operation::Rotate(_) | Operation::Flip(_) => 0,
        }
    }
}
