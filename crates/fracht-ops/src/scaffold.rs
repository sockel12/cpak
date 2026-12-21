//! Writes a rendered project template to disk.

use std::path::{Path, PathBuf};

use fracht_core::layout;
use fracht_core::template::TemplateFile;

use crate::fsx::{self, BadLink, BadLinks, Hidden, IoError, Kind, Links, Vanished, Walk};

#[derive(Debug, thiserror::Error)]
pub enum ScaffoldError {
    #[error("{} already exists and is not empty\n  `init` adds a package to an existing directory", .0.display())]
    DestinationNotEmpty(PathBuf),
    #[error("{} exists and is not a directory\n  choose another path for the package", .0.display())]
    NotADirectory(PathBuf),
    #[error(transparent)]
    Io(#[from] IoError),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The destination must be new or empty.
    Create,
    /// Existing files are kept as they are.
    AddMissing,
}

/// Returns the paths of the files written.
pub fn write(dir: &Path, files: &[TemplateFile], mode: Mode) -> Result<Vec<String>, ScaffoldError> {
    if dir.exists() && !dir.is_dir() {
        return Err(ScaffoldError::NotADirectory(dir.to_owned()));
    }
    let occupied = dir.read_dir().is_ok_and(|mut entries| entries.next().is_some());
    if mode == Mode::Create && occupied {
        return Err(ScaffoldError::DestinationNotEmpty(dir.to_owned()));
    }
    let mut written = Vec::new();
    for file in files {
        let path = dir.join(&file.path);
        if fsx::write_new(&path, &file.contents)? {
            written.push(file.path.clone());
        }
    }
    Ok(written)
}

/// Creates the directories every package must have.
pub fn ensure_layout(dir: &Path) -> Result<(), IoError> {
    layout::REQUIRED_DIRS.iter().try_for_each(|required| fsx::create_dir_all(&dir.join(required)))
}

/// Reads one layer of a template kept on disk. Unlike source scanning this
/// includes hidden files, which templates use for `.gitignore` and the like.
pub fn read_layer(dir: &Path) -> Result<Vec<TemplateFile>, IoError> {
    const TEMPLATE: Walk = Walk {
        hidden: Hidden::Include,
        links: Links::Follow,
        bad_links: BadLinks::Report,
        vanished: Vanished::Fail,
    };
    let mut files = Vec::new();
    if dir.is_dir() {
        fsx::walk(dir, TEMPLATE, |entry| match entry.kind {
            Kind::Dir => Ok(true),
            Kind::NotDir(_) => {
                let contents = fsx::read(&entry.path)?;
                files.push(TemplateFile { path: entry.relative, contents });
                Ok(false)
            }
            Kind::BadLink(BadLink::Dangling(source)) => {
                Err(fsx::error("read", &entry.path)(source))
            }
            Kind::BadLink(BadLink::Repeated) => {
                Err(fsx::error("read", &entry.path)(fsx::reached_already()))
            }
            Kind::BadLink(_) => Err(fsx::error("read", &entry.path)(fsx::too_many_links())),
        })?;
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn a_name_that_exists_as_a_link_to_nothing_is_left_alone() {
        let dir = TestDir::new("scaffold-dangling");
        std::fs::create_dir_all(&dir).unwrap();
        symlink("elsewhere/target", dir.join("Fracht.toml")).unwrap();
        let files = [
            TemplateFile { path: "Fracht.toml".into(), contents: b"[package]\n".to_vec() },
            TemplateFile { path: "src/main.cpp".into(), contents: Vec::new() },
        ];

        let written = write(&dir, &files, Mode::AddMissing).unwrap();

        assert_eq!(written, ["src/main.cpp"]);
        assert!(!dir.join("elsewhere").exists());
        assert!(std::fs::symlink_metadata(dir.join("Fracht.toml")).unwrap().is_symlink());
    }

    #[test]
    fn a_layer_with_a_link_back_into_itself_is_refused_at_the_link() {
        let layer = TestDir::new("scaffold-cycle");
        fsx::write(&layer.join("src/main.cpp"), "").unwrap();
        symlink("..", layer.join("src/up")).unwrap();

        let error = read_layer(&layer).unwrap_err().to_string();

        let link = layer.join("src/up");
        assert!(error.starts_with(&format!("cannot read {}: ", link.display())), "{error}");
    }
}
