use viewrs_core::{ImageSize, PixelError, PixelRect, RgbaBuffer};

fn size(width: u32, height: u32) -> ImageSize {
    ImageSize { width, height }
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn constructors_reject_invalid_storage() {
    for invalid in [size(0, 2), size(3, 0)] {
        assert_eq!(
            RgbaBuffer::new(invalid, vec![]),
            Err(PixelError::InvalidDimensions)
        );
        assert_eq!(
            RgbaBuffer::new_filled(invalid, [0; 4]),
            Err(PixelError::InvalidDimensions)
        );
    }
    for len in [23, 25] {
        assert_eq!(
            RgbaBuffer::new(size(3, 2), vec![0; len]),
            Err(PixelError::LengthMismatch)
        );
    }
    for huge in [size(u32::MAX, u32::MAX), size(1 << 31, 1 << 30)] {
        assert_eq!(RgbaBuffer::new(huge, vec![]), Err(PixelError::SizeOverflow));
        assert_eq!(
            RgbaBuffer::new_filled(huge, [0; 4]),
            Err(PixelError::SizeOverflow)
        );
    }
}

#[test]
fn intersections_are_half_open_and_keep_wide_endpoints() {
    assert_eq!(rect(1, 2, 0, 3).validate(), Err(PixelError::EmptyRegion));
    assert_eq!(rect(1, 2, 3, 4).intersection(rect(0, 6, 4, 2)), None);
    let corner = rect(u32::MAX, u32::MAX, 2, 3);
    assert_eq!(corner.validate(), Ok(()));
    assert_eq!(
        corner.intersection(rect(1, 2, u32::MAX, u32::MAX)),
        Some(rect(u32::MAX, u32::MAX, 1, 2))
    );
    assert_eq!(corner.clip_to(size(u32::MAX, u32::MAX)), None);
}

#[test]
fn extraction_clips_both_axes_and_preserves_straight_rgba() -> Result<(), PixelError> {
    let mut image = RgbaBuffer::new(size(3, 3), (0..36).collect())?;
    image.as_bytes_mut()[19] = 0;
    let patch = image.extract_region(rect(1, 1, u32::MAX, u32::MAX))?;
    assert_eq!(patch.size(), size(2, 2));
    assert_eq!(patch.byte_size(), 16);
    assert_eq!(
        patch.into_raw(),
        [
            16, 17, 18, 0, 20, 21, 22, 23, 28, 29, 30, 31, 32, 33, 34, 35
        ]
    );
    assert_eq!(image.extract_region(rect(0, 0, 3, 3))?, image);
    for invalid in [rect(0, 3, 1, 1), rect(0, 0, 1, 0)] {
        assert_eq!(image.extract_region(invalid), Err(PixelError::EmptyRegion));
    }
    Ok(())
}

#[test]
fn clipped_blit_uses_source_stride_and_leaves_other_pixels_intact() -> Result<(), PixelError> {
    let patch = RgbaBuffer::new(size(3, 3), (0..36).collect())?;
    let color = [255, 210, 35, 7];
    let mut target = RgbaBuffer::new_filled(size(3, 3), color)?;
    target.blit_region(1, 1, &patch)?;
    let mut expected = color.repeat(9);
    expected[16..24].copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7]);
    expected[28..36].copy_from_slice(&[12, 13, 14, 15, 16, 17, 18, 19]);
    assert_eq!(target.as_bytes(), expected);
    for (x, y) in [(3, 0), (0, u32::MAX)] {
        assert_eq!(
            target.blit_region(x, y, &patch),
            Err(PixelError::EmptyRegion)
        );
        assert_eq!(target.as_bytes(), expected);
    }
    target.blit_region(0, 0, &patch)?;
    assert_eq!(target, patch);
    Ok(())
}
