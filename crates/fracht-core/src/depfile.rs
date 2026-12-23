//! Reads dependency files: make rules naming the files a program read, as
//! compilers write them with `-MD` and tools of `[[generate]]` steps with `${depfile}`.

/// Why a dependency file has no rule in it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DepfileError {
    #[error(
        "line {line} is {text:?}, which has no `:` after the targets\n  \
         a dependency file is make rules, such as `target: file file \\`"
    )]
    NoColon { line: usize, text: String },
}

/// Returns the prerequisites of the rule, i.e. the source and all its headers.
/// Text without a rule has none.
pub fn prerequisites(depfile: &str) -> Vec<String> {
    parse(depfile).unwrap_or_default()
}

/// The prerequisites of every rule of a dependency file in the form of make:
/// several targets, `\` before a line end to continue it, `\ ` for a space,
/// `\#` for a `#`, `$$` for a `$`, and lines of `#` comments. A rule without
/// prerequisites, such as the empty rules of `-MP`, adds none. An empty text has no rule.
pub fn parse(depfile: &str) -> Result<Vec<String>, DepfileError> {
    let mut paths = Vec::new();
    for (line, text) in logical_lines(depfile) {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((_, prerequisites)) = split_target(&text) else {
            return Err(DepfileError::NoColon { line, text: trimmed.to_owned() });
        };
        words(prerequisites, &mut paths);
    }
    Ok(paths)
}

/// The lines with their continuations joined, each with the number of its first line.
fn logical_lines(depfile: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut current: Option<(usize, String)> = None;
    for (at, raw) in depfile.split('\n').enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let (number, mut text) = current.take().unwrap_or((at + 1, String::new()));
        match raw.strip_suffix('\\') {
            Some(rest) => {
                text.push_str(rest);
                text.push(' ');
                current = Some((number, text));
            }
            None => {
                text.push_str(raw);
                lines.push((number, text));
            }
        }
    }
    if let Some(unfinished) = current {
        lines.push(unfinished);
    }
    lines
}

fn words(prerequisites: &str, paths: &mut Vec<String>) {
    let mut current = String::new();
    let mut characters = prerequisites.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' if matches!(characters.peek(), Some(' ' | '#')) => {
                current.push(characters.next().unwrap_or(' '))
            }
            '$' if characters.peek() == Some(&'$') => {
                current.push(characters.next().unwrap_or('$'))
            }
            character if character.is_whitespace() => {
                if !current.is_empty() {
                    paths.push(std::mem::take(&mut current));
                }
            }
            character => current.push(character),
        }
    }
    if !current.is_empty() {
        paths.push(current);
    }
}

/// Splits at the colon that ends the targets. A colon followed by a path
/// separator belongs to a Windows drive letter, not to the rule.
fn split_target(rule: &str) -> Option<(&str, &str)> {
    let bytes = rule.as_bytes();
    let colon = (0..bytes.len()).find(|&index| {
        bytes[index] == b':' && !matches!(bytes.get(index + 1), Some(b'/' | b'\\'))
    })?;
    // `::` is a rule of make with another meaning, but the same files.
    let rest = &rule[colon + 1..];
    Some((&rule[..colon], rest.strip_prefix(':').unwrap_or(rest)))
}

#[cfg(test)]
mod tests {
    use super::{DepfileError, parse, prerequisites};

    #[test]
    fn continuation_lines_are_joined() {
        let depfile = "build/a.o: src/a.cpp \\\n  include/a/a.hpp \\\n  /usr/include/stdio.h\n";
        assert_eq!(
            prerequisites(depfile),
            ["src/a.cpp", "include/a/a.hpp", "/usr/include/stdio.h"]
        );
    }

    #[test]
    fn escaped_spaces_and_dollars_are_part_of_the_path() {
        let depfile = "a.o: my\\ dir/a.cpp price$$.h\n";
        assert_eq!(prerequisites(depfile), ["my dir/a.cpp", "price$.h"]);
    }

    #[test]
    fn text_without_a_rule_has_no_prerequisites() {
        assert!(prerequisites("").is_empty());
        assert!(prerequisites("no rule here").is_empty());
    }

    #[test]
    fn several_targets_and_several_rules_give_all_prerequisites() {
        let depfile = "a.pb.h a.pb.cc: a.proto \\\n b.proto\nb.proto:\n\nother: c.proto\n";
        assert_eq!(parse(depfile).unwrap(), ["a.proto", "b.proto", "c.proto"]);
    }

    #[test]
    fn a_hash_is_part_of_a_path_when_escaped_and_comments_are_skipped() {
        let depfile = "# written by a tool\nout: dir/a\\#b.h c#d.h\n";
        assert_eq!(parse(depfile).unwrap(), ["dir/a#b.h", "c#d.h"]);
    }

    #[test]
    fn windows_line_ends_and_paths_do_not_confuse_it() {
        let depfile = "C:\\out\\a.o: C:\\src\\a.cpp \\\r\n  C:/inc/a.h\r\n";
        assert_eq!(parse(depfile).unwrap(), ["C:\\src\\a.cpp", "C:/inc/a.h"]);
    }

    #[test]
    fn an_empty_file_names_nothing() {
        assert_eq!(parse("").unwrap(), Vec::<String>::new());
        assert_eq!(parse("\n\r\n  \n").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_line_without_a_colon_is_an_error_that_names_its_line() {
        let error = parse("a: b\nnot a rule\n").unwrap_err();
        assert_eq!(error, DepfileError::NoColon { line: 2, text: "not a rule".to_owned() });
        assert!(error.to_string().starts_with("line 2 is \"not a rule\""), "{error}");
    }

    #[test]
    fn the_line_of_an_error_counts_continued_lines() {
        let error = parse("a: b \\\n c \\\n d\nbroken\n").unwrap_err();
        assert!(matches!(error, DepfileError::NoColon { line: 4, .. }), "{error:?}");
    }
}
