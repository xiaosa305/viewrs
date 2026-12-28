use std::str::FromStr;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AppVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl AppVersion {
    pub fn is_newer_than(&self, current: &Self) -> bool {
        self > current
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseVersionError;

impl std::fmt::Display for ParseVersionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("expected a version of the form [v]major.minor.patch")
    }
}

impl std::error::Error for ParseVersionError {}

impl FromStr for AppVersion {
    type Err = ParseVersionError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut number = || {
            let part = parts.next().ok_or(ParseVersionError)?;
            if part.starts_with('+') || (part.len() > 1 && part.starts_with('0')) {
                return Err(ParseVersionError);
            }
            part.parse().map_err(|_| ParseVersionError)
        };
        let version = Self {
            major: number()?,
            minor: number()?,
            patch: number()?,
        };
        if parts.next().is_some() {
            return Err(ParseVersionError);
        }
        Ok(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_numeric_components_without_the_tag_prefix() {
        let current = "0.3.0".parse::<AppVersion>().unwrap();
        assert_eq!("v0.3.0".parse(), Ok(current));
        assert!(!current.is_newer_than(&current));
        for newer in ["0.3.1", "0.10.0", "1.0.0"] {
            let next = newer.parse::<AppVersion>().unwrap();
            assert!(next.is_newer_than(&current));
            assert!(!current.is_newer_than(&next));
        }
    }

    #[test]
    fn rejects_invalid_versions() {
        for bad in [
            "",
            "v",
            "1.2",
            "1..2",
            "1.2.3.4",
            "v01.2.3",
            "+1.2.3",
            "-1.2.3",
            "1.2.3 ",
            "vv1.2.3",
            "1.2.3-beta",
            "1.2.3+build",
            "18446744073709551616.0.0",
        ] {
            assert!(bad.parse::<AppVersion>().is_err(), "{bad}");
        }
    }
}
