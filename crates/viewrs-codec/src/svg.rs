use crate::{
    CancelToken, DecodeError, DecodeLimits, DecodedImage, ExifOrientation, ImageFormat,
    cancel::check_cancelled,
    decode::{guarded_decode, unpremultiply},
};
use resvg::{
    tiny_skia::{PixmapMut, Transform},
    usvg,
};
use viewrs_core::{ImageSize, RgbaBuffer};

/// Cache only normalized source, so the retained vector bytes are measurable.
/// The parser tree and raster workspace are scoped to a single render.
#[derive(Debug)]
pub struct VectorImage {
    size: ImageSize,
    source: Box<str>,
}

impl VectorImage {
    pub(crate) fn parse(
        bytes: &[u8],
        limits: &DecodeLimits,
        cancel: &CancelToken,
    ) -> Result<Self, DecodeError> {
        let text = source(bytes)?;
        let (_, size) = parse_tree(text, limits, cancel)?;
        Ok(Self {
            size,
            source: text.into(),
        })
    }

    pub fn size(&self) -> ImageSize {
        self.size
    }
    pub fn byte_size(&self) -> usize {
        self.source.len()
    }

    pub fn rasterize_svg_with_cancel(
        &self,
        target: ImageSize,
        limits: &DecodeLimits,
        cancel: &CancelToken,
    ) -> Result<RgbaBuffer, DecodeError> {
        check_cancelled(cancel)?;
        check_target(target, limits)?;
        let (tree, _) = parse_tree(&self.source, limits, cancel)?;
        render(&tree, target, limits, cancel)
    }
}

pub(crate) fn thumbnail(
    bytes: &[u8],
    max_edge: u32,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, DecodeError> {
    let (tree, size) = parse_tree(source(bytes)?, limits, cancel)?;
    render(
        &tree,
        crate::thumbnail::target_size(size, max_edge),
        limits,
        cancel,
    )
}

pub(crate) fn decode(
    bytes: &[u8],
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<DecodedImage, DecodeError> {
    let (tree, size) = parse_tree(source(bytes)?, limits, cancel)?;
    Ok(DecodedImage {
        icc_status: crate::ColorProfileStatus::None,
        buffer: render(&tree, size, limits, cancel)?,
        format: ImageFormat::Svg,
        orientation: ExifOrientation::Normal,
        raw_exif: None,
    })
}

fn source(bytes: &[u8]) -> Result<&str, DecodeError> {
    let text = std::str::from_utf8(bytes).map_err(|e| DecodeError::DecodeFailed(e.to_string()))?;
    Ok(text.trim_start_matches('\u{feff}').trim())
}

fn parse_tree(
    text: &str,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<(usvg::Tree, ImageSize), DecodeError> {
    check_cancelled(cancel)?;
    if text.len() as u64 > limits.max_alloc_bytes {
        return Err(DecodeError::LimitExceeded);
    }
    let tree = guarded_decode(|| {
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        usvg::Tree::from_str(text, &options)
            .map_err(|error| DecodeError::DecodeFailed(error.to_string()))
    })?;
    check_cancelled(cancel)?;
    let intrinsic = tree.size().to_int_size();
    let size = ImageSize {
        width: intrinsic.width(),
        height: intrinsic.height(),
    };
    if size.width > limits.max_width || size.height > limits.max_height {
        return Err(DecodeError::LimitExceeded);
    }
    Ok((tree, size))
}

fn check_target(size: ImageSize, limits: &DecodeLimits) -> Result<(), DecodeError> {
    if size.width == 0 || size.height == 0 {
        return Err(DecodeError::InvalidDimensions);
    }
    // resvg builds a signed clip rectangle extending to five times the canvas.
    let max_side = i32::MAX as u32 / 5;
    if size.width > limits.max_width.min(max_side)
        || size.height > limits.max_height.min(max_side)
        || u64::from(size.width) * u64::from(size.height)
            > limits.max_alloc_bytes.min(isize::MAX as u64) / 4
    {
        return Err(DecodeError::LimitExceeded);
    }
    Ok(())
}

// resvg allocates a pattern tile at the transformed size, before clipping to the viewport.
fn check_patterns(
    group: &usvg::Group,
    transform: Transform,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<(), DecodeError> {
    check_cancelled(cancel)?;
    let mut mask = group.mask();
    while let Some(layer) = mask {
        check_patterns(layer.root(), transform, limits, cancel)?;
        mask = layer.mask();
    }
    for filter in group.filters() {
        for primitive in filter.primitives() {
            if let usvg::filter::Kind::Image(image) = primitive.kind() {
                // feImage preserves scale but drops rotation and skew.
                let (sx, sy) = transform.get_scale();
                check_patterns(image.root(), Transform::from_scale(sx, sy), limits, cancel)?;
            }
        }
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => check_patterns(
                child,
                transform.pre_concat(child.transform()),
                limits,
                cancel,
            )?,
            usvg::Node::Path(path) => {
                for paint in [
                    path.fill().map(|fill| fill.paint()),
                    path.stroke().map(|stroke| stroke.paint()),
                ] {
                    if let Some(usvg::Paint::Pattern(pattern)) = paint {
                        let (sx, sy) = transform.pre_concat(pattern.transform()).get_scale();
                        let tile = ImageSize {
                            width: (pattern.rect().width() * sx).round() as u32,
                            height: (pattern.rect().height() * sy).round() as u32,
                        };
                        if tile.width != 0 && tile.height != 0 {
                            check_target(tile, limits)?;
                            check_patterns(
                                pattern.root(),
                                Transform::from_scale(sx, sy),
                                limits,
                                cancel,
                            )?;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn render(
    tree: &usvg::Tree,
    target: ImageSize,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, DecodeError> {
    check_target(target, limits)?;
    check_cancelled(cancel)?;
    let transform = Transform::from_scale(
        target.width as f32 / tree.size().width(),
        target.height as f32 / tree.size().height(),
    );
    if !tree.patterns().is_empty() {
        check_patterns(tree.root(), transform, limits, cancel)?;
    }
    let mut rgba = guarded_decode(|| {
        let mut pixels = RgbaBuffer::new_filled(target, [0; 4])
            .map_err(|_| DecodeError::LimitExceeded)?
            .into_raw();
        let mut canvas = PixmapMut::from_bytes(&mut pixels, target.width, target.height)
            .ok_or(DecodeError::InvalidDimensions)?;
        resvg::render(tree, transform, &mut canvas);
        Ok(pixels)
    })?;
    unpremultiply(&mut rgba, cancel)?;
    RgbaBuffer::new(target, rgba).map_err(|_| DecodeError::InvalidDimensions)
}
