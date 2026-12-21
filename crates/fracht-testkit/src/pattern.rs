const WILDCARD: &str = "[..]";

/// True if some line of `text` contains `pattern`, where `[..]` in the
/// pattern stands for any text within the line. A pattern of several lines
/// matches as many lines in a row, each containing its line of the pattern.
pub fn found_in(text: &str, pattern: &str) -> bool {
    let wanted: Vec<&str> = pattern.split('\n').collect();
    let lines: Vec<&str> = text.lines().collect();
    lines.windows(wanted.len()).any(|window| {
        window.iter().zip(&wanted).all(|(line, pattern)| line_contains(line, pattern))
    })
}

fn line_contains(line: &str, pattern: &str) -> bool {
    let mut rest = line;
    for literal in pattern.split(WILDCARD) {
        match rest.find(literal) {
            Some(start) => rest = &rest[start + literal.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::found_in;

    #[test]
    fn literal_pattern_matches_as_substring() {
        assert!(found_in("error: no such file", "no such"));
        assert!(!found_in("error: no such file", "missing"));
    }

    #[test]
    fn wildcard_spans_text_between_literals() {
        assert!(found_in(
            "fmt 11.0.0 requires C++20 but project is C++17",
            "requires C++20[..]C++17"
        ));
        assert!(found_in("ab", "a[..]b"));
    }

    #[test]
    fn literals_must_appear_in_order() {
        assert!(!found_in("C++17 then C++20", "C++20[..]C++17"));
    }

    #[test]
    fn a_pattern_of_several_lines_matches_lines_in_a_row() {
        assert!(found_in("a\nerror: x\n  y z\nb", "error: x\n  y"));
        assert!(!found_in("error: x\nb\n  y", "error: x\n  y"));
    }

    #[test]
    fn wildcard_does_not_cross_lines() {
        assert!(!found_in("first\nsecond", "first[..]second"));
    }
}
