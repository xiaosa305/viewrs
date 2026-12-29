use std::fmt;

/// EXIF 修正后，以原图左上角为原点的像素坐标。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImagePoint {
    pub x: f64,
    pub y: f64,
}

/// 以内容区左上角为原点的逻辑点坐标。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenVec {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

impl ImageSize {
    fn validate(self) -> Result<(), ViewportError> {
        if self.width == 0 || self.height == 0 {
            return Err(ViewportError::InvalidImageSize);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportSize {
    pub width: f64,
    pub height: f64,
}

impl ViewportSize {
    fn validate(self) -> Result<(), ViewportError> {
        if !positive(self.width) || !positive(self.height) {
            return Err(ViewportError::InvalidViewportSize);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageRect {
    pub min: ImagePoint,
    pub max: ImagePoint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub min: ScreenPoint,
    pub max: ScreenPoint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FitMode {
    Contain,
    ShrinkToFit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomLimits {
    min_scale: f64,
    max_scale: f64,
}

impl Default for ZoomLimits {
    fn default() -> Self {
        Self {
            min_scale: 0.005,
            max_scale: 64.0,
        }
    }
}

impl ZoomLimits {
    pub fn new(min_scale: f64, max_scale: f64) -> Result<Self, ViewportError> {
        if !positive(min_scale) || !positive(max_scale) || min_scale > max_scale {
            return Err(ViewportError::InvalidZoomLimits);
        }
        Ok(Self {
            min_scale,
            max_scale,
        })
    }

    pub fn min_scale(self) -> f64 {
        self.min_scale
    }

    pub fn max_scale(self) -> f64 {
        self.max_scale
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportError {
    InvalidImageSize,
    InvalidViewportSize,
    InvalidZoomLimits,
    InvalidPixelsPerPoint,
    ScaleOutsideLimits,
    OutOfRange,
}

impl fmt::Display for ViewportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidImageSize => "image dimensions must be positive",
            Self::InvalidViewportSize => "viewport dimensions must be finite and positive",
            Self::InvalidZoomLimits => "zoom limits must be finite, positive and ordered",
            Self::InvalidPixelsPerPoint => "pixels per point must be finite and positive",
            Self::ScaleOutsideLimits => "requested scale is outside the zoom limits",
            Self::OutOfRange => "value outside the representable range",
        })
    }
}

impl std::error::Error for ViewportError {}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

pub fn logical_to_physical(logical: f64, pixels_per_point: f64) -> Result<f64, ViewportError> {
    if !positive(pixels_per_point) {
        return Err(ViewportError::InvalidPixelsPerPoint);
    }
    let physical = logical * pixels_per_point;
    physical
        .is_finite()
        .then_some(physical)
        .ok_or(ViewportError::OutOfRange)
}

pub fn physical_to_logical(physical: f64, pixels_per_point: f64) -> Result<f64, ViewportError> {
    if !positive(pixels_per_point) {
        return Err(ViewportError::InvalidPixelsPerPoint);
    }
    let logical = physical / pixels_per_point;
    logical
        .is_finite()
        .then_some(logical)
        .ok_or(ViewportError::OutOfRange)
}

/// screen = image * scale + offset。缩放单位是 pt/px，偏移单位是 pt。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportTransform {
    scale: f64,
    offset: ScreenVec,
    limits: ZoomLimits,
}

impl ViewportTransform {
    pub fn scale(self) -> f64 {
        self.scale
    }

    pub fn offset(self) -> ScreenVec {
        self.offset
    }

    /// 允许缩小到整图适配所需的比例。若下限仍要求放大小图，ShrinkToFit 返回错误。
    pub fn fit(
        image: ImageSize,
        viewport: ViewportSize,
        mode: FitMode,
        mut limits: ZoomLimits,
    ) -> Result<Self, ViewportError> {
        image.validate()?;
        viewport.validate()?;
        let contain = (viewport.width / f64::from(image.width))
            .min(viewport.height / f64::from(image.height));
        if !positive(contain) {
            return Err(ViewportError::OutOfRange);
        }
        let scale = match mode {
            FitMode::Contain => contain,
            FitMode::ShrinkToFit => contain.min(1.0),
        }
        .min(limits.max_scale);
        limits.min_scale = limits.min_scale.min(contain);
        if scale < limits.min_scale {
            return Err(ViewportError::ScaleOutsideLimits);
        }
        Self::centered(image, viewport, scale, limits)
    }

    /// 按设备物理像素居中。如果 1:1 超出缩放范围则返回错误。
    pub fn actual_size(
        image: ImageSize,
        viewport: ViewportSize,
        pixels_per_point: f64,
        limits: ZoomLimits,
    ) -> Result<Self, ViewportError> {
        image.validate()?;
        viewport.validate()?;
        let scale = physical_to_logical(1.0, pixels_per_point)?;
        if !(limits.min_scale..=limits.max_scale).contains(&scale) {
            return Err(ViewportError::ScaleOutsideLimits);
        }
        Self::centered(image, viewport, scale, limits)
    }

    fn centered(
        image: ImageSize,
        viewport: ViewportSize,
        scale: f64,
        limits: ZoomLimits,
    ) -> Result<Self, ViewportError> {
        let offset = ScreenVec {
            x: (viewport.width - f64::from(image.width) * scale) / 2.0,
            y: (viewport.height - f64::from(image.height) * scale) / 2.0,
        };
        if !offset.x.is_finite() || !offset.y.is_finite() {
            return Err(ViewportError::OutOfRange);
        }
        Ok(Self {
            scale,
            offset,
            limits,
        })
    }

    pub(crate) fn centered_on(
        image: ImageSize,
        viewport: ViewportSize,
        center: ImagePoint,
        scale: f64,
        limits: ZoomLimits,
    ) -> Result<Self, ViewportError> {
        image.validate()?;
        viewport.validate()?;
        if !positive(scale) {
            return Err(ViewportError::OutOfRange);
        }
        let scale = scale.clamp(limits.min_scale, limits.max_scale);
        let offset = ScreenVec {
            x: (-center.x).mul_add(scale, viewport.width / 2.0),
            y: (-center.y).mul_add(scale, viewport.height / 2.0),
        };
        if !offset.x.is_finite()
            || !offset.y.is_finite()
            || !(f64::from(image.width) * scale).is_finite()
            || !(f64::from(image.height) * scale).is_finite()
        {
            return Err(ViewportError::OutOfRange);
        }
        let mut view = Self {
            scale,
            offset,
            limits,
        };
        view.clamp_pan(image, viewport);
        Ok(view)
    }

    pub fn image_to_screen(self, point: ImagePoint) -> Option<ScreenPoint> {
        let x = point.x.mul_add(self.scale, self.offset.x);
        let y = point.y.mul_add(self.scale, self.offset.y);
        (x.is_finite() && y.is_finite()).then_some(ScreenPoint { x, y })
    }

    pub fn screen_to_image(self, point: ScreenPoint) -> Option<ImagePoint> {
        let x = (point.x - self.offset.x) / self.scale;
        let y = (point.y - self.offset.y) / self.scale;
        (x.is_finite() && y.is_finite()).then_some(ImagePoint { x, y })
    }

    pub fn image_rect_to_screen(self, rect: ImageRect) -> Option<ScreenRect> {
        let min = self.image_to_screen(rect.min)?;
        let max = self.image_to_screen(rect.max)?;
        (min.x < max.x && min.y < max.y).then_some(ScreenRect { min, max })
    }

    pub fn image_bounds_in_screen(self, image: ImageSize) -> Option<ScreenRect> {
        self.image_rect_to_screen(ImageRect {
            min: ImagePoint { x: 0.0, y: 0.0 },
            max: ImagePoint {
                x: image.width.into(),
                y: image.height.into(),
            },
        })
    }

    /// 逆投影后裁剪到原图边界。无可见面积或输入无效时返回 None。
    pub fn visible_image_rect(self, image: ImageSize, viewport: ViewportSize) -> Option<ImageRect> {
        image.validate().ok()?;
        viewport.validate().ok()?;
        let mut min = self.screen_to_image(ScreenPoint { x: 0.0, y: 0.0 })?;
        let mut max = self.screen_to_image(ScreenPoint {
            x: viewport.width,
            y: viewport.height,
        })?;
        min.x = min.x.max(0.0);
        min.y = min.y.max(0.0);
        max.x = max.x.min(image.width.into());
        max.y = max.y.min(image.height.into());
        (min.x < max.x && min.y < max.y).then_some(ImageRect { min, max })
    }

    pub fn zoom_at(&mut self, anchor: ScreenPoint, factor: f64) -> bool {
        self.zoom_to_at(anchor, self.scale * factor)
    }

    pub fn zoom_to_at(&mut self, anchor: ScreenPoint, target_scale: f64) -> bool {
        if !positive(target_scale) {
            return false;
        }
        let scale = target_scale.clamp(self.limits.min_scale, self.limits.max_scale);
        if scale == self.scale {
            return false;
        }
        let Some(point) = self.screen_to_image(anchor) else {
            return false;
        };
        let offset = ScreenVec {
            x: (-point.x).mul_add(scale, anchor.x),
            y: (-point.y).mul_add(scale, anchor.y),
        };
        let candidate = Self {
            scale,
            offset,
            ..*self
        };
        let Some(recovered) = candidate.screen_to_image(anchor) else {
            return false;
        };

        // 偏移舍入误差经逆投影会被放大，按各轴量级估算，并以最大图像尺寸封顶。
        let tolerance = |screen: f64, image: f64| {
            let magnitude = (screen.abs() / scale)
                .max(image.abs())
                .min(f64::from(u32::MAX));
            (2.0 * f64::EPSILON * magnitude).max(1e-9)
        };
        if (recovered.x - point.x).abs() > tolerance(anchor.x, point.x)
            || (recovered.y - point.y).abs() > tolerance(anchor.y, point.y)
        {
            return false;
        }
        *self = candidate;
        true
    }

    pub fn pan_by(&mut self, delta: ScreenVec) -> bool {
        let offset = ScreenVec {
            x: self.offset.x + delta.x,
            y: self.offset.y + delta.y,
        };
        if !offset.x.is_finite() || !offset.y.is_finite() || self.offset == offset {
            return false;
        }
        self.offset = offset;
        true
    }

    /// 小于视口的轴居中，其余轴限制在两边之间。无效输入或无需调整时返回 false。
    pub fn clamp_pan(&mut self, image: ImageSize, viewport: ViewportSize) -> bool {
        if image.validate().is_err() || viewport.validate().is_err() {
            return false;
        }
        let dx = viewport.width - f64::from(image.width) * self.scale;
        let dy = viewport.height - f64::from(image.height) * self.scale;
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let axis = |offset: f64, space: f64| {
            if space >= 0.0 {
                space / 2.0
            } else {
                offset.clamp(space, 0.0)
            }
        };
        let offset = ScreenVec {
            x: axis(self.offset.x, dx),
            y: axis(self.offset.y, dy),
        };
        let changed = self.offset != offset;
        self.offset = offset;
        changed
    }

    pub fn keep_center_on_resize(&mut self, old: ViewportSize, new: ViewportSize) -> bool {
        if old.validate().is_err() || new.validate().is_err() {
            return false;
        }
        self.pan_by(ScreenVec {
            x: (new.width - old.width) / 2.0,
            y: (new.height - old.height) / 2.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: ViewportSize = ViewportSize {
        width: 320.0,
        height: 240.0,
    };
    const IMAGE: ImageSize = ImageSize {
        width: 80,
        height: 40,
    };
    const ANCHOR: ScreenPoint = ScreenPoint {
        x: 31.25,
        y: 147.75,
    };

    fn actual() -> ViewportTransform {
        ViewportTransform::actual_size(IMAGE, VIEW, 1.0, ZoomLimits::default()).unwrap()
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn clamps_each_axis_independently_and_centers_small_images() {
        let mut t = actual();
        t.pan_by(ScreenVec { x: 50.0, y: -30.0 });
        assert!(t.clamp_pan(IMAGE, VIEW));
        assert_eq!(t, actual());
        assert!(!t.clamp_pan(IMAGE, VIEW));
        t.zoom_at(ANCHOR, 5.0);
        t.pan_by(ScreenVec {
            x: -1000.0,
            y: 500.0,
        });
        assert!(t.clamp_pan(IMAGE, VIEW));
        assert_eq!(t.offset(), ScreenVec { x: -80.0, y: 20.0 });
        t.zoom_at(ANCHOR, 100.0);
        for (delta, x, y) in [(1e10, 0.0, 0.0), (-1e10, -4800.0, -2320.0)] {
            t.pan_by(ScreenVec { x: delta, y: delta });
            assert!(t.clamp_pan(IMAGE, VIEW));
            assert_eq!(t.offset(), ScreenVec { x, y });
        }
    }

    #[test]
    fn invalid_pan_bounds_never_partially_update_offsets() {
        let mut t = actual();
        t.pan_by(ScreenVec { x: 1.0, y: 1.0 });
        let before = t;
        assert!(!t.clamp_pan(ImageSize { height: 0, ..IMAGE }, VIEW));
        assert!(!t.clamp_pan(
            IMAGE,
            ViewportSize {
                width: f64::NAN,
                ..VIEW
            }
        ));
        assert_eq!(t, before);
        let limits = ZoomLimits::new(1.0, f64::MAX).unwrap();
        let mut t = ViewportTransform::actual_size(IMAGE, VIEW, 1.0, limits).unwrap();
        assert!(t.zoom_at(ScreenPoint { x: 0.0, y: 0.0 }, 1e305));
        let before = t;
        assert!(!t.clamp_pan(
            ImageSize {
                height: u32::MAX,
                ..IMAGE
            },
            VIEW
        ));
        assert_eq!(t, before);
    }

    #[test]
    fn round_trips_at_extreme_scales() {
        let image = ImageSize {
            width: 1_000_000,
            height: 750_000,
        };
        let mut transform =
            ViewportTransform::fit(image, VIEW, FitMode::Contain, ZoomLimits::default()).unwrap();
        let point = ImagePoint {
            x: 834_567.123,
            y: 334_567.89,
        };
        for scale in [0.00032, 0.005, 1.25, 64.0] {
            transform.zoom_to_at(ScreenPoint { x: 160.0, y: 120.0 }, scale);
            assert_eq!(transform.scale(), scale);
            let projected = transform.image_to_screen(point).unwrap();
            let recovered = transform.screen_to_image(projected).unwrap();
            close(recovered.x, point.x);
            close(recovered.y, point.y);
            let projected = transform
                .image_to_screen(transform.screen_to_image(ANCHOR).unwrap())
                .unwrap();
            close(projected.x, ANCHOR.x);
            close(projected.y, ANCHOR.y);
        }
    }

    #[test]
    fn changing_anchors_and_repeated_limit_hits_preserve_position() {
        let mut transform = actual();
        for _ in 0..100 {
            for (anchor, factor) in [
                (ANCHOR, 1.25),
                (ScreenPoint { x: 319.5, y: 239.5 }, 0.8),
                (ScreenPoint { x: 0.0, y: 0.0 }, 1.1),
                (ANCHOR, 1.0 / 1.1),
            ] {
                let before = transform.screen_to_image(anchor).unwrap();
                assert!(transform.zoom_at(anchor, factor));
                let after = transform.screen_to_image(anchor).unwrap();
                close(before.x, after.x);
                close(before.y, after.y);
            }
        }
        for (target, limit, factor) in [(100.0, 64.0, 1.5), (0.001, 0.005, 0.75)] {
            let point = transform.screen_to_image(ANCHOR).unwrap();
            assert!(transform.zoom_to_at(ANCHOR, target));
            assert_eq!(transform.scale(), limit);
            let after = transform.screen_to_image(ANCHOR).unwrap();
            close(point.x, after.x);
            close(point.y, after.y);
            let snapshot = transform;
            for _ in 0..100 {
                assert!(!transform.zoom_at(ANCHOR, factor));
                assert!(!transform.zoom_to_at(ANCHOR, target));
            }
            assert_eq!(transform, snapshot);
        }
    }

    #[test]
    fn zoom_rejects_unrepresentable_anchors_without_mutation() {
        let mut transform = actual();
        let extreme = ScreenPoint {
            x: f64::MAX,
            y: 0.0,
        };
        assert!(transform.screen_to_image(extreme).is_some());
        for factor in [1.5, 2.0] {
            assert!(!transform.zoom_at(extreme, factor));
            assert_eq!(transform, actual());
        }

        let limits = ZoomLimits::new(1e-30, 64.0).unwrap();
        let mut transform = ViewportTransform::actual_size(IMAGE, VIEW, 1.0, limits).unwrap();
        let snapshot = transform;
        assert!(!transform.zoom_to_at(ANCHOR, 1e-30));
        assert_eq!(transform, snapshot);
    }

    #[test]
    fn zoom_accepts_rounding_at_huge_image_center() {
        let image = ImageSize {
            width: u32::MAX,
            height: 4096,
        };
        let mut transform =
            ViewportTransform::fit(image, VIEW, FitMode::Contain, ZoomLimits::default()).unwrap();
        let center = ScreenPoint { x: 160.0, y: 120.0 };
        let before = transform.screen_to_image(center).unwrap();
        assert!(transform.zoom_at(center, 1.1));
        let after = transform.screen_to_image(center).unwrap();
        assert!((before.x - after.x).abs() < 1e-6);
        assert!((before.y - after.y).abs() < 1e-6);
    }

    #[test]
    fn small_images_center_with_or_without_enlargement() {
        let contain =
            ViewportTransform::fit(IMAGE, VIEW, FitMode::Contain, ZoomLimits::default()).unwrap();
        assert_eq!(contain.scale(), 4.0);
        assert_eq!(contain.offset(), ScreenVec { x: 0.0, y: 40.0 });
        let shrink =
            ViewportTransform::fit(IMAGE, VIEW, FitMode::ShrinkToFit, ZoomLimits::default())
                .unwrap();
        assert_eq!(shrink.scale(), 1.0);
        assert_eq!(shrink.offset(), ScreenVec { x: 120.0, y: 100.0 });
        let capped = ViewportTransform::fit(
            IMAGE,
            VIEW,
            FitMode::Contain,
            ZoomLimits::new(0.1, 2.0).unwrap(),
        )
        .unwrap();
        assert_eq!(capped.scale(), 2.0);
        assert_eq!(capped.offset(), ScreenVec { x: 80.0, y: 80.0 });
    }

    #[test]
    fn huge_images_fit_below_default_minimum_and_can_zoom_back_out() {
        for mode in [FitMode::Contain, FitMode::ShrinkToFit] {
            for image in [
                ImageSize {
                    width: u32::MAX,
                    height: 4096,
                },
                ImageSize {
                    width: 4096,
                    height: u32::MAX,
                },
            ] {
                let mut transform =
                    ViewportTransform::fit(image, VIEW, mode, ZoomLimits::default()).unwrap();
                let fit_scale = transform.scale();
                assert!(fit_scale < ZoomLimits::default().min_scale());
                let bounds = transform.image_bounds_in_screen(image).unwrap();
                close(bounds.min.x + bounds.max.x, VIEW.width);
                close(bounds.min.y + bounds.max.y, VIEW.height);
                assert!(bounds.min.x >= 0.0 && bounds.min.y >= 0.0);
                assert!(bounds.min.x == 0.0 || bounds.min.y == 0.0);
                assert!(!transform.zoom_at(ANCHOR, 0.5));
                assert!(transform.zoom_at(ANCHOR, 2.0));
                assert!(transform.zoom_at(ANCHOR, 0.25));
                assert_eq!(transform.scale(), fit_scale);
            }
        }
    }

    #[test]
    fn physical_pixels_and_actual_size_obey_dpi_and_limits() {
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let transform =
                ViewportTransform::actual_size(IMAGE, VIEW, ppp, ZoomLimits::default()).unwrap();
            assert_eq!(transform.scale(), 1.0 / ppp);
            let bounds = transform.image_bounds_in_screen(IMAGE).unwrap();
            close(bounds.max.x + bounds.min.x, VIEW.width);
            close(bounds.max.y + bounds.min.y, VIEW.height);
            close(
                logical_to_physical(bounds.max.x - bounds.min.x, ppp).unwrap(),
                80.0,
            );
            close(
                physical_to_logical(80.0, ppp).unwrap(),
                bounds.max.x - bounds.min.x,
            );
            close(
                physical_to_logical(logical_to_physical(-42.5, ppp).unwrap(), ppp).unwrap(),
                -42.5,
            );
        }
        let limits = ZoomLimits::new(1.0, 1.0).unwrap();
        assert!(ViewportTransform::actual_size(IMAGE, VIEW, 1.0, limits).is_ok());
        for ppp in [0.5, 2.0] {
            assert_eq!(
                ViewportTransform::actual_size(IMAGE, VIEW, ppp, limits),
                Err(ViewportError::ScaleOutsideLimits)
            );
        }
    }

    #[test]
    fn panning_clips_visible_pixels_and_resize_preserves_center() {
        let mut transform = actual();
        assert!(transform.pan_by(ScreenVec {
            x: -140.0,
            y: 125.0
        }));
        let visible = transform.visible_image_rect(IMAGE, VIEW).unwrap();
        assert_eq!(visible.min, ImagePoint { x: 20.0, y: 0.0 });
        assert_eq!(visible.max, ImagePoint { x: 80.0, y: 15.0 });
        let projected = transform.image_rect_to_screen(visible).unwrap();
        assert_eq!(projected.min, ScreenPoint { x: 0.0, y: 225.0 });
        assert_eq!(projected.max, ScreenPoint { x: 60.0, y: 240.0 });
        assert!(transform.pan_by(ScreenVec { x: -60.0, y: 0.0 }));
        assert_eq!(transform.visible_image_rect(IMAGE, VIEW), None);
        assert!(transform.zoom_at(ANCHOR, 2.0));
        let center = transform.screen_to_image(ScreenPoint { x: 160.0, y: 120.0 });
        let new = ViewportSize {
            width: 801.0,
            height: 161.0,
        };
        assert!(transform.keep_center_on_resize(VIEW, new));
        assert_eq!(
            transform.screen_to_image(ScreenPoint { x: 400.5, y: 80.5 }),
            center
        );
        assert!(!transform.keep_center_on_resize(new, new));
    }

    #[test]
    fn shrink_rejects_limits_that_require_enlargement() {
        let limits = ZoomLimits::new(2.0, 4.0).unwrap();
        assert_eq!(
            ViewportTransform::fit(IMAGE, VIEW, FitMode::ShrinkToFit, limits),
            Err(ViewportError::ScaleOutsideLimits)
        );
    }

    #[test]
    fn invalid_sizes_scales_and_dpi_are_rejected() {
        let limits = ZoomLimits::default();
        let mut transform = actual();
        for image in [
            ImageSize { width: 0, ..IMAGE },
            ImageSize { height: 0, ..IMAGE },
        ] {
            assert_eq!(
                ViewportTransform::fit(image, VIEW, FitMode::Contain, limits),
                Err(ViewportError::InvalidImageSize)
            );
            assert!(ViewportTransform::actual_size(image, VIEW, 1.0, limits).is_err());
            assert_eq!(transform.image_bounds_in_screen(image), None);
            assert_eq!(transform.visible_image_rect(image, VIEW), None);
        }
        assert!(ZoomLimits::new(2.0, 1.0).is_err());
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(ZoomLimits::new(bad, 1.0).is_err());
            assert!(ZoomLimits::new(1.0, bad).is_err());
            assert!(logical_to_physical(1.0, bad).is_err());
            assert!(physical_to_logical(1.0, bad).is_err());
            assert_eq!(
                ViewportTransform::actual_size(IMAGE, VIEW, bad, limits),
                Err(ViewportError::InvalidPixelsPerPoint)
            );
            assert!(!transform.zoom_at(ANCHOR, bad));
            assert!(!transform.zoom_to_at(ANCHOR, bad));
            for view in [
                ViewportSize { width: bad, ..VIEW },
                ViewportSize {
                    height: bad,
                    ..VIEW
                },
            ] {
                assert_eq!(
                    ViewportTransform::fit(IMAGE, view, FitMode::Contain, limits),
                    Err(ViewportError::InvalidViewportSize)
                );
                assert!(ViewportTransform::actual_size(IMAGE, view, 1.0, limits).is_err());
                assert_eq!(transform.visible_image_rect(IMAGE, view), None);
                assert!(!transform.keep_center_on_resize(VIEW, view));
                assert!(!transform.keep_center_on_resize(view, VIEW));
            }
            assert_eq!(transform, actual());
        }
    }

    #[test]
    fn malformed_coordinates_and_overflow_never_corrupt_state() {
        let mut transform = actual();
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let anchor = ScreenPoint { x: bad, y: 0.0 };
            assert!(!transform.pan_by(ScreenVec { x: 0.0, y: bad }));
            assert!(!transform.zoom_at(anchor, 2.0));
            assert_eq!(transform.screen_to_image(anchor), None);
            assert_eq!(
                transform.image_to_screen(ImagePoint { x: 0.0, y: bad }),
                None
            );
            assert!(logical_to_physical(bad, 1.0).is_err());
            assert!(physical_to_logical(bad, 1.0).is_err());
        }
        for x in [-1.0, 0.0, f64::NAN] {
            assert_eq!(
                transform.image_rect_to_screen(ImageRect {
                    min: ImagePoint { x: 0.0, y: 0.0 },
                    max: ImagePoint { x, y: 10.0 },
                }),
                None
            );
        }
        assert!(logical_to_physical(f64::MAX, 2.0).is_err());
        assert!(physical_to_logical(f64::MAX, 0.5).is_err());
        assert!(!transform.zoom_at(
            ScreenPoint {
                x: f64::MAX,
                y: 0.0
            },
            4.0
        ));
        assert_eq!(transform, actual());
        assert!(transform.zoom_at(ANCHOR, 2.0));
        assert_eq!(
            transform.image_to_screen(ImagePoint {
                x: f64::MAX,
                y: 0.0
            }),
            None
        );
        let delta = ScreenVec {
            x: f64::MAX,
            y: 1.0,
        };
        assert!(transform.pan_by(delta));
        let snapshot = transform;
        assert!(!transform.pan_by(delta));
        assert_eq!(transform, snapshot);
    }
}
