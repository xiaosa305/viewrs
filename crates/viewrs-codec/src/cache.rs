use std::{
    collections::HashMap,
    fs::Metadata,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use crate::{DecodeOptions, DecodedImage, DecodedMedia};
use viewrs_core::RgbaBuffer;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileStamp {
    pub len: u64,
    pub modified: SystemTime,
}

impl FileStamp {
    pub fn from_metadata(metadata: &Metadata) -> Option<Self> {
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheStats {
    pub entry_count: usize,
    pub current_bytes: usize,
    pub max_bytes: usize,
}

enum Cached {
    FirstFrame(Arc<DecodedImage>),
    Media(Arc<DecodedMedia>),
    Thumbnail(Arc<RgbaBuffer>),
}

impl Cached {
    fn image(&self) -> Option<Arc<DecodedImage>> {
        match self {
            Self::FirstFrame(image) => Some(image.clone()),
            Self::Thumbnail(_) => None,
            Self::Media(media) => match media.as_ref() {
                DecodedMedia::Static(image) => Some(image.clone()),
                _ => None,
            },
        }
    }
}

struct Entry {
    path: PathBuf,
    options: DecodeOptions,
    stamp: FileStamp,
    image: Cached,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

pub struct ImageCache {
    // 两种 ICC 模式分别按路径索引，共用一条 LRU 链和字节预算。
    indices: [HashMap<PathBuf, usize>; 2],
    entries: Vec<Entry>,
    oldest: Option<usize>,
    newest: Option<usize>,
    current_bytes: usize,
    max_bytes: usize,
}

impl ImageCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            indices: Default::default(),
            entries: Vec::new(),
            oldest: None,
            newest: None,
            current_bytes: 0,
            max_bytes,
        }
    }

    pub fn get(
        &mut self,
        path: &Path,
        expected_stamp: Option<FileStamp>,
    ) -> Option<Arc<DecodedImage>> {
        self.get_with_options(path, expected_stamp, DecodeOptions::default())
    }

    pub fn get_with_options(
        &mut self,
        path: &Path,
        expected_stamp: Option<FileStamp>,
        options: DecodeOptions,
    ) -> Option<Arc<DecodedImage>> {
        let index = self.lookup(path, expected_stamp?, options)?;
        let image = self.entries[index].image.image()?;
        self.detach(index);
        self.append(index);
        Some(image)
    }

    pub fn get_media(
        &mut self,
        path: &Path,
        expected_stamp: Option<FileStamp>,
    ) -> Option<Arc<DecodedMedia>> {
        self.get_media_with_options(path, expected_stamp, DecodeOptions::default())
    }

    pub fn get_media_with_options(
        &mut self,
        path: &Path,
        expected_stamp: Option<FileStamp>,
        options: DecodeOptions,
    ) -> Option<Arc<DecodedMedia>> {
        let index = self.lookup(path, expected_stamp?, options)?;
        let Cached::Media(media) = &self.entries[index].image else {
            return None;
        };
        let media = media.clone();
        self.detach(index);
        self.append(index);
        Some(media)
    }

    fn peek(&self, key: &Path, options: DecodeOptions) -> Option<&Cached> {
        let index = *self.indices[usize::from(options.icc_enabled)].get(key)?;
        Some(&self.entries[index].image)
    }

    pub(crate) fn has_media(&self, path: &Path, options: DecodeOptions) -> bool {
        matches!(self.peek(path, options), Some(Cached::Media(_)))
    }

    pub(crate) fn peek_thumbnail(
        &self,
        key: &Path,
        options: DecodeOptions,
    ) -> Option<Arc<RgbaBuffer>> {
        match self.peek(key, options)? {
            Cached::Thumbnail(image) => Some(image.clone()),
            _ => None,
        }
    }

    pub(crate) fn get_thumbnail(
        &mut self,
        key: &Path,
        stamp: Option<FileStamp>,
        options: DecodeOptions,
    ) -> Option<Arc<RgbaBuffer>> {
        let index = self.lookup(key, stamp?, options)?;
        let Cached::Thumbnail(image) = &self.entries[index].image else {
            return None;
        };
        let image = image.clone();
        self.detach(index);
        self.append(index);
        Some(image)
    }

    pub(crate) fn insert_thumbnail(
        &mut self,
        key: PathBuf,
        stamp: Option<FileStamp>,
        image: Arc<RgbaBuffer>,
        options: DecodeOptions,
    ) -> bool {
        self.insert_entry(key, stamp, options, Cached::Thumbnail(image))
    }

    fn lookup(&mut self, path: &Path, stamp: FileStamp, options: DecodeOptions) -> Option<usize> {
        let index = *self.indices[usize::from(options.icc_enabled)].get(path)?;
        if self.entries[index].stamp != stamp {
            self.remove_at(index);
            return None;
        }
        Some(index)
    }

    pub fn insert(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        image: Arc<DecodedImage>,
    ) -> bool {
        self.insert_with_options(path, stamp, image, DecodeOptions::default())
    }

    pub fn insert_with_options(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        image: Arc<DecodedImage>,
        options: DecodeOptions,
    ) -> bool {
        self.insert_entry(path, stamp, options, Cached::FirstFrame(image))
    }

    pub fn insert_media(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        media: Arc<DecodedMedia>,
    ) -> bool {
        self.insert_media_with_options(path, stamp, media, DecodeOptions::default())
    }

    pub fn insert_media_with_options(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        media: Arc<DecodedMedia>,
        options: DecodeOptions,
    ) -> bool {
        self.insert_entry(path, stamp, options, Cached::Media(media))
    }

    fn insert_entry(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        options: DecodeOptions,
        image: Cached,
    ) -> bool {
        let Some(stamp) = stamp else {
            return false;
        };
        let bytes = match &image {
            Cached::FirstFrame(image) => image
                .byte_size()
                .checked_add(image.raw_exif().map_or(0, <[u8]>::len)),
            Cached::Media(media) => media.checked_byte_size(),
            Cached::Thumbnail(image) => Some(image.byte_size()),
        };
        let Some(bytes) = bytes else {
            return false;
        };
        if bytes == 0 || bytes > self.max_bytes {
            return false;
        }
        self.remove_with_options(&path, options);
        self.evict_to(self.max_bytes - bytes);
        let index = self.entries.len();
        self.indices[usize::from(options.icc_enabled)].insert(path.clone(), index);
        self.entries.push(Entry {
            path,
            options,
            stamp,
            image,
            bytes,
            prev: None,
            next: None,
        });
        self.append(index);
        self.current_bytes += bytes;
        true
    }

    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.evict_to(max_bytes);
        self.max_bytes = max_bytes;
    }

    pub fn remove(&mut self, path: &Path) -> Option<Arc<DecodedImage>> {
        self.remove_with_options(path, DecodeOptions::default())
    }

    pub fn remove_with_options(
        &mut self,
        path: &Path,
        options: DecodeOptions,
    ) -> Option<Arc<DecodedImage>> {
        let index = *self.indices[usize::from(options.icc_enabled)].get(path)?;
        self.remove_at(index).image()
    }

    pub fn clear(&mut self) {
        *self = Self::new(self.max_bytes);
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entry_count: self.len(),
            current_bytes: self.current_bytes,
            max_bytes: self.max_bytes,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn evict_to(&mut self, target: usize) {
        while self.current_bytes > target {
            let Some(index) = self.oldest else {
                break;
            };
            self.remove_at(index);
        }
    }

    fn detach(&mut self, index: usize) {
        let Entry { prev, next, .. } = self.entries[index];
        if let Some(i) = prev {
            self.entries[i].next = next;
        } else {
            self.oldest = next;
        }
        if let Some(i) = next {
            self.entries[i].prev = prev;
        } else {
            self.newest = prev;
        }
    }

    fn append(&mut self, index: usize) {
        self.entries[index].prev = self.newest;
        self.entries[index].next = None;
        if let Some(i) = self.newest {
            self.entries[i].next = Some(index);
        } else {
            self.oldest = Some(index);
        }
        self.newest = Some(index);
    }

    fn remove_at(&mut self, index: usize) -> Cached {
        self.detach(index);
        let entry = self.entries.swap_remove(index);
        self.indices[usize::from(entry.options.icc_enabled)].remove(&entry.path);
        self.current_bytes -= entry.bytes;
        // 末项移到空位后，修正路径索引、相邻节点及端点。
        if let Some(moved) = self.entries.get(index) {
            self.indices[usize::from(moved.options.icc_enabled)].insert(moved.path.clone(), index);
            let (prev, next) = (moved.prev, moved.next);
            if let Some(i) = prev {
                self.entries[i].next = Some(index);
            } else {
                self.oldest = Some(index);
            }
            if let Some(i) = next {
                self.entries[i].prev = Some(index);
            } else {
                self.newest = Some(index);
            }
        }
        entry.image
    }
}
