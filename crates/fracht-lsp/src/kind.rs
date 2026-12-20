//! Which of fracht's files a path is, by its name and place.

use std::path::Path;

use fracht_core::brand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Manifest,
    /// `config.toml` in a `.fracht` directory or the home.
    Settings,
    /// `credentials.toml` in a `.fracht` directory or the home; fracht reads
    /// only the home's, but `~/.fracht` is the home when the editor's
    /// environment lacks the `FRACHT_HOME` of the shell.
    Credentials,
}

/// `home` is the fracht home directory, if there is one.
pub fn kind_of(path: &Path, home: Option<&Path>) -> Option<FileKind> {
    let name = path.file_name()?.to_str()?;
    let dir = path.parent();
    let in_home = home.is_some_and(|home| dir == Some(home));
    let in_project_dir =
        dir.and_then(Path::file_name).is_some_and(|dir| dir == brand::HOME_DIR_NAME);
    match name {
        brand::MANIFEST_FILE => Some(FileKind::Manifest),
        "config.toml" if in_home || in_project_dir => Some(FileKind::Settings),
        "credentials.toml" if in_home || in_project_dir => Some(FileKind::Credentials),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_known_by_name_and_directory() {
        let home = Some(Path::new("/h/fh"));
        let kind = |path: &str| kind_of(Path::new(path), home);
        assert_eq!(kind("/w/app/Fracht.toml"), Some(FileKind::Manifest));
        assert_eq!(kind("/w/app/.fracht/config.toml"), Some(FileKind::Settings));
        assert_eq!(kind("/h/fh/config.toml"), Some(FileKind::Settings));
        assert_eq!(kind("/h/fh/credentials.toml"), Some(FileKind::Credentials));
        assert_eq!(kind("/w/app/.fracht/credentials.toml"), Some(FileKind::Credentials));
        assert_eq!(kind("/w/app/credentials.toml"), None);
        assert_eq!(kind("/w/app/config.toml"), None);
        assert_eq!(kind("/w/app/Cargo.toml"), None);
        assert_eq!(kind("/w/app/fracht.toml"), None);
        assert_eq!(kind_of(Path::new("/h/fh/credentials.toml"), None), None);
        assert_eq!(
            kind_of(Path::new("/h/.fracht/credentials.toml"), None),
            Some(FileKind::Credentials)
        );
    }
}
