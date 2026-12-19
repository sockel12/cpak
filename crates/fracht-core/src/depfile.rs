//! Reads the dependency files compilers write with `-MD`: a make rule naming
//! every file a translation unit included.

/// Returns the prerequisites of the rule, i.e. the source and all its headers.
pub fn prerequisites(depfile: &str) -> Vec<String> {
    let rule = depfile.replace("\\\r\n", " ").replace("\\\n", " ");
    let Some((_, prerequisites)) = split_target(&rule) else {
        return Vec::new();
    };

    let mut paths = Vec::new();
    let mut current = String::new();
    let mut characters = prerequisites.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            // Make escapes a space as `\ ` and a dollar as `$$`.
            '\\' if characters.peek() == Some(&' ') => {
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
    paths
}

/// Splits at the colon that ends the target. A colon followed by a path
/// separator belongs to a Windows drive letter, not to the rule.
fn split_target(rule: &str) -> Option<(&str, &str)> {
    let bytes = rule.as_bytes();
    let colon = (0..bytes.len()).find(|&index| {
        bytes[index] == b':' && !matches!(bytes.get(index + 1), Some(b'/' | b'\\'))
    })?;
    Some((&rule[..colon], &rule[colon + 1..]))
}

#[cfg(test)]
mod tests {
    use super::prerequisites;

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
}
