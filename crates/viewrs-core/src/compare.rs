use crate::{
    ImageSize, ScreenPoint, ViewportError, ViewportSize, ViewportTransform, ZoomLimits,
    logical_to_physical, physical_to_logical,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum CompareSyncMode {
    Relative,
    Pixel,
}

#[derive(Debug, Clone, Copy)]
pub struct CompareSlot {
    pub image: ImageSize,
    pub viewport: ViewportSize,
    pub pixels_per_point: f64,
    pub limits: ZoomLimits,
}

impl CompareSlot {
    fn center(self) -> ScreenPoint {
        ScreenPoint {
            x: self.viewport.width / 2.0,
            y: self.viewport.height / 2.0,
        }
    }

    fn fit_scale(self) -> Result<f64, ViewportError> {
        let actual = physical_to_logical(1.0, self.pixels_per_point)?;
        Ok((self.viewport.width / f64::from(self.image.width))
            .min(self.viewport.height / f64::from(self.image.height))
            .min(1.0)
            .min(actual)
            .clamp(self.limits.min_scale(), self.limits.max_scale()))
    }
}

#[derive(Debug)]
pub enum CompareLayout {
    Two([CompareSlot; 2]),
    Three([CompareSlot; 3]),
    Four([CompareSlot; 4]),
}

impl CompareLayout {
    /// The first slot is the master. Results follow the same slot order.
    pub fn sync(
        &self,
        master: ViewportTransform,
        mode: CompareSyncMode,
    ) -> Result<Vec<ViewportTransform>, ViewportError> {
        let slots: &[CompareSlot] = match self {
            Self::Two(slots) => slots,
            Self::Three(slots) => slots,
            Self::Four(slots) => slots,
        };
        let source = slots[0];
        let master = ViewportTransform::centered_on(
            source.image,
            source.viewport,
            master
                .screen_to_image(source.center())
                .ok_or(ViewportError::OutOfRange)?,
            master.scale(),
            source.limits,
        )?;
        let zoom = match mode {
            CompareSyncMode::Relative => master.scale() / source.fit_scale()?,
            CompareSyncMode::Pixel => logical_to_physical(master.scale(), source.pixels_per_point)?,
        };
        let center = master
            .screen_to_image(source.center())
            .ok_or(ViewportError::OutOfRange)?;
        let mut results = vec![master];
        for slot in &slots[1..] {
            let mut point = center;
            let scale = match mode {
                CompareSyncMode::Relative => {
                    point.x *= f64::from(slot.image.width) / f64::from(source.image.width);
                    point.y *= f64::from(slot.image.height) / f64::from(source.image.height);
                    zoom * slot.fit_scale()?
                }
                CompareSyncMode::Pixel => physical_to_logical(zoom, slot.pixels_per_point)?,
            };
            let view = ViewportTransform::centered_on(
                slot.image,
                slot.viewport,
                point,
                scale,
                slot.limits,
            )?;
            results.push(view);
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FitMode, ScreenVec};

    #[test]
    fn pixel_sync_does_not_require_actual_size_to_be_within_limits() -> Result<(), ViewportError> {
        let a = slot(400, 1.0);
        let mut b = slot(40, 2.0);
        b.limits = ZoomLimits::new(0.75, 4.0)?;
        let mut master = ViewportTransform::actual_size(a.image, a.viewport, 1.0, a.limits)?;
        master.zoom_at(a.center(), 2.0);
        let views = CompareLayout::Two([a, b]).sync(master, CompareSyncMode::Pixel)?;
        assert_eq!(views[1].scale(), 1.0);
        Ok(())
    }

    #[test]
    fn source_zoom_is_clamped_before_mapping() -> Result<(), ViewportError> {
        let mut a = slot(400, 1.0);
        let b = a;
        let mut master = ViewportTransform::actual_size(a.image, a.viewport, 1.0, a.limits)?;
        master.zoom_at(a.center(), 2.0);
        a.limits = ZoomLimits::new(0.1, 0.75)?;
        for mode in [CompareSyncMode::Pixel, CompareSyncMode::Relative] {
            let views = CompareLayout::Two([a, b]).sync(master, mode)?;
            assert_eq!(views[0].scale(), 0.75);
            assert_eq!(views[1].scale(), 0.75);
        }
        Ok(())
    }

    fn slot(size: u32, dpi: f64) -> CompareSlot {
        CompareSlot {
            image: ImageSize {
                width: size,
                height: size,
            },
            viewport: ViewportSize {
                width: 100.0,
                height: 100.0,
            },
            pixels_per_point: dpi,
            limits: ZoomLimits::default(),
        }
    }

    #[test]
    fn relative_fit_and_pixel_centers_across_layouts() -> Result<(), ViewportError> {
        let a = slot(400, 1.0);
        let b = slot(800, 2.0);
        let c = slot(120, 1.0);
        let d = slot(40, 2.0);
        let mut master =
            ViewportTransform::fit(a.image, a.viewport, FitMode::ShrinkToFit, a.limits)?;
        master.zoom_at(a.center(), 4.0);
        master.pan_by(ScreenVec { x: 50.0, y: -50.0 });
        for (i, layout) in [
            CompareLayout::Two([a, b]),
            CompareLayout::Three([a, b, c]),
            CompareLayout::Four([a, b, c, d]),
        ]
        .iter()
        .enumerate()
        {
            let relative = layout.sync(master, CompareSyncMode::Relative)?;
            let pixel = layout.sync(master, CompareSyncMode::Pixel)?;
            assert_eq!(relative.len(), i + 2);
            assert_eq!(pixel.len(), i + 2);
            assert_eq!(relative[0], master);
            assert_eq!(relative[1].scale(), 0.5);
            assert_eq!(pixel[1].scale(), 0.5);
            assert_eq!(
                relative[1].screen_to_image(b.center()),
                Some(crate::ImagePoint { x: 300.0, y: 500.0 })
            );
            assert_eq!(
                pixel[1].screen_to_image(b.center()),
                Some(crate::ImagePoint { x: 150.0, y: 250.0 })
            );
            if i >= 1 {
                assert_eq!(pixel[2].offset(), ScreenVec { x: -20.0, y: -20.0 });
                assert!((relative[2].scale() - 10.0 / 3.0).abs() < 1e-9);
            }
            if i == 2 {
                assert_eq!(pixel[3].offset(), ScreenVec { x: 40.0, y: 40.0 });
                assert_eq!(relative[3].scale(), 2.0);
                assert_eq!(relative[3].offset(), ScreenVec { x: 10.0, y: 10.0 });
            }
        }
        Ok(())
    }

    #[test]
    fn target_zoom_limit_and_invalid_dpi() -> Result<(), ViewportError> {
        let a = slot(400, 1.0);
        let mut b = slot(200, 1.0);
        b.limits = ZoomLimits::new(0.1, 0.75)?;
        let mut master =
            ViewportTransform::fit(a.image, a.viewport, FitMode::ShrinkToFit, a.limits)?;
        master.zoom_at(a.center(), 10.0);
        for mode in [CompareSyncMode::Pixel, CompareSyncMode::Relative] {
            let views = CompareLayout::Two([a, b]).sync(master, mode)?;
            assert_eq!(views[1].scale(), 0.75);
        }
        b.pixels_per_point = 0.0;
        assert_eq!(
            CompareLayout::Two([a, b]).sync(master, CompareSyncMode::Pixel),
            Err(ViewportError::InvalidPixelsPerPoint)
        );
        Ok(())
    }
}
