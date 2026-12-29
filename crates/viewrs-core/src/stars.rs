use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, SeqAccess, Visitor},
};
use std::{
    collections::BTreeSet,
    fmt,
    path::{Path, PathBuf},
};

pub const MAX_STARS: usize = 50_000;

#[cfg(not(windows))]
pub(crate) fn path_key(path: &Path) -> PathBuf {
    path.to_owned()
}

#[cfg(windows)]
pub(crate) fn path_key(path: &Path) -> PathBuf {
    use crate::directory::single_mapping;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut units = Vec::new();
    for decoded in char::decode_utf16(path.as_os_str().encode_wide()) {
        match decoded {
            Ok('/') => units.push(b'\\' as u16),
            Ok(c) => {
                let lower = single_mapping(c, c.to_lowercase());
                let folded = single_mapping(lower, lower.to_uppercase());
                units.extend_from_slice(folded.encode_utf16(&mut [0; 2]));
            }
            Err(err) => units.push(err.unpaired_surrogate()),
        }
    }
    let unc = r"\\?\UNC\";
    let extended = r"\\?\";
    if units.iter().copied().take(unc.len()).eq(unc.encode_utf16()) {
        units.splice(..unc.len(), r"\\".encode_utf16());
    } else if units
        .iter()
        .copied()
        .take(extended.len())
        .eq(extended.encode_utf16())
    {
        units.drain(..extended.len());
    }
    std::ffi::OsString::from_wide(&units).into()
}

#[derive(Debug, Eq, PartialEq)]
pub struct StarLimitReached;

#[derive(Debug, Default, Serialize)]
#[serde(transparent)]
pub struct StarStore {
    paths: BTreeSet<PathBuf>,
}

impl StarStore {
    pub fn len(&self) -> usize {
        self.paths.len()
    }
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn is_starred(&self, path: &Path) -> bool {
        self.paths.contains(&path_key(path))
    }

    fn insert(&mut self, key: PathBuf) -> Result<(), StarLimitReached> {
        if self.len() >= MAX_STARS && !self.paths.contains(&key) {
            return Err(StarLimitReached);
        }
        self.paths.insert(key);
        Ok(())
    }

    /// Returns the new starred state.
    pub fn toggle(&mut self, path: &Path) -> Result<bool, StarLimitReached> {
        let key = path_key(path);
        if self.paths.remove(&key) {
            return Ok(false);
        }
        self.insert(key)?;
        Ok(true)
    }

    pub fn on_renamed(&mut self, old: &Path, new: &Path) {
        if self.paths.remove(&path_key(old)) {
            self.paths.insert(path_key(new));
        }
    }

    pub fn on_removed(&mut self, path: &Path) {
        self.paths.remove(&path_key(path));
    }
}

impl<'de> Deserialize<'de> for StarStore {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Stars;
        impl<'de> Visitor<'de> for Stars {
            type Value = StarStore;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of starred paths")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut store = StarStore::default();
                while let Some(path) = seq.next_element::<PathBuf>()? {
                    store
                        .insert(path_key(&path))
                        .map_err(|_| A::Error::custom("too many starred paths"))?;
                }
                Ok(store)
            }
        }
        deserializer.deserialize_seq(Stars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirectoryIndex;

    #[cfg(windows)]
    #[test]
    fn windows_aliases_share_one_key() {
        let aliases = [
            r"\\?\C:\Dir\Photo.JPG",
            "C:/dir/photo.jpg",
            r"c:\DIR\PHOTO.jpg",
        ];
        let mut stars: StarStore = serde_json::from_value(serde_json::json!(aliases)).unwrap();
        assert_eq!(stars.len(), 1);
        for alias in aliases {
            assert!(stars.is_starred(Path::new(alias)));
        }
        let unc = Path::new(r"\\?\UNC\server\share\photo.jpg");
        stars.on_renamed(Path::new(aliases[1]), unc);
        assert!(!stars.is_starred(Path::new(aliases[0])));
        assert!(stars.is_starred(Path::new("//Server/Share/PHOTO.jpg")));
        stars.on_removed(unc);
        assert!(stars.is_empty());
    }

    #[test]
    fn filtered_selection_and_json_roundtrip() {
        let paths = ["10.jpg", "1.jpg", "2.jpg"].map(PathBuf::from);
        let mut index = DirectoryIndex::from_paths(paths.clone(), Some(&paths[1]));
        let mut stars = StarStore::default();
        assert_eq!(index.starred(&stars).current(), None);
        assert_eq!(stars.toggle(&paths[0]), Ok(true));
        assert_eq!(stars.toggle(&paths[2]), Ok(true));
        let saved = serde_json::to_string(&stars).unwrap();
        let stars = serde_json::from_str(&saved).unwrap();
        let view = index.starred(&stars);
        assert_eq!(view.entries(), ["2.jpg", "10.jpg"].map(PathBuf::from));
        assert_eq!(view.current_index(), Some(0));
        index.last();
        assert_eq!(index.starred(&stars).current(), Some(paths[0].as_path()));
    }

    #[test]
    fn capacity_applies_to_loading_and_toggling() {
        let mut paths: Vec<_> = (0..MAX_STARS).map(|i| i.to_string()).collect();
        let mut stars: StarStore =
            serde_json::from_str(&serde_json::to_string(&paths).unwrap()).unwrap();
        assert_eq!(stars.toggle(Path::new("extra")), Err(StarLimitReached));
        assert_eq!(stars.toggle(Path::new("1")), Ok(false));
        paths.push("extra".into());
        assert!(
            serde_json::from_str::<StarStore>(&serde_json::to_string(&paths).unwrap()).is_err()
        );
    }
}
