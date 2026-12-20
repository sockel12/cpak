//! The tool's user-visible names.

use std::sync::OnceLock;

pub const TOOL_NAME: &str = "fracht";
pub const MANIFEST_FILE: &str = "Fracht.toml";
pub const LOCK_FILE: &str = "Fracht.lock";
pub const ARCHIVE_EXTENSION: &str = "fracht";
pub const HOME_ENV: &str = "FRACHT_HOME";
pub const HOME_DIR_NAME: &str = ".fracht";
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");

/// What `--version` prints after the tool name, for example `0.1.1 (667d087fc 2026-12-19)`.
/// The commit is left out when the build could not find out which one it was.
pub fn version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let commit = option_env!("FRACHT_COMMIT").zip(option_env!("FRACHT_COMMIT_DATE"));
        format_version(RELEASE, commit)
    })
}

fn format_version(version: &str, commit: Option<(&str, &str)>) -> String {
    match commit {
        Some((hash, date)) => format!("{version} ({hash} {date})"),
        None => version.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::format_version;

    #[test]
    fn version_with_commit() {
        assert_eq!(
            format_version("0.1.1", Some(("667d087fc", "2026-12-19"))),
            "0.1.1 (667d087fc 2026-12-19)"
        );
    }

    #[test]
    fn version_without_commit() {
        assert_eq!(format_version("0.1.1", None), "0.1.1");
    }
}
