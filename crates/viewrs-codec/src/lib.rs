//! 图片解码与缓存。

mod cache;
mod cancel;
mod decode;
mod pool;
mod types;

pub use cache::{CacheStats, FileStamp, ImageCache};
pub use cancel::CancelToken;
pub use decode::{decode_bytes, decode_path};
pub use pool::{DecodeEvent, DecodePool, DecodePoolConfig};
pub use types::{
    DecodeError, DecodeLimits, DecodeRequestId, DecodedImage, ExifOrientation, ImageFormat,
};

#[cfg(test)]
mod tests;
