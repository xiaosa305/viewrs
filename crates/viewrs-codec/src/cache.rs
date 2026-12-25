use std::{
    collections::HashMap,
    fs::Metadata,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use crate::DecodedImage;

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

struct Entry {
    path: PathBuf,
    stamp: FileStamp,
    image: Arc<DecodedImage>,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

pub struct ImageCache {
    indices: HashMap<PathBuf, usize>,
    entries: Vec<Entry>,
    oldest: Option<usize>,
    newest: Option<usize>,
    current_bytes: usize,
    max_bytes: usize,
}

impl ImageCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            indices: HashMap::new(),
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
        let stamp = expected_stamp?;
        let index = *self.indices.get(path)?;
        if self.entries[index].stamp != stamp {
            self.remove_at(index);
            return None;
        }
        self.detach(index);
        self.append(index);
        Some(self.entries[index].image.clone())
    }

    pub fn insert(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        image: Arc<DecodedImage>,
    ) -> bool {
        let Some(stamp) = stamp else {
            return false;
        };
        let Some(bytes) = image
            .byte_size()
            .checked_add(image.raw_exif().map_or(0, <[u8]>::len))
        else {
            return false;
        };
        if self.max_bytes == 0 || bytes > self.max_bytes {
            return false;
        }
        self.remove(&path);
        self.evict_to(self.max_bytes - bytes);
        let index = self.entries.len();
        self.indices.insert(path.clone(), index);
        self.entries.push(Entry {
            path,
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
        let index = *self.indices.get(path)?;
        Some(self.remove_at(index))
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

    fn remove_at(&mut self, index: usize) -> Arc<DecodedImage> {
        self.detach(index);
        let entry = self.entries.swap_remove(index);
        self.indices.remove(&entry.path);
        self.current_bytes -= entry.bytes;
        // 末项移到空位后，修正路径索引、相邻节点及端点。
        if let Some(moved) = self.entries.get(index) {
            self.indices.insert(moved.path.clone(), index);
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
