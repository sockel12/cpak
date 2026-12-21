//! Paths with `*`, which stands for any part of one name, and `**`, which
//! stands for any number of directories.

/// Whether `file` is matched by `pattern`, which is a path or contains `*` and `**`.
pub fn fits(pattern: &str, file: &str) -> bool {
    matches(&parts(pattern), &file.split('/').collect::<Vec<_>>())
}

/// The names of a path or pattern, without `.`, which stands for the directory it is in.
pub fn parts(pattern: &str) -> Vec<&str> {
    pattern.split('/').filter(|part| *part != ".").collect()
}

pub fn matches(pattern: &[&str], path: &[&str]) -> bool {
    wildcard(pattern, path, |part| *part == "**", |part, name| name_matches(part, name))
}

fn name_matches(pattern: &str, name: &str) -> bool {
    // Bytes suffice: `*` is ASCII, and in UTF-8 no character's bytes occur
    // inside another's.
    wildcard(pattern.as_bytes(), name.as_bytes(), |byte| *byte == b'*', |a, b| a == b)
}

/// Whether `pattern` matches all of `items`, where an element that `is_star`
/// stands for any number of items. On a mismatch only the last star takes
/// one item more: whatever an earlier star could take, the last one can take
/// as well. So the time grows with the product of the lengths, not
/// exponentially with the number of stars.
fn wildcard<T>(
    pattern: &[T],
    items: &[T],
    is_star: impl Fn(&T) -> bool,
    fits: impl Fn(&T, &T) -> bool,
) -> bool {
    let (mut at, mut next) = (0, 0);
    let mut last_star = None;
    while let Some(item) = items.get(next) {
        match pattern.get(at) {
            Some(each) if is_star(each) => {
                last_star = Some((at, next));
                at += 1;
            }
            Some(each) if fits(each, item) => {
                at += 1;
                next += 1;
            }
            _ => {
                let Some((star, taken)) = last_star else { return false };
                last_star = Some((star, taken + 1));
                at = star + 1;
                next = taken + 1;
            }
        }
    }
    pattern[at..].iter().all(is_star)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// The definition, trying every split.
    fn name_by_definition(pattern: &str, name: &str) -> bool {
        let Some((before, after)) = pattern.split_once('*') else { return pattern == name };
        let Some(rest) = name.strip_prefix(before) else { return false };
        (0..=rest.len())
            .filter(|&at| rest.is_char_boundary(at))
            .any(|at| name_by_definition(after, &rest[at..]))
    }

    fn by_definition(pattern: &[&str], path: &[&str]) -> bool {
        match (pattern.split_first(), path.split_first()) {
            (None, None) => true,
            (Some((&"**", rest)), _) => {
                by_definition(rest, path)
                    || (!path.is_empty() && by_definition(pattern, &path[1..]))
            }
            (Some((part, rest)), Some((first, names))) => {
                name_by_definition(part, first) && by_definition(rest, names)
            }
            _ => false,
        }
    }

    #[test]
    fn stars_stand_for_part_of_a_name_and_double_stars_for_directories() {
        for (pattern, file, expected) in [
            ("src/a.cc", "src/a.cc", true),
            ("./src/./a.cc", "src/a.cc", true),
            ("src/*.cc", "src/a.cc", true),
            ("src/*.cc", "src/.cc", true),
            ("src/*.cc", "src/os/a.cc", false),
            ("src/*", "src/a.cc", true),
            ("src/**/*.cc", "src/a.cc", true),
            ("src/**/*.cc", "src/os/unix/a.cc", true),
            ("src/**", "src/os/unix/a.cc", true),
            ("**/a.cc", "a.cc", true),
            ("src/**/u*.cc", "src/os/win.cc", false),
            ("src/a*b*c.cc", "src/abxbc.cc", true),
            ("src/a*b*c.cc", "src/acb.cc", false),
            ("src/ä*ü.cc", "src/äöü.cc", true),
            ("src/a.cc", "src/a.cc/b", false),
        ] {
            assert_eq!(fits(pattern, file), expected, "{pattern} {file}");
        }
    }

    #[test]
    fn a_hostile_pattern_is_answered_at_once() {
        let name = format!("{}.c", "a".repeat(10_000));
        assert!(!name_matches(&format!("{}b.c", "*a".repeat(1_000)), &name));
        let path: Vec<&str> = std::iter::repeat_n("a", 10_000).collect();
        let pattern: Vec<&str> = ["**", "a"].repeat(1_000).into_iter().chain(["b"]).collect();
        assert!(!matches(&pattern, &path));
    }

    proptest! {
        #[test]
        fn agrees_with_the_definition(
            pattern in "(\\*\\*|[ab*]{0,4})(/(\\*\\*|[ab*]{0,4})){0,4}",
            path in "[ab]{0,4}(/[ab]{0,4}){0,4}",
        ) {
            let (pattern, path) = (parts(&pattern), path.split('/').collect::<Vec<_>>());
            prop_assert_eq!(matches(&pattern, &path), by_definition(&pattern, &path));
        }
    }
}
