//! 图片编解码与缓存。

mod avif;
mod cache;
mod cancel;
mod decode;
mod encode;
mod exif_info;
mod jxl;
mod media;
mod pool;
mod save;
mod svg;
mod thumbnail;
mod types;

pub use cache::{CacheStats, FileStamp, ImageCache};
pub use decode::{decode_bytes, decode_path};
pub use encode::{
    AlphaFlattenColor, EncodeError, EncodedExport, ExifPolicy, ExifWriteStatus, ExportFormat,
    ExportOptions, ExportOutcome, encode_to_bytes,
};
pub use exif_info::{ExifEntry, ExifParseError, ExifSummary, parse_exif_summary};
pub use media::{
    AnimationFrame, DecodedAnimation, DecodedMedia, LoopCount, decode_media_bytes,
    decode_media_path,
};
pub use pool::{DecodeEvent, DecodePool, DecodePoolConfig, MediaDecodeEvent};
pub use save::export_to_path;
pub use svg::VectorImage;
pub use thumbnail::{
    ThumbnailEvent, ThumbnailPool, ThumbnailPoolConfig, ThumbnailSubmitError, decode_thumbnail_path,
};
pub use types::{
    DecodeError, DecodeLimits, DecodeRequestId, DecodedImage, ExifOrientation, ImageFormat,
};

pub use viewrs_core::CancelToken;

#[cfg(test)]
mod tests;
