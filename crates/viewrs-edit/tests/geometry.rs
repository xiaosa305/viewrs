use viewrs_core::{CancelToken, ImageSize, PixelRect, RgbaBuffer};
use viewrs_edit::{
    AspectRatio, EditError, FlipAxis, QuarterTurn, constrain_crop, crop, crop_with_cancel, flip,
    flip_with_cancel, rotate, rotate_with_cancel,
};

fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

fn sample() -> Result<RgbaBuffer, EditError> {
    Ok(RgbaBuffer::new(
        ImageSize {
            width: 3,
            height: 2,
        },
        (0..24).collect(),
    )?)
}

#[test]
fn constraints_fit_inside_clipped_selection() -> Result<(), EditError> {
    let size = ImageSize {
        width: 16,
        height: 8,
    };
    let selection = rect(2, 1, u32::MAX, 6);
    assert_eq!(
        constrain_crop(selection, size, AspectRatio::Free)?,
        rect(2, 1, 14, 6)
    );
    assert_eq!(
        constrain_crop(selection, size, AspectRatio::Original)?,
        rect(3, 1, 12, 6)
    );
    assert_eq!(
        constrain_crop(selection, size, AspectRatio::Ratio(1, 1))?,
        rect(6, 1, 6, 6)
    );
    assert_eq!(
        constrain_crop(rect(0, 0, 6, 8), size, AspectRatio::Ratio(2, 1))?,
        rect(0, 2, 6, 3)
    );
    assert_eq!(
        constrain_crop(selection, size, AspectRatio::Ratio(1, 0)),
        Err(EditError::InvalidParameter)
    );
    assert_eq!(
        constrain_crop(selection, size, AspectRatio::Ratio(1, u32::MAX)),
        Err(EditError::EmptyRegion)
    );
    assert_eq!(
        constrain_crop(rect(16, 1, 5, 5), size, AspectRatio::Free),
        Err(EditError::EmptyRegion)
    );
    Ok(())
}

#[test]
fn crop_keeps_intersecting_pixels_without_alpha_conversion() -> Result<(), EditError> {
    let source = sample()?;
    let selection = rect(1, 0, 3, 9);
    let patch = crop(&source, selection)?;
    assert_eq!(
        patch.size(),
        ImageSize {
            width: 2,
            height: 2
        }
    );
    assert_eq!(
        patch.as_bytes(),
        [4, 5, 6, 7, 8, 9, 10, 11, 16, 17, 18, 19, 20, 21, 22, 23]
    );
    assert_eq!(
        crop_with_cancel(&source, selection, &CancelToken::new())?,
        patch
    );
    assert_eq!(crop(&source, rect(0, 0, 0, 1)), Err(EditError::EmptyRegion));
    Ok(())
}

fn red(image: &RgbaBuffer) -> Vec<u8> {
    image.as_bytes().iter().step_by(4).copied().collect()
}

#[test]
fn non_square_transforms_have_correct_direction_and_are_lossless() -> Result<(), EditError> {
    let source = sample()?;
    for (turn, expected) in [
        (QuarterTurn::Cw90, [12, 0, 16, 4, 20, 8]),
        (QuarterTurn::Ccw90, [8, 20, 4, 16, 0, 12]),
        (QuarterTurn::Cw180, [20, 16, 12, 8, 4, 0]),
    ] {
        let mut image = rotate(&source, turn)?;
        assert_eq!(red(&image), expected);
        if turn != QuarterTurn::Cw180 {
            assert_eq!(
                image.size(),
                ImageSize {
                    width: 2,
                    height: 3
                }
            );
        }
        for _ in 1..4 {
            image = rotate(&image, turn)?;
        }
        assert_eq!(image, source);
    }
    for (axis, expected) in [
        (FlipAxis::Horizontal, [8, 4, 0, 20, 16, 12]),
        (FlipAxis::Vertical, [12, 16, 20, 0, 4, 8]),
    ] {
        let image = flip(&source, axis)?;
        assert_eq!(red(&image), expected);
        assert_eq!(flip(&image, axis)?, source);
    }
    Ok(())
}

#[test]
fn cancellation_rejects_geometry_before_publishing_output() -> Result<(), EditError> {
    let source = sample()?;
    let cancel = CancelToken::new();
    cancel.cancel();
    assert_eq!(
        crop_with_cancel(&source, rect(0, 0, 1, 1), &cancel),
        Err(EditError::Cancelled)
    );
    assert_eq!(
        rotate_with_cancel(&source, QuarterTurn::Cw90, &cancel),
        Err(EditError::Cancelled)
    );
    assert_eq!(
        flip_with_cancel(&source, FlipAxis::Horizontal, &cancel),
        Err(EditError::Cancelled)
    );
    Ok(())
}
