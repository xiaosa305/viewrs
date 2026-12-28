//! 图片编解码与缓存。

mod avif;
mod cache;
mod cancel;
mod decode;
mod encode;
mod jxl;
mod media;
mod pool;
mod save;
mod svg;
mod types;

pub use cache::{CacheStats, FileStamp, ImageCache};
pub use decode::{decode_bytes, decode_path};
pub use encode::{
    AlphaFlattenColor, EncodeError, EncodedExport, ExifPolicy, ExifWriteStatus, ExportFormat,
    ExportOptions, ExportOutcome, encode_to_bytes,
};
pub use media::{
    AnimationFrame, DecodedAnimation, DecodedMedia, LoopCount, decode_media_bytes,
    decode_media_path,
};
pub use pool::{DecodeEvent, DecodePool, DecodePoolConfig};
pub use save::export_to_path;
pub use svg::VectorImage;
pub use types::{
    DecodeError, DecodeLimits, DecodeRequestId, DecodedImage, ExifOrientation, ImageFormat,
};

pub use viewrs_core::CancelToken;

#[cfg(test)]
mod tests;
