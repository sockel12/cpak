//! The compilation database (`compile_commands.json`) that clangd and
//! clang-tidy read.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::plan::{BuildPlan, Step};

#[derive(Serialize)]
struct Entry<'a> {
    directory: &'a std::path::Path,
    file: &'a std::path::Path,
    /// The array form: unlike a single command string it needs no shell quoting.
    arguments: Vec<String>,
    output: &'a std::path::Path,
}

/// Each source once: where a plan compiles one twice, for the programs and
/// in another form for the tests, the first command is the one listed.
pub fn compile_commands(plan: &BuildPlan) -> String {
    let mut seen = BTreeSet::new();
    let entries: Vec<Entry<'_>> = plan
        .actions
        .iter()
        .filter_map(|action| {
            let Step::Compile { source } = &action.step else { return None };
            if !seen.insert(source) {
                return None;
            }
            let program = action.command.program.to_string_lossy().into_owned();
            let arguments =
                std::iter::once(program).chain(action.command.args.iter().cloned()).collect();
            Some(Entry {
                directory: &action.command.cwd,
                file: source,
                arguments,
                output: &action.output,
            })
        })
        .collect();
    // Serializing strings and paths cannot fail.
    let mut json = serde_json::to_string_pretty(&entries).unwrap_or_default();
    json.push('\n');
    json
}
