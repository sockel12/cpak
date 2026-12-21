//! The compilation database (`compile_commands.json`) that clangd and
//! clang-tidy read.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use crate::metadata::NotUtf8;
use crate::plan::{BuildPlan, Step};

#[derive(Serialize)]
struct Entry<'a> {
    directory: &'a str,
    file: &'a str,
    /// The array form: unlike a single command string it needs no shell quoting.
    arguments: Vec<String>,
    output: &'a str,
}

fn text(path: &Path) -> Result<&str, NotUtf8> {
    path.to_str().ok_or_else(|| NotUtf8(path.to_path_buf()))
}

/// Each source once: where a plan compiles one twice, for the programs and
/// in another form for the tests, the first command is the one listed.
pub fn database(plan: &BuildPlan) -> Result<String, NotUtf8> {
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for action in &plan.actions {
        let Step::Compile { source } = &action.step else { continue };
        if !seen.insert(source) {
            continue;
        }
        let program = text(&action.command.program)?.to_owned();
        entries.push(Entry {
            directory: text(&action.command.cwd)?,
            file: text(source)?,
            arguments: std::iter::once(program)
                .chain(action.command.args.iter().cloned())
                .collect(),
            output: text(&action.output)?,
        });
    }
    // Strings are all that is left, and serializing them cannot fail.
    let mut json = serde_json::to_string_pretty(&entries).unwrap_or_default();
    json.push('\n');
    Ok(json)
}

#[cfg(test)]
pub(crate) fn compile_commands(plan: &BuildPlan) -> String {
    database(plan).unwrap_or_default()
}

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;

    use super::*;
    use crate::plan::{Action, CommandSpec};

    fn compiling(directory: PathBuf) -> BuildPlan {
        let action = Action {
            step: Step::Compile { source: directory.join("src/a.cpp") },
            package: "app".to_owned(),
            subject: "a.cpp".to_owned(),
            command: CommandSpec {
                program: PathBuf::from("/usr/bin/g++"),
                args: vec!["-c".to_owned()],
                cwd: directory.clone(),
            },
            inputs: Vec::new(),
            output: directory.join("a.o"),
            depfile: None,
            fingerprint: directory.join("a.fp"),
            needs: Vec::new(),
            after: Vec::new(),
        };
        BuildPlan { actions: vec![action], ..BuildPlan::default() }
    }

    #[test]
    fn a_path_that_is_not_utf8_is_refused_by_name() {
        let bad = PathBuf::from(OsString::from_vec(b"/work/caf\xe9".to_vec()));
        let error = database(&compiling(bad.clone())).unwrap_err();
        assert_eq!(error, NotUtf8(bad));
        assert!(error.to_string().contains("is not valid UTF-8"), "{error}");
    }

    #[test]
    fn utf8_paths_are_listed() {
        let json = database(&compiling(PathBuf::from("/work/app"))).unwrap();
        assert!(json.contains("\"file\": \"/work/app/src/a.cpp\""), "{json}");
    }
}
