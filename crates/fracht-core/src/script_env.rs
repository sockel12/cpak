//! The variables that shell scripts set, such as the activate scripts of a
//! package manager. Their language is the shell's, so a shell sources them
//! and fracht compares the environment it reports before and after.

use std::collections::{BTreeMap, BTreeSet};

/// The hidden subcommand that prints fracht's environment as [`dump`] writes it.
pub const DUMP_COMMAND: &str = "dump-environment";

/// The `PATH` of the known environment in which scripts are sourced to
/// learn which variables they set: where every system has the commands
/// that such scripts call, such as `printenv`.
pub const KNOWN_PATH: &str = "/usr/bin:/bin";

/// How a script is sourced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sourcing {
    /// It exports what it sets.
    AsItIs,
    /// It only assigns, as a file of `NAME=value` lines does.
    ExportingAssignments,
}

/// A variable's name and value, as the system holds them.
pub type Variable = (Vec<u8>, Vec<u8>);

/// The script for `sh -c`, which gets fracht as `$0` and the scripts of
/// all `stages`, in order, as `$1`, `$2`, … It sources them twice, each
/// time in a subshell of its own: first in a known environment, without
/// the variables that `own` names and with `PATH` set to [`KNOWN_PATH`],
/// then in fracht's own environment. Each time it reports the environment
/// before the first stage and after each stage, [`report_count`] reports in
/// all. What the scripts print goes to stderr, where it cannot mix with
/// the reports.
pub fn shell_script(stages: &[Vec<Sourcing>], own: &[String]) -> String {
    let mut position = 0;
    let mut sourcing = format!("\"$0\" {DUMP_COMMAND}");
    for stage in stages {
        for script in stage {
            position += 1;
            sourcing.push_str(&match script {
                Sourcing::AsItIs => format!(" && . \"${{{position}}}\" >&2"),
                Sourcing::ExportingAssignments => {
                    format!(" && set -a && . \"${{{position}}}\" >&2 && set +a")
                }
            });
        }
        sourcing.push_str(&format!(" && \"$0\" {DUMP_COMMAND}"));
    }
    let names: Vec<&str> =
        own.iter().map(String::as_str).filter(|name| is_shell_name(name)).collect();
    // `command` keeps a variable that the shell does not let go, such as one
    // it made read-only, from ending the shell.
    let unset = if names.is_empty() {
        String::new()
    } else {
        format!(
            "for fracht_name in {}; do command unset \"$fracht_name\" 2>/dev/null; done; \
             command unset fracht_name; ",
            names.join(" ")
        )
    };
    format!("( {unset}PATH={KNOWN_PATH}; export PATH; {sourcing} ) && ( {sourcing} )")
}

/// How many reports [`shell_script`] writes for `stages` stages.
pub fn report_count(stages: usize) -> usize {
    2 * (stages + 1)
}

/// A name that a shell can assign and unset.
fn is_shell_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Every variable as `name=value` and a NUL byte, which neither can hold,
/// and one more NUL byte at the end.
pub fn dump(variables: impl IntoIterator<Item = Variable>) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in variables {
        out.extend(name);
        out.push(b'=');
        out.extend(value);
        out.push(0);
    }
    out.push(0);
    out
}

/// The `count` reports of [`shell_script`], or `None` if there are not as many.
pub fn parse_reports(output: &[u8], count: usize) -> Option<Vec<Vec<Variable>>> {
    let mut entries = output.split(|byte| *byte == 0);
    let mut report = || {
        let mut variables = Vec::new();
        loop {
            let entry = entries.next()?;
            if entry.is_empty() {
                return Some(variables);
            }
            let equals = entry.iter().position(|byte| *byte == b'=')?;
            variables.push((entry[..equals].to_vec(), entry[equals + 1..].to_vec()));
        }
    };
    let reports = (0..count).map(|_| report()).collect::<Option<Vec<_>>>()?;
    // What follows the last NUL byte, which must be nothing.
    let rest: Vec<&[u8]> = entries.collect();
    (rest == [&[] as &[u8]]).then_some(reports)
}

/// What sourcing scripts makes of fracht's environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// The variables the scripts set, sorted by name, with the values they
    /// have once the scripts are sourced in fracht's own environment.
    pub variables: Vec<Variable>,
    /// What the scripts set in the known environment, sorted by name: the
    /// same whatever fracht's own environment holds.
    pub known: Vec<Variable>,
}

/// Which variables the scripts set is learnt in the known environment,
/// from `known` before and after sourcing, so that it does not depend on
/// what fracht's own environment already holds, such as the variables of
/// scripts a user sourced before starting fracht. The values are those of
/// fracht's own environment, `own` before and after, so that a search path
/// keeps the directories it had there behind those of the scripts. A
/// variable that the scripts change only in fracht's own environment is
/// among them as well. A list that the scripts put their own entries in
/// front of does not repeat them behind, where a shell that sourced the
/// scripts before has them already.
pub fn applied(known: (&[Variable], &[Variable]), own: (&[Variable], &[Variable])) -> Applied {
    let learnt = changes(known.0, known.1);
    let changed = changes(own.0, own.1);
    let before: BTreeSet<&[u8]> = own.0.iter().map(|(name, _)| name.as_slice()).collect();
    let after: BTreeMap<&[u8], &[u8]> =
        own.1.iter().map(|(name, value)| (name.as_slice(), value.as_slice())).collect();
    let names: BTreeSet<&[u8]> =
        learnt.iter().chain(&changed).map(|(name, _)| name.as_slice()).collect();
    let own_entries: BTreeMap<&[u8], &[u8]> =
        learnt.iter().map(|(name, value)| (name.as_slice(), value.as_slice())).collect();
    let variables = names
        .into_iter()
        .filter_map(|name| {
            let mut value = cleaned(name, after.get(name)?);
            if let Some(own) = own_entries.get(name) {
                value = without_repeats_behind(own, value);
            }
            let unset_and_empty =
                value.is_empty() && is_search_path(name) && !before.contains(name);
            (!unset_and_empty).then(|| (name.to_vec(), value))
        })
        .collect();
    Applied { variables, known: learnt }
}

/// `value` without the entries of `own` in what follows `own` and a `:`,
/// if `value` starts so: the entries the scripts put in front of a list
/// that held them already. Empty entries stay.
fn without_repeats_behind(own: &[u8], value: Vec<u8>) -> Vec<u8> {
    let rest = value.strip_prefix(own).and_then(|rest| rest.strip_prefix(b":"));
    let Some(rest) = rest.filter(|_| !own.is_empty()) else {
        return value;
    };
    let mine: Vec<&[u8]> = own.split(|byte| *byte == b':').collect();
    let kept: Vec<&[u8]> = rest
        .split(|byte| *byte == b':')
        .filter(|entry| entry.is_empty() || !mine.contains(entry))
        .collect();
    let mut result = own.to_vec();
    if !kept.is_empty() {
        result.push(b':');
        result.extend(kept.join(&b':'));
    }
    result
}

/// Lists of directories in which an empty entry means the current
/// directory to the shell, `execvp` or the dynamic loader.
pub const SEARCH_PATHS: [&str; 5] = [
    "DYLD_FALLBACK_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "DYLD_LIBRARY_PATH",
    "LD_LIBRARY_PATH",
    "PATH",
];

/// The variables that are new in `after` or have another value there,
/// sorted by name. Variables that the scripts remove are not among them.
/// The search paths in [`SEARCH_PATHS`] lose their empty and repeated
/// entries; one that is left empty and was not set before is not among them.
pub fn changes(before: &[Variable], after: &[Variable]) -> Vec<Variable> {
    let before: BTreeMap<&[u8], &[u8]> =
        before.iter().map(|(name, value)| (name.as_slice(), value.as_slice())).collect();
    let mut changed: Vec<Variable> = after
        .iter()
        .map(|(name, value)| (name.clone(), cleaned(name, value)))
        .filter(|(name, value)| match before.get(name.as_slice()) {
            Some(old) => old != &value.as_slice(),
            None => !(value.is_empty() && is_search_path(name)),
        })
        .collect();
    changed.sort();
    changed.dedup_by(|a, b| a.0 == b.0);
    changed
}

fn is_search_path(name: &[u8]) -> bool {
    SEARCH_PATHS.iter().any(|path| path.as_bytes() == name)
}

/// `value` without empty entries, and without entries that an earlier one
/// repeats, if `name` is one of [`SEARCH_PATHS`]: a directory is searched
/// where it first comes, so a repeated one changes nothing.
fn cleaned(name: &[u8], value: &[u8]) -> Vec<u8> {
    if !is_search_path(name) {
        return value.to_vec();
    }
    let mut entries: Vec<&[u8]> = Vec::new();
    for entry in value.split(|byte| *byte == b':').filter(|entry| !entry.is_empty()) {
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    entries.join(&b':')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, value: &str) -> Variable {
        (name.as_bytes().to_vec(), value.as_bytes().to_vec())
    }

    #[test]
    fn the_script_sources_in_the_known_environment_then_in_fracht_s_own() {
        let stages =
            [vec![Sourcing::ExportingAssignments, Sourcing::AsItIs], vec![Sourcing::AsItIs]];
        let own = ["HOME".to_owned(), "PATH".to_owned(), "BASH_FUNC_x%%".to_owned()];
        let sourcing = "\"$0\" dump-environment && set -a && . \"${1}\" >&2 && set +a \
                        && . \"${2}\" >&2 && \"$0\" dump-environment && . \"${3}\" >&2 \
                        && \"$0\" dump-environment";
        assert_eq!(
            shell_script(&stages, &own),
            format!(
                "( for fracht_name in HOME PATH; do command unset \"$fracht_name\" 2>/dev/null; \
                 done; command unset fracht_name; PATH=/usr/bin:/bin; export PATH; {sourcing} ) \
                 && ( {sourcing} )"
            )
        );
        assert_eq!(
            shell_script(&[], &[]),
            "( PATH=/usr/bin:/bin; export PATH; \"$0\" dump-environment ) \
             && ( \"$0\" dump-environment )"
        );
        assert_eq!(report_count(stages.len()), 6);
    }

    #[test]
    fn reports_read_back_with_any_bytes_but_nul() {
        let before = vec![variable("A", "1"), variable("PATH", "/bin:/usr/bin")];
        let after = vec![
            variable("A", "1"),
            variable("EMPTY", ""),
            variable("LINES", "a\nb=c"),
            (b"RAW".to_vec(), vec![0xff, b' ']),
        ];
        let mut output = dump(before.clone());
        output.extend(dump(after.clone()));
        assert_eq!(parse_reports(&output, 2), Some(vec![before.clone(), after]));
        assert_eq!(parse_reports(&output, 3), None);
        assert_eq!(parse_reports(&dump([variable("A", "1")]), 2), None);
        assert_eq!(parse_reports(b"A=1\0", 2), None);
        assert_eq!(parse_reports(b"no-equals\0\0\0", 2), None);
        assert_eq!(parse_reports(b"\0\0", 2), Some(vec![Vec::new(), Vec::new()]));
        assert_eq!(parse_reports(&dump(before.clone()), 1), Some(vec![before]));
    }

    #[test]
    fn changes_are_what_is_new_or_different() {
        let before = [variable("PATH", "/bin"), variable("HOME", "/h"), variable("GONE", "x")];
        let after = [
            variable("PATH", "/conan/bin:/bin"),
            variable("HOME", "/h"),
            variable("QT_PLUGIN_PATH", "/qt/plugins"),
            variable("LD_LIBRARY_PATH", "/conan/lib"),
        ];
        assert_eq!(
            changes(&before, &after),
            [
                variable("LD_LIBRARY_PATH", "/conan/lib"),
                variable("PATH", "/conan/bin:/bin"),
                variable("QT_PLUGIN_PATH", "/qt/plugins"),
            ]
        );
        assert!(changes(&after, &after).is_empty());
    }

    #[test]
    fn search_paths_lose_their_empty_and_repeated_entries() {
        assert_eq!(cleaned(b"PATH", b":/a::/b:"), b"/a:/b");
        assert_eq!(cleaned(b"LD_LIBRARY_PATH", b"/lib:"), b"/lib");
        assert_eq!(cleaned(b"DYLD_FRAMEWORK_PATH", b"::"), b"");
        assert_eq!(cleaned(b"OUR_PATH", b"/a::/a"), b"/a::/a");
        assert_eq!(cleaned(b"PATH", b"/a/b"), b"/a/b");
        assert_eq!(cleaned(b"PATH", b"/c/bin:/c/bin:/usr/bin:/c/bin"), b"/c/bin:/usr/bin");
    }

    #[test]
    fn changes_drop_empty_entries_of_search_paths() {
        let before = [
            variable("PATH", "/bin"),
            variable("DYLD_LIBRARY_PATH", "/old"),
            variable("DYLD_FRAMEWORK_PATH", ""),
        ];
        let after = [
            variable("PATH", "/bin:"),
            variable("LD_LIBRARY_PATH", "/conan/lib:"),
            variable("DYLD_LIBRARY_PATH", ":"),
            variable("DYLD_FALLBACK_LIBRARY_PATH", ":"),
            variable("DYLD_FRAMEWORK_PATH", ":"),
            variable("OUR_PATH", "/x:"),
            variable("OUR_EMPTY", ""),
        ];
        assert_eq!(
            changes(&before, &after),
            [
                variable("DYLD_LIBRARY_PATH", ""),
                variable("LD_LIBRARY_PATH", "/conan/lib"),
                variable("OUR_EMPTY", ""),
                variable("OUR_PATH", "/x:"),
            ]
        );
    }

    /// The scripts as a run script of Conan writes them: one variable set,
    /// directories put in front of two others.
    fn sourced(environment: &[Variable]) -> Vec<Variable> {
        let mut after: BTreeMap<Vec<u8>, Vec<u8>> = environment.iter().cloned().collect();
        let mut prepend = |name: &str, dir: &str| {
            let old = after.get(name.as_bytes()).cloned().unwrap_or_default();
            let mut value = dir.as_bytes().to_vec();
            if !old.is_empty() {
                value.push(b':');
                value.extend(old);
            }
            after.insert(name.as_bytes().to_vec(), value);
        };
        prepend("PATH", "/c/bin");
        prepend("LD_LIBRARY_PATH", "/c/lib");
        after.insert(b"OUR_MODULE_PATH".to_vec(), b"/c/modules".to_vec());
        after.into_iter().collect()
    }

    #[test]
    fn which_variables_the_scripts_set_does_not_depend_on_what_the_shell_has() {
        let known_before = vec![variable("PATH", KNOWN_PATH)];
        let known = (known_before.as_slice(), sourced(&known_before));
        let shell = vec![variable("PATH", "/usr/bin"), variable("HOME", "/h")];
        let fresh = applied((known.0, &known.1), (&shell, &sourced(&shell)));
        assert_eq!(
            fresh.variables,
            [
                variable("LD_LIBRARY_PATH", "/c/lib"),
                variable("OUR_MODULE_PATH", "/c/modules"),
                variable("PATH", "/c/bin:/usr/bin"),
            ]
        );
        assert_eq!(
            fresh.known,
            [
                variable("LD_LIBRARY_PATH", "/c/lib"),
                variable("OUR_MODULE_PATH", "/c/modules"),
                variable("PATH", "/c/bin:/usr/bin:/bin"),
            ]
        );

        let already = sourced(&shell);
        let again = applied((known.0, &known.1), (&already, &sourced(&already)));
        assert_eq!(again, fresh, "the scripts were sourced in the shell before");
    }

    #[test]
    fn a_list_does_not_repeat_the_scripts_entries_behind_them() {
        let own = |value: &str| without_repeats_behind(b"/c/a:/c/b", value.as_bytes().to_vec());
        assert_eq!(own("/c/a:/c/b"), b"/c/a:/c/b");
        assert_eq!(own("/c/a:/c/b:/c/a:/c/b"), b"/c/a:/c/b");
        assert_eq!(own("/c/a:/c/b:/mine:/c/a"), b"/c/a:/c/b:/mine");
        assert_eq!(own("/c/a:/c/b:"), b"/c/a:/c/b:", "an empty entry of the shell's stays");
        assert_eq!(own("/c/a:/c/b::/x"), b"/c/a:/c/b::/x");
        assert_eq!(own("/mine:/c/a:/c/b"), b"/mine:/c/a:/c/b", "not in front: left alone");
        assert_eq!(own("/c/a:/c/bc"), b"/c/a:/c/bc");
        assert_eq!(without_repeats_behind(b"", b":x".to_vec()), b":x");

        let known_before = vec![variable("PATH", KNOWN_PATH)];
        let font = |old: Option<&str>| {
            let mut environment = vec![variable("PATH", "/usr/bin")];
            let mut after = environment.clone();
            let value = old.map_or("/c/fonts".to_owned(), |old| format!("/c/fonts:{old}"));
            after.push(variable("FONTCONFIG_PATH", &value));
            if let Some(old) = old {
                environment.push(variable("FONTCONFIG_PATH", old));
            }
            let known_after = [known_before.clone(), vec![variable("FONTCONFIG_PATH", "/c/fonts")]];
            applied((&known_before, &known_after.concat()), (&environment, &after)).variables
        };
        assert_eq!(font(None), font(Some("/c/fonts")), "sourced in the shell before");
        assert_eq!(font(Some("/mine")), [variable("FONTCONFIG_PATH", "/c/fonts:/mine")]);
    }

    #[test]
    fn the_values_are_those_of_fracht_s_own_environment() {
        let known_before = vec![variable("PATH", KNOWN_PATH)];
        let known = (known_before.as_slice(), sourced(&known_before));
        let shell = vec![
            variable("PATH", "/usr/bin"),
            variable("LD_LIBRARY_PATH", "/mine"),
            variable("OUR_MODULE_PATH", "/from/shell"),
        ];
        let result = applied((known.0, &known.1), (&shell, &sourced(&shell)));
        assert_eq!(
            result.variables,
            [
                variable("LD_LIBRARY_PATH", "/c/lib:/mine"),
                variable("OUR_MODULE_PATH", "/c/modules"),
                variable("PATH", "/c/bin:/usr/bin"),
            ]
        );

        let only_here = [variable("X", "1")];
        let result =
            applied((known.0, known.0), (&shell, &[shell.clone(), only_here.to_vec()].concat()));
        assert_eq!(result.variables, only_here, "a change that only fracht's environment shows");
        assert!(result.known.is_empty());

        let emptied = [variable("DYLD_LIBRARY_PATH", ":")];
        let result = applied((known.0, &emptied), (&[], &emptied));
        assert!(result.variables.is_empty(), "an empty search path that was not set");
    }
}
