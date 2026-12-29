//! 图片编解码与缓存。

mod avif;
mod cache;
mod cancel;
mod decode;
mod encode;
mod exif_info;
#[cfg(feature = "heic")]
mod heic;
mod icc;
mod jxl;
mod media;
mod pool;
#[cfg(feature = "raw")]
mod raw;
mod save;
mod svg;
mod thumbnail;
mod types;

pub use cache::{CacheStats, FileStamp, ImageCache};
pub use decode::{decode_bytes, decode_bytes_with_options, decode_path, decode_path_with_options};
pub use encode::{
    AlphaFlattenColor, EncodeError, EncodedExport, ExifPolicy, ExifWriteStatus, ExportFormat,
    ExportOptions, ExportOutcome, encode_to_bytes,
};
pub use exif_info::{ExifEntry, ExifParseError, ExifSummary, parse_exif_summary};
pub use icc::{ColorProfileStatus, convert_rgba_icc_to_srgb_with_cancel};
pub use media::{
    AnimationFrame, DecodedAnimation, DecodedMedia, LoopCount, decode_media_bytes,
    decode_media_bytes_with_options, decode_media_path, decode_media_path_with_options,
};
pub use pool::{DecodeEvent, DecodePool, DecodePoolConfig, MediaDecodeEvent};
pub use save::{export_to_path, export_to_path_with_commit};
pub use svg::VectorImage;
pub use thumbnail::{
    ThumbnailEvent, ThumbnailPool, ThumbnailPoolConfig, ThumbnailSubmitError,
    decode_thumbnail_path, decode_thumbnail_path_with_options,
};
pub use types::{
    DecodeError, DecodeLimits, DecodeOptions, DecodeRequestId, DecodedImage, ExifOrientation,
    ImageFormat,
};

pub use viewrs_core::CancelToken;

#[cfg(test)]
mod tests;
