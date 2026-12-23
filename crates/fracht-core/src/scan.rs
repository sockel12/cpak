//! The one scanner for `${name}` and `${name:arguments}` in the strings of a
//! manifest. It knows the syntax only: `$$` is a `$` of its own, a `$`
//! followed by anything but `{` or `$` is kept, as in `-Wl,-rpath,$ORIGIN`,
//! and a placeholder ends at the first `}`. What a placeholder means, and
//! which ones a place takes, is for the caller to say.

/// What the scanner found, in the order of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    /// Literal text, with each `$$` already a `$`. Never empty.
    Text(String),
    Placeholder(Placeholder<'a>),
}

/// `${raw}`, where `raw` is `name` or `name:arguments`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placeholder<'a> {
    /// Everything between `${` and `}`.
    pub raw: &'a str,
    /// The byte offset of its `$` in the scanned text.
    pub position: usize,
}

impl<'a> Placeholder<'a> {
    /// What `raw` says up to the first `:`.
    pub fn name(&self) -> &'a str {
        self.split().0
    }

    /// What `raw` says after the first `:`, if there is one.
    pub fn arguments(&self) -> Option<&'a str> {
        self.split().1
    }

    fn split(&self) -> (&'a str, Option<&'a str>) {
        match self.raw.split_once(':') {
            Some((name, arguments)) => (name, Some(arguments)),
            None => (self.raw, None),
        }
    }
}

/// A `${` that no `}` follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unterminated {
    /// The byte offset of its `$` in the scanned text.
    pub position: usize,
}

/// The tokens of a text, one by one, so that a caller meets the first fault
/// first. After an error the scanner has nothing more.
#[derive(Clone, Debug)]
pub struct Scanner<'a> {
    text: &'a str,
    rest: &'a str,
    pending: Option<Placeholder<'a>>,
}

pub fn scan(text: &str) -> Scanner<'_> {
    Scanner { text, rest: text, pending: None }
}

impl<'a> Iterator for Scanner<'a> {
    type Item = Result<Token<'a>, Unterminated>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(placeholder) = self.pending.take() {
            return Some(Ok(Token::Placeholder(placeholder)));
        }
        let mut plain = String::new();
        while let Some(at) = self.rest.find('$') {
            plain.push_str(&self.rest[..at]);
            let position = self.text.len() - self.rest.len() + at;
            let after = &self.rest[at + 1..];
            if let Some(after) = after.strip_prefix('$') {
                plain.push('$');
                self.rest = after;
            } else if let Some(inside) = after.strip_prefix('{') {
                let Some(end) = inside.find('}') else {
                    self.rest = "";
                    return Some(Err(Unterminated { position }));
                };
                self.rest = &inside[end + 1..];
                let placeholder = Placeholder { raw: &inside[..end], position };
                if plain.is_empty() {
                    return Some(Ok(Token::Placeholder(placeholder)));
                }
                self.pending = Some(placeholder);
                return Some(Ok(Token::Text(plain)));
            } else {
                plain.push('$');
                self.rest = after;
            }
        }
        plain.push_str(self.rest);
        self.rest = "";
        (!plain.is_empty()).then_some(Ok(Token::Text(plain)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token<'_>> {
        scan(text).map(|token| token.unwrap()).collect()
    }

    fn text(text: &str) -> Token<'static> {
        Token::Text(text.to_owned())
    }

    fn placeholder(raw: &str, position: usize) -> Token<'_> {
        Token::Placeholder(Placeholder { raw, position })
    }

    #[test]
    fn plain_text_is_one_token_and_nothing_is_none() {
        assert_eq!(tokens("-fno-rtti"), [text("-fno-rtti")]);
        assert_eq!(tokens(""), []);
    }

    #[test]
    fn placeholders_split_the_text_with_their_positions() {
        assert_eq!(
            tokens("a${name}-${version}${name}z"),
            [
                text("a"),
                placeholder("name", 1),
                text("-"),
                placeholder("version", 9),
                placeholder("name", 19),
                text("z"),
            ]
        );
        assert_eq!(tokens("${x}"), [placeholder("x", 0)]);
    }

    #[test]
    fn a_placeholder_has_a_name_and_arguments() {
        let found = Placeholder { raw: "pkg-config:Qt6Core:libexecdir", position: 0 };
        assert_eq!(found.name(), "pkg-config");
        assert_eq!(found.arguments(), Some("Qt6Core:libexecdir"));
        let found = Placeholder { raw: "input", position: 0 };
        assert_eq!((found.name(), found.arguments()), ("input", None));
        let found = Placeholder { raw: "output:", position: 0 };
        assert_eq!((found.name(), found.arguments()), ("output", Some("")));
    }

    #[test]
    fn two_dollars_are_one_and_a_lone_dollar_stays() {
        assert_eq!(tokens("$$"), [text("$")]);
        assert_eq!(tokens("COST=$${name}"), [text("COST=${name}")]);
        assert_eq!(tokens("$$$${version}"), [text("$${version}")]);
        assert_eq!(tokens("-Wl,-rpath,$ORIGIN/../lib"), [text("-Wl,-rpath,$ORIGIN/../lib")]);
        assert_eq!(tokens("end$"), [text("end$")]);
        assert_eq!(tokens("$}"), [text("$}")]);
    }

    #[test]
    fn an_escaped_dollar_before_a_placeholder_is_text() {
        assert_eq!(tokens("$$${x}"), [text("$"), placeholder("x", 2)]);
    }

    #[test]
    fn an_empty_name_is_a_placeholder_for_the_caller_to_judge() {
        assert_eq!(tokens("${}"), [placeholder("", 0)]);
        assert_eq!(tokens("${ name }"), [placeholder(" name ", 0)]);
    }

    #[test]
    fn a_placeholder_ends_at_the_first_closing_brace() {
        assert_eq!(tokens("${a${b}c}"), [placeholder("a${b", 0), text("c}")]);
    }

    #[test]
    fn an_unterminated_placeholder_is_an_error_after_the_placeholders_before_it() {
        let mut scanner = scan("V=${version");
        assert_eq!(scanner.next(), Some(Err(Unterminated { position: 2 })));
        assert_eq!(scanner.next(), None);
        assert_eq!(scan("${").next(), Some(Err(Unterminated { position: 0 })));
        let mut scanner = scan("${name}${");
        assert_eq!(scanner.next(), Some(Ok(placeholder("name", 0))));
        assert_eq!(scanner.next(), Some(Err(Unterminated { position: 7 })));
    }
}
