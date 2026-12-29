use crate::{ImageSize, stars::path_key};
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchResizeSpec {
    MaxEdge(u32),
    Fixed {
        width: u32,
        height: u32,
        keep_aspect: bool,
    },
}

impl BatchResizeSpec {
    pub fn output_size(self, source: ImageSize) -> Option<ImageSize> {
        if source.width == 0 || source.height == 0 {
            return None;
        }
        let (width, height, keep_aspect) = match self {
            Self::MaxEdge(edge) => (edge.min(source.width), edge.min(source.height), true),
            Self::Fixed {
                width,
                height,
                keep_aspect,
            } => (width, height, keep_aspect),
        };
        if width == 0 || height == 0 {
            return None;
        }
        if !keep_aspect {
            return Some(ImageSize { width, height });
        }
        let scale = (f64::from(width) / f64::from(source.width))
            .min(f64::from(height) / f64::from(source.height));
        Some(ImageSize {
            width: ((f64::from(source.width) * scale).round() as u32).clamp(1, width),
            height: ((f64::from(source.height) * scale).round() as u32).clamp(1, height),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WatermarkAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    Tile,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WatermarkSpec {
    pub anchor: WatermarkAnchor,
    pub margin: u32,
    pub opacity: f32,
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchConflictPolicy {
    Skip,
    #[default]
    RenameSuffix,
    Overwrite,
}

#[derive(Default, Debug)]
pub struct BatchJobSpec {
    pub output_dir: Option<PathBuf>,
    pub conflict: BatchConflictPolicy,
    pub resize: Option<BatchResizeSpec>,
    pub watermark: Option<WatermarkSpec>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchTargetError {
    InvalidName,
    InvalidPath,
    ProtectedInput,
    ReservedTarget,
}

pub fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

fn checked_key(path: &Path, absolute: bool) -> Result<PathBuf, BatchTargetError> {
    #[cfg(windows)]
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        use std::path::Prefix;
        match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share)
                if server.to_str().is_some_and(valid_name)
                    && share.to_str().is_some_and(valid_name) => {}
            _ => return Err(BatchTargetError::InvalidPath),
        }
    }
    let path = path_key(path);
    if path.is_absolute() != absolute || path.as_os_str().is_empty() {
        return Err(BatchTargetError::InvalidPath);
    }
    let mut key = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => continue,
            Component::ParentDir => {
                if !key.pop() {
                    return Err(BatchTargetError::InvalidPath);
                }
            }
            Component::Normal(name) => {
                if cfg!(windows) && !name.to_str().is_some_and(valid_name) {
                    return Err(BatchTargetError::InvalidPath);
                }
                key.push(name);
            }
            Component::Prefix(_) | Component::RootDir if !absolute => {
                return Err(BatchTargetError::InvalidPath);
            }
            _ => key.push(component),
        }
    }
    Ok(key)
}

impl BatchJobSpec {
    /// All paths use a single base. The host must resolve filesystem links and recheck
    /// file identity before writing. None means the conflicting output was skipped.
    pub fn resolve_target(
        &self,
        source: &Path,
        file_name: &str,
        inputs: &[PathBuf],
        existing: &[PathBuf],
        reserved: &[PathBuf],
    ) -> Result<Option<PathBuf>, BatchTargetError> {
        if !valid_name(file_name) {
            return Err(BatchTargetError::InvalidName);
        }
        let key = |path: &Path| checked_key(path, source.is_absolute());
        let keys = |paths: &[PathBuf]| {
            paths
                .iter()
                .map(|path| key(path))
                .collect::<Result<HashSet<_>, _>>()
        };
        let protected = keys(inputs)?;
        let existing = keys(existing)?;
        let reserved = keys(reserved)?;
        self.resolve_target_indexed(source, file_name, &protected, &reserved, |_, candidate| {
            Ok(existing.contains(candidate))
        })
    }

    /// Same conflict rules as resolve_target. For large jobs, reuse validated
    /// path keys and query the filesystem only for actual candidate names.
    pub fn resolve_target_indexed(
        &self,
        source: &Path,
        file_name: &str,
        protected: &HashSet<PathBuf>,
        reserved: &HashSet<PathBuf>,
        mut exists: impl FnMut(&Path, &Path) -> Result<bool, BatchTargetError>,
    ) -> Result<Option<PathBuf>, BatchTargetError> {
        if !valid_name(file_name) {
            return Err(BatchTargetError::InvalidName);
        }
        let parent = source
            .parent()
            .filter(|_| source.file_name().is_some())
            .ok_or(BatchTargetError::InvalidPath)?;
        let output = self
            .output_dir
            .clone()
            .unwrap_or_else(|| parent.join("viewrs-output"));
        if output.as_os_str().is_empty() {
            return Err(BatchTargetError::InvalidPath);
        }
        let key = |path: &Path| checked_key(path, source.is_absolute());
        let source_key = key(source)?;
        let name = Path::new(file_name);
        let stem = name
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or(BatchTargetError::InvalidName)?;
        let extension = &file_name[stem.len()..];
        let mut target = output.join(name);
        let mut suffix = 0usize;
        loop {
            let candidate = key(&target)?;
            let input = source_key == candidate || protected.contains(&candidate);
            let booked = reserved.contains(&candidate);
            if !input && !booked && !exists(&target, &candidate)? {
                return Ok(Some(target));
            }
            match self.conflict {
                BatchConflictPolicy::Skip => return Ok(None),
                BatchConflictPolicy::Overwrite if input => {
                    return Err(BatchTargetError::ProtectedInput);
                }
                BatchConflictPolicy::Overwrite if booked => {
                    return Err(BatchTargetError::ReservedTarget);
                }
                BatchConflictPolicy::Overwrite => return Ok(Some(target)),
                BatchConflictPolicy::RenameSuffix => {
                    suffix += 1;
                    let renamed = format!("{stem}_{suffix}{extension}");
                    if !valid_name(&renamed) {
                        return Err(BatchTargetError::InvalidName);
                    }
                    target = output.join(renamed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_default_suffix_skip_and_overwrite() {
        let mut job = BatchJobSpec::default();
        let source = Path::new("src/photo.jpg");
        let output = Path::new("src/viewrs-output");
        let resolve = |job: &BatchJobSpec| {
            job.resolve_target(
                source,
                "photo.jpg",
                &[output.join("photo_2.jpg")],
                &[output.join("photo.jpg")],
                &[output.join("photo_1.jpg")],
            )
        };
        assert_eq!(resolve(&job), Ok(Some(output.join("photo_3.jpg"))));
        job.conflict = BatchConflictPolicy::Skip;
        assert_eq!(resolve(&job), Ok(None));
        job.conflict = BatchConflictPolicy::Overwrite;
        assert_eq!(resolve(&job), Ok(Some(output.join("photo.jpg"))));
        job.output_dir = Some("src/temp/..".into());
        assert_eq!(resolve(&job), Err(BatchTargetError::ProtectedInput));
        assert_eq!(
            job.resolve_target(source, "other.png", &["src/other.png".into()], &[], &[]),
            Err(BatchTargetError::ProtectedInput)
        );
        assert_eq!(
            job.resolve_target(source, "other.png", &[], &[], &["src/other.png".into()]),
            Err(BatchTargetError::ReservedTarget)
        );
    }

    #[cfg(windows)]
    #[test]
    fn extended_case_alias_cannot_overwrite_an_input() {
        let job = BatchJobSpec {
            output_dir: Some("c:/DIR".into()),
            conflict: BatchConflictPolicy::Overwrite,
            ..Default::default()
        };
        assert_eq!(
            job.resolve_target(
                Path::new(r"\\?\C:\Dir\Photo.JPG"),
                "photo.jpg",
                &[],
                &[],
                &[]
            ),
            Err(BatchTargetError::ProtectedInput)
        );
    }

    #[cfg(windows)]
    #[test]
    fn rejects_device_paths_in_all_roles() {
        let source = Path::new(r"D:\Dir\photo.jpg");
        let mut job = BatchJobSpec {
            output_dir: Some(r"D:\Dir".into()),
            conflict: BatchConflictPolicy::Overwrite,
            ..Default::default()
        };
        for path in [
            r"\\.\D:\Dir\photo.jpg",
            r"\\?\GLOBALROOT\Device\Volume\photo.jpg",
            r"\\?\Volume{X}\photo.jpg",
        ] {
            assert_eq!(
                job.resolve_target(Path::new(path), "photo.jpg", &[], &[], &[]),
                Err(BatchTargetError::InvalidPath)
            );
            assert_eq!(
                job.resolve_target(source, "other.jpg", &[path.into()], &[], &[]),
                Err(BatchTargetError::InvalidPath)
            );
        }
        job.output_dir = Some(r"\\.\D:\Dir".into());
        assert_eq!(
            job.resolve_target(source, "photo.jpg", &[], &[], &[]),
            Err(BatchTargetError::InvalidPath)
        );
    }

    #[test]
    fn rejects_unsafe_names() {
        for name in [
            "",
            ".",
            "..",
            "../file",
            "file.",
            "file ",
            r"x\file",
            "file:stream",
            "a?",
            "a\n",
            "nul",
            "Con .jpg",
            "COM1.png",
            "LpT².jpg",
            "aux.bmp",
        ] {
            assert_eq!(
                BatchJobSpec::default().resolve_target(Path::new("pic.jpg"), name, &[], &[], &[]),
                Err(BatchTargetError::InvalidName),
                "{name:?}"
            );
        }
    }

    #[test]
    fn resize_obeys_bounds_and_aspect() {
        let size = |width, height| ImageSize { width, height };
        let input = size(80, 40);
        let fixed = |keep_aspect| BatchResizeSpec::Fixed {
            width: 100,
            height: 100,
            keep_aspect,
        };
        assert_eq!(
            BatchResizeSpec::MaxEdge(100).output_size(input),
            Some(input)
        );
        assert_eq!(
            BatchResizeSpec::MaxEdge(20).output_size(input),
            Some(size(20, 10))
        );
        assert_eq!(
            BatchResizeSpec::MaxEdge(1).output_size(input),
            Some(size(1, 1))
        );
        assert_eq!(BatchResizeSpec::MaxEdge(0).output_size(input), None);
        assert_eq!(fixed(true).output_size(input), Some(size(100, 50)));
        assert_eq!(fixed(false).output_size(input), Some(size(100, 100)));
    }
}
