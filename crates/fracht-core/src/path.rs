//! Paths that a manifest names.

use serde::Deserialize;

/// A path or pattern inside the package, with `/` separators.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct RelativePath(String);

impl RelativePath {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `include`, the public include directory unless a manifest names others.
    pub fn include_dir() -> Self {
        Self(crate::layout::INCLUDE_DIR.to_owned())
    }
}

impl PartialEq<&str> for RelativePath {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl AsRef<str> for RelativePath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Why a text is not a [`RelativePath`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidPath {
    #[error("an empty path names nothing; write `.` for the package root")]
    Empty,
    #[error(
        "`{path}` is not a relative path with `/` separators; \
         write it relative to the package root, such as `build/cmake`"
    )]
    NotRelative { path: String },
    #[error("`{path}` leaves the package through `..`")]
    LeavesPackage { path: String },
}

impl TryFrom<String> for RelativePath {
    type Error = InvalidPath;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        if path.is_empty() {
            return Err(InvalidPath::Empty);
        }
        if path.starts_with('/') || path.contains('\\') {
            return Err(InvalidPath::NotRelative { path });
        }
        if path.split('/').any(|part| part == "..") {
            return Err(InvalidPath::LeavesPackage { path });
        }
        Ok(Self(path))
    }
}

#[cfg(test)]
mod tests {
    use crate::manifest::testing::parse_with;

    #[test]
    fn paths_outside_the_package_are_refused() {
        for (path, reason) in [
            ("", "an empty path names nothing"),
            ("/opt/zstd", "`/opt/zstd` is not a relative path"),
            ("build\\\\cmake", "is not a relative path with `/` separators"),
            ("../zstd", "`../zstd` leaves the package through `..`"),
            ("build/../../x", "leaves the package"),
        ] {
            let source_dir =
                format!("[build]\nsystem = \"cmake\"\n[build.cmake]\nsource-dir = \"{path}\"\n");
            let exclude = format!("[build]\nexclude = [\"{path}\"]\n");
            let list = |table: &str, key: &str| format!("{table}\n{key} = [\"a.c\", \"{path}\"]\n");
            for extra in [
                source_dir,
                exclude,
                list("[build]", "sources"),
                list("[build]", "include-dirs"),
                list("[build]", "private-include-dirs"),
                list("[exports]", "include-dirs"),
                list("[target.'cfg(unix)'.build]", "sources"),
            ] {
                let error = parse_with(&extra).unwrap_err().to_string();
                assert!(error.contains(reason) && error.contains("line "), "{error}");
            }
        }
    }
}
