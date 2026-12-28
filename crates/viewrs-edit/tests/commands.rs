use viewrs_core::{CancelToken, Command, CommandStack, ImageSize, PixelRect, RgbaBuffer};
use viewrs_edit::{
    ColorAdjustments, EditCommand, EditError, FilterPreset, FlipAxis, PixelRegion, QuarterTurn,
    ResampleFilter, apply_blur, apply_color_adjustments_with_cancel,
    apply_filter_preset_with_cancel, apply_mosaic, crop, flip, resize, rotate,
};

const RECT: PixelRect = PixelRect {
    x: 1,
    y: 1,
    width: 3,
    height: 2,
};

fn sample() -> Result<RgbaBuffer, EditError> {
    Ok(RgbaBuffer::new(
        ImageSize {
            width: 5,
            height: 4,
        },
        (0..80).collect(),
    )?)
}

fn round_trip(
    command: EditCommand,
    source: &RgbaBuffer,
    after: RgbaBuffer,
    applied_bytes: usize,
    undone_bytes: usize,
) -> Result<(), EditError> {
    let mut image = source.clone();
    let mut stack = CommandStack::default();
    assert_ne!(&after, source);
    assert_eq!(command.estimated_bytes(), undone_bytes);
    stack.execute(command, &mut image)?;
    assert_eq!(image, after);
    assert_eq!(stack.current_bytes(), applied_bytes);
    assert!(stack.undo(&mut image)?);
    assert_eq!(&image, source);
    assert_eq!(stack.current_bytes(), undone_bytes);
    assert!(stack.redo(&mut image)?);
    assert_eq!(image, after);
    assert_eq!(stack.current_bytes(), applied_bytes);
    Ok(())
}

#[test]
fn whole_image_commands_account_for_only_the_inactive_buffer() -> Result<(), EditError> {
    let source = sample()?;
    let token = CancelToken::new();
    round_trip(
        EditCommand::crop(&source, RECT, &token)?,
        &source,
        crop(&source, RECT)?,
        80,
        24,
    )?;
    let size = ImageSize {
        width: 7,
        height: 6,
    };
    let filter = ResampleFilter::Nearest;
    round_trip(
        EditCommand::resize(&source, size, filter, &token)?,
        &source,
        resize(&source, size, filter, &token)?,
        80,
        168,
    )
}

#[test]
fn color_and_preset_commands_swap_one_whole_buffer() -> Result<(), EditError> {
    let source = sample()?;
    let token = CancelToken::new();
    let settings = ColorAdjustments {
        brightness: 10.0,
        sharpen: 40.0,
        ..Default::default()
    };
    round_trip(
        EditCommand::color_adjust(&source, &settings, &token)?,
        &source,
        apply_color_adjustments_with_cancel(&source, &settings, &token)?,
        80,
        80,
    )?;
    round_trip(
        EditCommand::filter_preset(&source, FilterPreset::Sepia, &token)?,
        &source,
        apply_filter_preset_with_cancel(&source, FilterPreset::Sepia, &token)?,
        80,
        80,
    )
}

#[test]
fn inverse_commands_keep_no_image_bytes() -> Result<(), EditError> {
    let source = sample()?;
    for turn in [QuarterTurn::Cw90, QuarterTurn::Ccw90, QuarterTurn::Cw180] {
        round_trip(
            EditCommand::rotate(&source, turn),
            &source,
            rotate(&source, turn)?,
            0,
            0,
        )?;
    }
    for axis in [FlipAxis::Vertical, FlipAxis::Horizontal] {
        round_trip(
            EditCommand::flip(&source, axis),
            &source,
            flip(&source, axis)?,
            0,
            0,
        )?;
    }
    Ok(())
}

#[test]
fn local_commands_store_only_the_affected_rectangle() -> Result<(), EditError> {
    let source = sample()?;
    let region = PixelRegion::Rect(RECT);
    let token = CancelToken::new();
    let mut mosaic = source.clone();
    apply_mosaic(&mut mosaic, &region, 2, &token)?;
    round_trip(
        EditCommand::mosaic(&source, &region, 2, &token)?,
        &source,
        mosaic,
        24,
        24,
    )?;
    let mut blurred = source.clone();
    apply_blur(&mut blurred, &region, 1, &token)?;
    round_trip(
        EditCommand::blur(&source, &region, 1, &token)?,
        &source,
        blurred,
        24,
        24,
    )
}

#[test]
fn invalid_targets_leave_the_command_reusable_and_pixels_intact() -> Result<(), EditError> {
    let source = sample()?;
    let token = CancelToken::new();
    let wrong = RgbaBuffer::new_filled(
        ImageSize {
            width: 4,
            height: 4,
        },
        [255; 4],
    )?;
    for mut command in [
        EditCommand::mosaic(&source, &PixelRegion::Rect(RECT), 2, &token)?,
        EditCommand::crop(&source, RECT, &token)?,
        EditCommand::rotate(&source, QuarterTurn::Cw90),
        EditCommand::flip(&source, FlipAxis::Vertical),
    ] {
        let mut target = wrong.clone();
        let mut image = source.clone();
        let bytes = command.estimated_bytes();
        assert_eq!(
            command.apply(&mut target),
            Err(EditError::InvalidDimensions)
        );
        assert_eq!(target, wrong);
        assert_eq!(command.estimated_bytes(), bytes);
        command.apply(&mut image)?;
        let after = image.clone();
        assert_eq!(command.undo(&mut target), Err(EditError::InvalidDimensions));
        assert_eq!(target, wrong);
        command.undo(&mut image)?;
        assert_eq!(image, source);
        command.apply(&mut image)?;
        assert_eq!(image, after);
    }
    Ok(())
}

#[test]
fn cancelled_inverse_operations_can_retry_apply_undo_and_redo() -> Result<(), EditError> {
    let source = sample()?;
    let cancelled = CancelToken::new();
    cancelled.cancel();
    for mut command in [
        EditCommand::rotate(&source, QuarterTurn::Cw90),
        EditCommand::flip(&source, FlipAxis::Horizontal),
    ] {
        let mut image = source.clone();
        assert_eq!(
            command.apply_with_cancel(&mut image, &cancelled),
            Err(EditError::Cancelled)
        );
        assert_eq!(image, source);
        command.apply_with_cancel(&mut image, &CancelToken::new())?;
        let after = image.clone();
        assert_ne!(image, source);
        assert_eq!(
            command.undo_with_cancel(&mut image, &cancelled),
            Err(EditError::Cancelled)
        );
        assert_eq!(image, after);
        command.undo_with_cancel(&mut image, &CancelToken::new())?;
        assert_eq!(image, source);
        assert_eq!(
            command.apply_with_cancel(&mut image, &cancelled),
            Err(EditError::Cancelled)
        );
        assert_eq!(image, source);
        command.apply_with_cancel(&mut image, &CancelToken::new())?;
        assert_eq!(image, after);
    }
    Ok(())
}
