use viewrs_core::{CancelToken, Command, ImageSize, PixelRect, RgbaBuffer};

use crate::{
    ColorAdjustments, EditError, FilterPreset, FlipAxis, PixelRegion, QuarterTurn, ResampleFilter,
    apply_color_adjustments_with_cancel, apply_filter_preset_with_cancel, check_cancelled,
    crop_with_cancel, flip_with_cancel,
    local::{blur_patch, mosaic_patch},
    resize, rotate_with_cancel,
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

    pub fn color_adjust(
        source: &RgbaBuffer,
        adjustments: &ColorAdjustments,
        cancel: &CancelToken,
    ) -> Result<Self, EditError> {
        let result = apply_color_adjustments_with_cancel(source, adjustments, cancel)?;
        Ok(Self::new(source, Operation::Replace(result)))
    }

    pub fn filter_preset(
        source: &RgbaBuffer,
        preset: FilterPreset,
        cancel: &CancelToken,
    ) -> Result<Self, EditError> {
        let result = apply_filter_preset_with_cancel(source, preset, cancel)?;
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

    /// 在执行或重做时使用本次任务的取消令牌。失败时命令和像素均保持原状。
    pub fn apply_with_cancel(
        &mut self,
        target: &mut RgbaBuffer,
        cancel: &CancelToken,
    ) -> Result<(), EditError> {
        self.transition(target, true, cancel)
    }

    /// 撤销使用独立的任务令牌，允许取消后再次撤销。
    pub fn undo_with_cancel(
        &mut self,
        target: &mut RgbaBuffer,
        cancel: &CancelToken,
    ) -> Result<(), EditError> {
        self.transition(target, false, cancel)
    }

    fn transition(
        &mut self,
        target: &mut RgbaBuffer,
        apply: bool,
        cancel: &CancelToken,
    ) -> Result<(), EditError> {
        check_cancelled(cancel)?;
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
                *target = rotate_with_cancel(target, direction, cancel)?;
            }
            Operation::Flip(axis) => *target = flip_with_cancel(target, *axis, cancel)?,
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
        self.apply_with_cancel(target, &CancelToken::new())
    }

    fn undo(&mut self, target: &mut RgbaBuffer) -> Result<(), EditError> {
        self.undo_with_cancel(target, &CancelToken::new())
    }

    fn estimated_bytes(&self) -> usize {
        match &self.operation {
            Operation::Replace(buffer) => buffer.byte_size(),
            Operation::Patch(patch) => patch.buffer.byte_size(),
            Operation::Rotate(_) | Operation::Flip(_) => 0,
        }
    }
}
