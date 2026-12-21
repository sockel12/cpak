//! The words of a `Cflags:` or `Libs:` field, quoted as in a POSIX shell,
//! without expansions: generators write `-L"${libdir}"`.

pub(super) fn split(text: &str) -> Result<Vec<String>, &'static str> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err("a single quote is not closed"),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => word.push(c),
                            Some('\n') => {}
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => return Err("a double quote is not closed"),
                        },
                        Some(c) => word.push(c),
                        None => return Err("a double quote is not closed"),
                    }
                }
            }
            '\\' => {
                let word = word.get_or_insert_with(String::new);
                match chars.next() {
                    Some('\n') | None => {}
                    Some(c) => word.push(c),
                }
            }
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_split_and_unquoted_as_a_shell_would() {
        assert_eq!(
            split(r#"-L"/a b/lib" -lz  -Wl,-rpath,"/x" '-DA="1 2"' -DB=\"q\" C\ D "" "#).unwrap(),
            ["-L/a b/lib", "-lz", "-Wl,-rpath,/x", "-DA=\"1 2\"", "-DB=\"q\"", "C D", ""]
        );
        assert_eq!(split(r#""a\$b\\c\d""#).unwrap(), ["a$b\\c\\d"]);
        assert!(split("   ").unwrap().is_empty());
        assert_eq!(split("-I'x").unwrap_err(), "a single quote is not closed");
        assert_eq!(split("-I\"x").unwrap_err(), "a double quote is not closed");
    }
}
