//! Writes a rendered project template to disk.

use std::path::{Path, PathBuf};

use fracht_core::layout;
use fracht_core::template::TemplateFile;

use crate::fsx::{self, IoError};

#[derive(Debug, thiserror::Error)]
pub enum ScaffoldError {
    #[error("{} already exists and is not empty\n  `init` adds a package to an existing directory", .0.display())]
    DestinationNotEmpty(PathBuf),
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
    let occupied = dir.read_dir().is_ok_and(|mut entries| entries.next().is_some());
    if mode == Mode::Create && (occupied || dir.is_file()) {
        return Err(ScaffoldError::DestinationNotEmpty(dir.to_owned()));
    }
    let mut written = Vec::new();
    for file in files {
        let path = dir.join(&file.path);
        if !path.exists() {
            fsx::write(&path, &file.contents)?;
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
    let mut files = Vec::new();
    collect(dir, "", &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn collect(dir: &Path, prefix: &str, files: &mut Vec<TemplateFile>) -> Result<(), IoError> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in dir.read_dir().map_err(fsx::error("list", dir))? {
        let entry = entry.map_err(fsx::error("list", dir))?;
        let path = entry.path();
        let relative = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if path.is_dir() {
            collect(&path, &format!("{relative}/"), files)?;
        } else {
            files.push(TemplateFile { path: relative, contents: fsx::read_to_string(&path)? });
        }
    }
    Ok(())
}
