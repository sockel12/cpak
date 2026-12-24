use std::fmt;
use std::str::FromStr;

use serde::Deserialize;

use super::{ModuleName, ModuleNameError, check_name};

/// An entry of `pkg-config` under `[exports]`: a module name, or a name with `*`
/// for any run of characters, none included. `*` is the only wildcard.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub enum ModulePattern {
    Exact(ModuleName),
    /// Holds at least one `*`.
    Wildcard(String),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}\n  `*` is the only wildcard: it stands for any run of characters, such as `absl_*`")]
pub struct ModulePatternError(#[from] ModuleNameError);

impl ModulePattern {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Exact(name) => name.as_str(),
            Self::Wildcard(pattern) => pattern,
        }
    }

    pub fn matches(&self, name: &ModuleName) -> bool {
        match self {
            Self::Exact(exact) => exact == name,
            Self::Wildcard(pattern) => wildcard_matches(pattern, name.as_str()),
        }
    }
}

fn wildcard_matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let mut parts: Vec<&str> = parts.collect();
    let last = parts.pop().unwrap_or_default();
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

impl FromStr for ModulePattern {
    type Err = ModulePatternError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.contains('*') {
            check_name(text)?;
            Ok(Self::Wildcard(text.to_owned()))
        } else {
            Ok(Self::Exact(text.parse().map_err(ModulePatternError)?))
        }
    }
}

impl TryFrom<String> for ModulePattern {
    type Error = ModulePatternError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl fmt::Display for ModulePattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(text: &str) -> ModulePattern {
        text.parse().unwrap()
    }

    fn module(name: &str) -> ModuleName {
        name.parse().unwrap()
    }

    #[test]
    fn a_name_without_a_star_is_exact() {
        assert_eq!(pattern("zlib"), ModulePattern::Exact(module("zlib")));
        assert!(pattern("zlib").matches(&module("zlib")));
        assert!(!pattern("zlib").matches(&module("zlib2")));
        assert!(!pattern("zlib").matches(&module("xzlib")));
        assert_eq!(pattern("zlib").as_str(), "zlib");
    }

    #[test]
    fn a_star_stands_for_any_run_of_characters_none_included() {
        let cases: &[(&str, &str, bool)] = &[
            ("*", "anything", true),
            ("*", "a", true),
            ("absl_*", "absl_", true),
            ("absl_*", "absl_hash", true),
            ("absl_*", "abs", false),
            ("absl_*", "xabsl_hash", false),
            ("*_hash", "absl_hash", true),
            ("*_hash", "_hash", true),
            ("*_hash", "absl_hash_x", false),
            ("a*c", "ac", true),
            ("a*c", "abbc", true),
            ("a*c", "abcb", false),
            ("a*b*c", "abc", true),
            ("a*b*c", "aXbYbZc", true),
            ("a*b*c", "acb", false),
            ("a*b*c", "ab", false),
            ("**", "x", true),
            ("a**c", "ac", true),
            ("a**c", "abc", true),
            ("*a*", "banana", true),
            ("*a*", "xyz", false),
            ("ab*ba", "aba", false),
            ("ab*ba", "abba", true),
            ("gtk+-*.0", "gtk+-3.0", true),
            ("gtk+-*.0", "gtk+-3x0", false),
            ("*+*", "gtk+-3.0", true),
            ("lib*-2.0", "libfoo-bar-2.0", true),
            ("*.0", "gtk+-3.0", true),
        ];
        for &(text, name, expected) in cases {
            assert_eq!(pattern(text).matches(&module(name)), expected, "{text} against {name}");
        }
    }

    #[test]
    fn only_the_star_is_a_wildcard() {
        assert_eq!(pattern("a?c"), ModulePattern::Exact(module("a?c")));
        assert!(!pattern("a?c").matches(&module("abc")));
        assert!(pattern("a[b]*").matches(&module("a[b]c")));
        assert!(!pattern("a[b]*").matches(&module("ab")));
    }

    #[test]
    fn what_a_module_name_refuses_a_pattern_refuses_and_says_which_wildcard_there_is() {
        for (text, problem) in [
            ("", "is empty"),
            ("a *", "contains whitespace"),
            ("-l*", "starts with `-`"),
            ("lib/*", "contains a path separator"),
            ("z*>=1", "reads as list or comparison"),
            ("absl_*.pc", "so write `absl_*`"),
            ("zlib.pc", "so write `zlib`"),
        ] {
            let error = text.parse::<ModulePattern>().unwrap_err().to_string();
            assert!(error.contains(problem), "{text}: {error}");
            assert!(error.contains("`*` is the only wildcard"), "{text}: {error}");
        }
    }
}
