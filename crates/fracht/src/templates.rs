//! Project templates. The built-in one is the `templates` directory of this
//! crate; adding a file there adds it to every new project.

use std::collections::BTreeMap;
use std::path::Path;

use fracht_core::template::TemplateFile;
use fracht_core::{brand, layout};
use fracht_ops::fsx;
use fracht_ops::home::Home;
use fracht_ops::scaffold;
use include_dir::{Dir, DirEntry, include_dir};

static BUILTIN: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/templates");

pub const DEFAULT: &str = "default";
/// Files every package gets.
const BASE_LAYER: &str = "base";
/// Files only a package with an executable gets.
const BIN_LAYER: &str = "bin";

/// A template of the user's with the requested name wins over the built-in one.
pub fn load(
    home: Option<&Home>,
    name: Option<&str>,
    with_executable: bool,
) -> crate::Result<Vec<TemplateFile>> {
    let name = name.unwrap_or(DEFAULT);
    if name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(not_a_name(home, name).into());
    }
    let layers: &[&str] = if with_executable { &[BASE_LAYER, BIN_LAYER] } else { &[BASE_LAYER] };
    let user_dir = home.map(|home| home.templates().join(name)).filter(|dir| dir.is_dir());
    if let Some(dir) = &user_dir {
        check_layout(dir, with_executable)?;
    }

    // A later layer replaces files of an earlier one.
    let mut files = BTreeMap::new();
    for layer in layers {
        let layer_files = match &user_dir {
            Some(dir) => scaffold::read_layer(&dir.join(layer))?,
            None if name == DEFAULT => builtin(layer),
            None => return Err(unknown(home, name).into()),
        };
        files.extend(layer_files.into_iter().map(|file| (file.path.clone(), file)));
    }
    Ok(files.into_values().collect())
}

/// A template on disk must have the layers `load` reads, or it would
/// silently yield a package without files.
fn check_layout(dir: &Path, with_executable: bool) -> crate::Result<()> {
    let missing = if !dir.join(BASE_LAYER).is_dir() {
        format!("has no directory `{BASE_LAYER}/`")
    } else if with_executable && !has_main(&dir.join(BIN_LAYER).join(layout::SOURCE_DIR)) {
        format!(
            "has no `{BIN_LAYER}/src/main.cpp`, which an application needs; `--lib` creates a library"
        )
    } else {
        return Ok(());
    };
    Err(format!(
        "the template in {} {missing}\n  a template is laid out as\n    \
         {BASE_LAYER}/             files every package gets, such as {}\n    \
         {BIN_LAYER}/src/main.cpp  the program of an application\n  \
         `new --eject-template <dir>` writes the built-in template in this layout",
        dir.display(),
        brand::MANIFEST_FILE
    )
    .into())
}

fn has_main(src: &Path) -> bool {
    let entries = src.read_dir().into_iter().flatten().flatten();
    entries.into_iter().any(|entry| entry.file_name().to_string_lossy().starts_with("main."))
}

fn not_a_name(home: Option<&Home>, name: &str) -> String {
    let place = home
        .map(|home| format!(", a directory in {}", home.templates().display()))
        .unwrap_or_default();
    format!(
        "`--template {name}` looks like a path, but `--template` takes the name of a template{place}\n  \
         copy or link the template there and pass its name"
    )
}

fn unknown(home: Option<&Home>, name: &str) -> String {
    let place = home.map(|home| format!(" in {}", home.templates().display())).unwrap_or_default();
    format!(
        "there is no template `{name}`{place}\n  `new --eject-template <dir>` writes the built-in template as a starting point"
    )
}

/// Writes the built-in template to `dir`, in the form `load` reads.
pub fn eject(dir: &Path) -> crate::Result<Vec<String>> {
    let occupied = dir.read_dir().is_ok_and(|mut entries| entries.next().is_some());
    if occupied || (dir.exists() && !dir.is_dir()) {
        let what = if occupied { "is not empty" } else { "is not a directory" };
        return Err(format!(
            "{} {what}\n  `--eject-template` writes into a new or empty directory; name another one",
            dir.display()
        )
        .into());
    }
    let mut files = Vec::new();
    for layer in [BASE_LAYER, BIN_LAYER] {
        for file in builtin(layer) {
            files.push(TemplateFile { path: format!("{layer}/{}", file.path), ..file });
        }
    }
    let written = scaffold::write(dir, &files, scaffold::Mode::Create)?;
    fsx::create_dir_all(dir)?;
    Ok(written)
}

fn builtin(layer: &str) -> Vec<TemplateFile> {
    fn collect(dir: &Dir<'_>, layer: &Path, files: &mut Vec<TemplateFile>) {
        for entry in dir.entries() {
            match entry {
                DirEntry::Dir(dir) => collect(dir, layer, files),
                DirEntry::File(file) => {
                    let path = file.path().strip_prefix(layer).unwrap_or(file.path());
                    let path = path.to_string_lossy().replace('\\', "/");
                    let contents = file.contents().to_vec();
                    files.push(TemplateFile { path, contents });
                }
            }
        }
    }
    let mut files = Vec::new();
    if let Some(dir) = BUILTIN.get_dir(layer) {
        collect(dir, Path::new(layer), &mut files);
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_template_has_the_fixed_layout_and_a_main_only_with_an_executable() {
        let paths = |with_executable| -> Vec<String> {
            load(None, None, with_executable).unwrap().into_iter().map(|file| file.path).collect()
        };
        let library = paths(false);
        for expected in [
            "Fracht.toml",
            "include/{{name}}/{{name}}.hpp",
            "src/{{name}}.cpp",
            "tests/{{name}}_test.cpp",
            ".gitignore",
        ] {
            assert!(
                library.contains(&expected.to_owned()),
                "{expected} is missing from {library:?}"
            );
        }
        assert!(!library.contains(&"src/main.cpp".to_owned()));
        assert!(paths(true).contains(&"src/main.cpp".to_owned()));
    }

    #[test]
    fn unknown_template_is_an_error() {
        let error = load(None, Some("nope"), true).unwrap_err().to_string();
        assert!(error.contains("no template `nope`"), "{error}");
    }
}
