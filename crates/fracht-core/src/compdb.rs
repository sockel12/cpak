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
    database_of(&[(plan, "")], None, |_| false)
}

/// The database of several plans, each given with the package it is the
/// plan of, each source once: the command of its own package's plan,
/// else of the first plan that compiles it. Of `previous`, the database
/// written before, the entries for sources that `keep` accepts and none of
/// the plans compiles stay, so that a build of some members of a workspace
/// keeps the others.
pub fn database_of(
    plans: &[(&BuildPlan, &str)],
    previous: Option<&str>,
    keep: impl Fn(&str) -> bool,
) -> Result<String, NotUtf8> {
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    let actions = |own: bool| {
        plans.iter().flat_map(move |(plan, package)| {
            plan.actions.iter().filter(move |action| (action.package == *package) == own)
        })
    };
    for action in actions(true).chain(actions(false)) {
        let Step::Compile { source } = &action.step else { continue };
        let directory = text(&action.command.cwd)?;
        let file = text(source)?;
        if !seen.insert(file.to_owned()) {
            continue;
        }
        let program = text(&action.command.program)?.to_owned();
        let entry = Entry {
            directory,
            file,
            arguments: std::iter::once(program)
                .chain(action.command.args.iter().cloned())
                .collect(),
            output: text(&action.output)?,
        };
        entries.push(serde_json::to_value(entry).unwrap_or_default());
    }
    let previous: Vec<serde_json::Value> =
        previous.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
    for entry in previous {
        let Some(file) = entry.get("file").and_then(serde_json::Value::as_str) else { continue };
        if keep(file) && seen.insert(file.to_owned()) {
            entries.push(entry);
        }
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
            headers: None,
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
    fn entries_of_other_members_are_kept_from_before() {
        let app = compiling(PathBuf::from("/w/app"));
        let before = database(&compiling(PathBuf::from("/w/core"))).unwrap();
        let stale = database(&compiling(PathBuf::from("/w/gone"))).unwrap();
        let both = format!("{}{}", &before[..before.len() - 3], stale.replacen('[', ",", 1));
        let json = database_of(&[(&app, "app")], Some(&both), |file| file.starts_with("/w/core/"))
            .unwrap();
        assert!(json.contains("\"file\": \"/w/app/src/a.cpp\""), "{json}");
        assert!(json.contains("\"file\": \"/w/core/src/a.cpp\""), "{json}");
        assert!(!json.contains("/w/gone/"), "{json}");
        let again = database_of(&[(&app, "app")], Some(&json), |_| true).unwrap();
        assert_eq!(again, json, "a source compiled now is listed once");
        assert_eq!(
            database_of(&[(&app, "app")], Some("not json"), |_| true).unwrap(),
            database(&app).unwrap()
        );
    }

    #[test]
    fn a_source_is_listed_as_its_own_members_plan_compiles_it() {
        let mut core_for_app = compiling(PathBuf::from("/w/core"));
        core_for_app.actions[0].package = "core".to_owned();
        core_for_app.actions[0].output = PathBuf::from("/w/build/dev/core/as-1234/a.o");
        let mut core = compiling(PathBuf::from("/w/core"));
        core.actions[0].package = "core".to_owned();
        core.actions[0].output = PathBuf::from("/w/build/dev/core/a.o");
        let json =
            database_of(&[(&core_for_app, "app"), (&core, "core")], None, |_| false).unwrap();
        assert!(json.contains("\"output\": \"/w/build/dev/core/a.o\""), "{json}");
        assert!(!json.contains("as-1234"), "{json}");
        let alone = database_of(&[(&core_for_app, "app")], None, |_| false).unwrap();
        assert!(alone.contains("as-1234"), "what is built now: {alone}");
    }

    #[test]
    fn utf8_paths_are_listed() {
        let json = database(&compiling(PathBuf::from("/work/app"))).unwrap();
        assert!(json.contains("\"file\": \"/work/app/src/a.cpp\""), "{json}");
    }
}
