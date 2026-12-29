use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::natural_cmp;

/// Checks an extension without its leading dot.
pub fn is_supported_image_extension(extension: &str) -> bool {
    [
        "jpg", "jpeg", "png", "bmp", "tif", "tiff", "ico", "tga", "pnm", "pbm", "pgm", "ppm",
        "pam", "qoi", "gif", "webp", "svg", "avif", "jxl",
    ]
    .iter()
    .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

pub fn is_heic_extension(extension: &str) -> bool {
    ["heic", "heif", "hif"]
        .iter()
        .any(|ext| extension.eq_ignore_ascii_case(ext))
}

pub fn is_raw_extension(extension: &str) -> bool {
    [
        "dng", "cr2", "cr3", "nef", "nrw", "arw", "orf", "raf", "rw2", "pef", "srw", "3fr", "iiq",
        "mos", "erf", "kdc", "mrw", "dcr", "crw", "rwl", "mef", "ori", "fff", "x3f", "ari", "crm",
        "dcs", "qtk",
    ]
    .iter()
    .any(|ext| extension.eq_ignore_ascii_case(ext))
}

pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(is_supported_image_extension)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WrapMode {
    Clamp,
    Wrap,
}

/// A missing requested path leaves the cursor unset until an explicit selection.
#[derive(Debug)]
pub struct DirectoryIndex {
    entries: Vec<PathBuf>,
    current: Option<usize>,
}

impl DirectoryIndex {
    pub fn from_paths<I: IntoIterator<Item = PathBuf>>(paths: I, current: Option<&Path>) -> Self {
        Self::from_unfiltered_paths(
            paths
                .into_iter()
                .filter(|path| is_supported_image_path(path)),
            current,
        )
    }

    /// Accepts all extensions, with the same deduplication and ordering as from_paths.
    pub fn from_unfiltered_paths<I: IntoIterator<Item = PathBuf>>(
        paths: I,
        current: Option<&Path>,
    ) -> Self {
        let unique: HashSet<_> = paths.into_iter().collect();
        let mut entries: Vec<_> = unique.into_iter().collect();
        entries.sort_unstable_by(|a, b| compare_paths(a, b));
        let mut index = Self {
            entries,
            current: None,
        };
        index.current = match current {
            Some(path) => index.find_path(path),
            None => (!index.is_empty()).then_some(0),
        };
        index
    }

    pub fn filtered(&self, mut include: impl FnMut(&Path) -> bool) -> Self {
        let entries: Vec<_> = self
            .entries
            .iter()
            .filter(|path| include(path))
            .cloned()
            .collect();
        let current = self
            .current()
            .and_then(|path| entries.iter().position(|entry| entry == path))
            .or_else(|| (!entries.is_empty()).then_some(0));
        Self { entries, current }
    }

    pub fn starred(&self, stars: &crate::StarStore) -> Self {
        self.filtered(|path| stars.is_starred(path))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&Path> {
        self.entries.get(self.current?).map(PathBuf::as_path)
    }

    pub fn position_one_based(&self) -> Option<usize> {
        self.current.map(|i| i + 1)
    }

    pub fn next(&mut self, mode: WrapMode) -> Option<&Path> {
        self.step(1, mode)
    }

    pub fn prev(&mut self, mode: WrapMode) -> Option<&Path> {
        self.step(-1, mode)
    }

    pub fn step(&mut self, delta: isize, mode: WrapMode) -> Option<&Path> {
        self.select_index(self.adjacent_index(delta, mode)?)
    }

    pub fn first(&mut self) -> Option<&Path> {
        self.select_index(0)
    }

    pub fn last(&mut self) -> Option<&Path> {
        self.select_index(self.len().checked_sub(1)?)
    }

    pub fn clear_selection(&mut self) {
        self.current = None;
    }

    pub fn select_index(&mut self, index: usize) -> Option<&Path> {
        let entry = self.entries.get(index)?;
        self.current = Some(index);
        Some(entry)
    }

    pub fn select_path(&mut self, path: &Path) -> Option<&Path> {
        self.select_index(self.find_path(path)?)
    }

    pub fn peek_adjacent(&self, offset: isize, mode: WrapMode) -> Option<&Path> {
        self.entries
            .get(self.adjacent_index(offset, mode)?)
            .map(PathBuf::as_path)
    }

    fn adjacent_index(&self, delta: isize, mode: WrapMode) -> Option<usize> {
        let index = self.current?;
        let len = self.len();
        Some(match mode {
            WrapMode::Clamp => index.saturating_add_signed(delta).min(len - 1),
            WrapMode::Wrap => {
                // A valid cursor implies a nonempty Vec; reduce before adding.
                let offset = delta.rem_euclid(len as isize) as usize;
                (index + offset) % len
            }
        })
    }

    fn find_path(&self, path: &Path) -> Option<usize> {
        let exact = self.entries.iter().position(|entry| entry == path);
        #[cfg(windows)]
        if exact.is_none() {
            return self.entries.iter().position(|entry| {
                entry
                    .components()
                    .map(component_key)
                    .eq(path.components().map(component_key))
            });
        }
        exact
    }
}

#[cfg(windows)]
fn component_key(component: std::path::Component<'_>) -> Vec<u8> {
    let bytes = component.as_os_str().as_encoded_bytes();
    let mut key = Vec::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            // Keep case mappings one-to-one, so e.g. ß never becomes SS.
            let lower = single_mapping(c, c.to_lowercase());
            let folded = single_mapping(lower, lower.to_uppercase());
            key.extend_from_slice(folded.encode_utf8(&mut [0; 4]).as_bytes());
        }
        key.extend_from_slice(chunk.invalid());
    }
    key
}

#[cfg(windows)]
pub(crate) fn single_mapping(original: char, mut mapped: impl Iterator<Item = char>) -> char {
    match (mapped.next(), mapped.next()) {
        (Some(single), None) => single,
        _ => original,
    }
}

fn compare_paths(a: &Path, b: &Path) -> Ordering {
    let left = a.file_name().unwrap_or_default().to_string_lossy();
    let right = b.file_name().unwrap_or_default().to_string_lossy();
    natural_cmp(&left, &right)
        .then_with(|| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()))
        .then_with(|| a.as_os_str().cmp(b.as_os_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use WrapMode::{Clamp, Wrap};

    #[test]
    fn filters_all_supported_extensions_without_reading_files() {
        let extensions = [
            "JpG", "JpeG", "PnG", "BmP", "TiF", "TifF", "IcO", "TgA", "PnM", "PbM", "PgM", "PpM",
            "PaM", "QoI", "GiF", "WebP", "SvG", "AViF", "JxL",
        ];
        for ext in extensions {
            for spelling in [
                ext.to_owned(),
                ext.to_ascii_uppercase(),
                ext.to_ascii_lowercase(),
            ] {
                assert!(is_supported_image_extension(&spelling));
                assert!(is_supported_image_path(Path::new(&format!(
                    "目录/image.1.{spelling}"
                ))));
            }
        }
        for name in [
            "x.jpg.txt",
            "x.raw",
            "x.apng",
            "x",
            "x.",
            ".png",
            "x.png ",
            "x.png/y",
        ] {
            assert!(!is_supported_image_path(Path::new(name)));
        }
    }

    #[test]
    fn deduplicates_paths_and_sorts_by_name_then_full_path() {
        let paths = [
            "dir2/10.jpg",
            "dir10/2.jpg",
            "dir2/2.jpg",
            "dir2/./2.jpg",
            "dir10/2.jpg",
            "1.txt",
        ]
        .map(PathBuf::from);
        let filtered = DirectoryIndex::from_paths(paths.clone(), Some(Path::new("1.txt")));
        assert_eq!(
            filtered.entries(),
            ["dir2/2.jpg", "dir10/2.jpg", "dir2/10.jpg"].map(PathBuf::from)
        );
        assert_eq!(filtered.current_index(), None);
        let all = DirectoryIndex::from_unfiltered_paths(paths, None);
        assert_eq!(all.len(), 4);
        assert_eq!(all.current(), Some(Path::new("1.txt")));
        assert_eq!(&all.entries()[1..], filtered.entries());
    }

    fn index(current: Option<&Path>) -> DirectoryIndex {
        DirectoryIndex::from_paths(
            ["10.jpg", "1.jpg", "3.jpg", "2.jpg"].map(PathBuf::from),
            current,
        )
    }

    #[test]
    fn locates_current_and_preserves_selection_on_failure() {
        for (i, name) in ["1.jpg", "2.jpg", "3.jpg", "10.jpg"]
            .into_iter()
            .enumerate()
        {
            let path = Some(Path::new(name));
            let directory = index(path);
            assert_eq!(directory.current_index(), Some(i));
            assert_eq!(directory.current(), path);
            assert_eq!(directory.position_one_based(), Some(i + 1));
        }
        let mut directory = index(None);
        assert_eq!(directory.current_index(), Some(0));
        assert_eq!(directory.last(), Some(Path::new("10.jpg")));
        assert_eq!(directory.first(), Some(Path::new("1.jpg")));
        assert_eq!(
            directory.select_path(Path::new("3.jpg")),
            Some(Path::new("3.jpg"))
        );
        assert_eq!(directory.select_index(1), Some(Path::new("2.jpg")));
        assert_eq!(directory.select_index(usize::MAX), None);
        assert_eq!(directory.select_path(Path::new("missing.jpg")), None);
        assert_eq!(directory.position_one_based(), Some(2));
    }

    #[test]
    fn exact_match_precedes_platform_case_fallback() {
        let paths = ["图/É.PNG", "图/é.png"].map(PathBuf::from);
        let fallback = DirectoryIndex::from_paths(paths.clone(), Some(Path::new("图/é.Png")));
        assert_eq!(fallback.current_index(), cfg!(windows).then_some(0));
        let mut directory = DirectoryIndex::from_paths(paths, Some(Path::new("图/é.png")));
        assert_eq!(directory.current_index(), Some(1));
        #[cfg(windows)]
        assert_eq!(
            directory.select_path(Path::new(r"图\é.Png")),
            Some(Path::new("图/É.PNG"))
        );
        #[cfg(not(windows))]
        assert_eq!(directory.select_path(Path::new("图/é.Png")), None);
    }

    #[test]
    fn no_relative_navigation_without_a_cursor() {
        for mut directory in [
            DirectoryIndex::from_paths([], None),
            index(Some(Path::new("absent.jpg"))),
        ] {
            for mode in [Clamp, Wrap] {
                assert_eq!(directory.next(mode), None);
                assert_eq!(directory.prev(mode), None);
                assert_eq!(directory.step(isize::MIN, mode), None);
                assert_eq!(directory.peek_adjacent(1, mode), None);
                assert_eq!(directory.current_index(), None);
                assert_eq!(directory.position_one_based(), None);
            }
            if directory.is_empty() {
                assert_eq!(directory.first(), None);
                assert_eq!(directory.last(), None);
            } else {
                assert_eq!(directory.first(), Some(Path::new("1.jpg")));
                assert_eq!(directory.next(Clamp), Some(Path::new("2.jpg")));
            }
        }
    }

    #[test]
    fn single_entry_stays_selected_in_both_modes() {
        let mut directory = DirectoryIndex::from_paths([PathBuf::from("1.jpg")], None);
        let only = Some(Path::new("1.jpg"));
        for mode in [Clamp, Wrap] {
            assert_eq!(directory.next(mode), only);
            assert_eq!(directory.prev(mode), only);
            assert_eq!(directory.step(isize::MIN, mode), only);
            assert_eq!(directory.step(isize::MAX, mode), only);
            assert_eq!(directory.peek_adjacent(-1, mode), only);
            assert_eq!(directory.position_one_based(), Some(1));
        }
    }

    #[test]
    fn navigation_clamps_or_wraps_and_peeking_never_moves_the_cursor() {
        let mut directory = index(None);
        let first = Some(Path::new("1.jpg"));
        let last = Some(Path::new("10.jpg"));
        assert_eq!(directory.prev(Clamp), first);
        assert_eq!(directory.prev(Wrap), last);
        assert_eq!(directory.next(Clamp), last);
        assert_eq!(directory.next(Wrap), first);
        assert_eq!(directory.step(6, Wrap), Some(Path::new("3.jpg")));
        assert_eq!(directory.step(-5, Wrap), Some(Path::new("2.jpg")));
        assert_eq!(directory.peek_adjacent(-2, Wrap), last);
        assert_eq!(directory.peek_adjacent(-2, Clamp), first);
        assert_eq!(directory.current_index(), Some(1));
        assert_eq!(directory.step(isize::MAX, Clamp), last);
        assert_eq!(directory.step(isize::MAX, Wrap), Some(Path::new("3.jpg")));
        assert_eq!(directory.step(isize::MIN, Wrap), Some(Path::new("3.jpg")));
        assert_eq!(directory.step(isize::MIN, Clamp), first);
    }

    #[cfg(windows)]
    #[test]
    fn case_fallback_matches_single_characters_without_expanding_them() {
        let paths = ["Σ.jpg", "straße.jpg"].map(PathBuf::from);
        let mut directory = DirectoryIndex::from_paths(paths, Some(Path::new("ς.JPG")));
        assert_eq!(directory.current(), Some(Path::new("Σ.jpg")));
        assert_eq!(
            directory.select_path(Path::new("STRAẞE.jpg")),
            Some(Path::new("straße.jpg"))
        );
        assert_eq!(directory.select_path(Path::new("STRASSE.jpg")), None);
    }

    #[cfg(windows)]
    #[test]
    fn unpaired_surrogates_are_distinct_from_replacement_characters() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        let mut invalid = PathBuf::from(OsString::from_wide(&[0xd800]));
        let mut mixed = invalid.clone().into_os_string();
        mixed.push("É.jpg");
        let mut requested = invalid.clone().into_os_string();
        requested.push("é.JPG");
        let directory = DirectoryIndex::from_paths([mixed.into()], Some(Path::new(&requested)));
        assert_eq!(directory.current_index(), Some(0));

        invalid.set_extension("jpg");
        let replacement = PathBuf::from("\u{fffd}.jpg");
        let mut directory =
            DirectoryIndex::from_paths([invalid.clone(), replacement.clone()], Some(&invalid));
        assert_eq!(directory.len(), 2);
        assert_eq!(directory.current(), Some(invalid.as_path()));
        assert_eq!(
            directory.select_path(Path::new("\u{fffd}.JPG")),
            Some(replacement.as_path())
        );
        let missing = DirectoryIndex::from_paths([invalid], Some(&replacement));
        assert_eq!(missing.current_index(), None);
    }
}
