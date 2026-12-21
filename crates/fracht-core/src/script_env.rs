//! The variables that shell scripts set, such as the activate scripts of a
//! package manager. Their language is the shell's, so a shell sources them
//! and fracht compares the environment it reports before and after.

use std::collections::BTreeMap;

/// The hidden subcommand that prints fracht's environment as [`dump`] writes it.
pub const DUMP_COMMAND: &str = "dump-environment";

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

/// The script for `sh -c`, which gets fracht as `$0` and the scripts as
/// `$1`, `$2`, … It reports the environment, sources the scripts, then
/// reports it again. What the scripts print goes to stderr, where it
/// cannot mix with the reports.
pub fn shell_script(scripts: &[Sourcing]) -> String {
    let mut text = format!("\"$0\" {DUMP_COMMAND}");
    for (index, sourcing) in scripts.iter().enumerate() {
        let position = index + 1;
        text.push_str(&match sourcing {
            Sourcing::AsItIs => format!(" && . \"${{{position}}}\" >&2"),
            Sourcing::ExportingAssignments => {
                format!(" && set -a && . \"${{{position}}}\" >&2 && set +a")
            }
        });
    }
    text.push_str(&format!(" && exec \"$0\" {DUMP_COMMAND}"));
    text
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

/// The two reports of [`shell_script`], or `None` if there are not two.
pub fn parse_reports(output: &[u8]) -> Option<(Vec<Variable>, Vec<Variable>)> {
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
    let reports = (report()?, report()?);
    // What follows the last NUL byte, which must be nothing.
    let rest: Vec<&[u8]> = entries.collect();
    (rest == [&[] as &[u8]]).then_some(reports)
}

/// The variables that are new in `after` or have another value there,
/// sorted by name. Variables that the scripts remove are not among them.
pub fn changes(before: &[Variable], after: &[Variable]) -> Vec<Variable> {
    let before: BTreeMap<&[u8], &[u8]> =
        before.iter().map(|(name, value)| (name.as_slice(), value.as_slice())).collect();
    let mut changed: Vec<Variable> = after
        .iter()
        .filter(|(name, value)| before.get(name.as_slice()) != Some(&value.as_slice()))
        .cloned()
        .collect();
    changed.sort();
    changed.dedup_by(|a, b| a.0 == b.0);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, value: &str) -> Variable {
        (name.as_bytes().to_vec(), value.as_bytes().to_vec())
    }

    #[test]
    fn the_script_reports_sources_and_reports_again() {
        assert_eq!(
            shell_script(&[Sourcing::ExportingAssignments, Sourcing::AsItIs]),
            "\"$0\" dump-environment && set -a && . \"${1}\" >&2 && set +a \
             && . \"${2}\" >&2 && exec \"$0\" dump-environment"
        );
        assert_eq!(shell_script(&[]), "\"$0\" dump-environment && exec \"$0\" dump-environment");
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
        assert_eq!(parse_reports(&output), Some((before, after)));
        assert_eq!(parse_reports(&dump([variable("A", "1")])), None);
        assert_eq!(parse_reports(b"A=1\0"), None);
        assert_eq!(parse_reports(b"no-equals\0\0\0"), None);
        assert_eq!(parse_reports(b"\0\0"), Some((Vec::new(), Vec::new())));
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
}
