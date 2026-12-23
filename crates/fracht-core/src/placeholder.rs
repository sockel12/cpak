//! `${name}`, `${version}` and `${package-dir}` in the `defines`, `flags`
//! and `link-flags` of a manifest, replaced with facts about the package
//! that declares them.

use std::fmt;

use serde::Deserialize;

use crate::scan::{Token, scan};

/// What the placeholders of one package stand for.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    pub name: &'a str,
    pub version: &'a str,
    /// The absolute path of the directory with the package's manifest.
    pub package_dir: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fact {
    Name,
    Version,
    PackageDir,
}

const FACTS: [(&str, Fact); 3] =
    [("name", Fact::Name), ("version", Fact::Version), ("package-dir", Fact::PackageDir)];
const KNOWN: &str = "the placeholders are `${name}`, `${version}` and `${package-dir}`; \
                     write `$$` for a `$` of its own";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Fact(Fact),
}

/// An entry of a `defines`, `flags` or `link-flags` list, as written. Its
/// placeholders were checked when it was read.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Expandable {
    text: String,
    pieces: Vec<Piece>,
}

impl Expandable {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn expand(&self, facts: &Facts<'_>) -> String {
        let mut expanded = String::new();
        for piece in &self.pieces {
            expanded.push_str(match piece {
                Piece::Text(text) => text,
                Piece::Fact(Fact::Name) => facts.name,
                Piece::Fact(Fact::Version) => facts.version,
                Piece::Fact(Fact::PackageDir) => facts.package_dir,
            });
        }
        expanded
    }
}

impl PartialEq<&str> for Expandable {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl fmt::Display for Expandable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl TryFrom<String> for Expandable {
    type Error = PlaceholderError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let names = FACTS.map(|(name, _)| name);
        let pieces = parts(&text, &names, KNOWN)?
            .into_iter()
            .map(|part| match part {
                Part::Text(text) => Piece::Text(text),
                Part::Placeholder(index) => Piece::Fact(FACTS[index].1),
            })
            .collect();
        Ok(Self { text, pieces })
    }
}

/// A piece of text with placeholders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Text(String),
    /// The placeholder of that index among those known.
    Placeholder(usize),
}

/// A text that has a placeholder which is not allowed, or one left open.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlaceholderError {
    #[error("`${{` without a closing `}}` in {text:?}; {advice}")]
    Unterminated { text: String, advice: &'static str },
    #[error("unknown placeholder `${{{name}}}` in {text:?}; {advice}")]
    Unknown { name: String, text: String, advice: &'static str },
}

/// Splits `text` at its placeholders, each of which must be one of `known`
/// as written between `${` and `}`. `advice` ends the message about a
/// placeholder that is not known.
pub(crate) fn parts(
    text: &str,
    known: &[&str],
    advice: &'static str,
) -> Result<Vec<Part>, PlaceholderError> {
    let mut parts = Vec::new();
    for token in scan(text) {
        let unterminated =
            |_| PlaceholderError::Unterminated { text: text.to_owned(), advice };
        match token.map_err(unterminated)? {
            Token::Text(plain) => parts.push(Part::Text(plain)),
            Token::Placeholder(found) => {
                let Some(index) = known.iter().position(|known| *known == found.raw) else {
                    return Err(PlaceholderError::Unknown {
                        name: found.raw.to_owned(),
                        text: text.to_owned(),
                        advice,
                    });
                };
                parts.push(Part::Placeholder(index));
            }
        }
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACTS: Facts<'static> =
        Facts { name: "app", version: "1.2.3-rc.1", package_dir: "/home/me/my app" };

    fn expanded(text: &str) -> String {
        Expandable::try_from(text.to_owned()).unwrap().expand(&FACTS)
    }

    #[test]
    fn each_placeholder_becomes_its_fact() {
        assert_eq!(expanded("APP_NAME=\"${name}\""), "APP_NAME=\"app\"");
        assert_eq!(expanded("APP_VERSION=\"${version}\""), "APP_VERSION=\"1.2.3-rc.1\"");
        assert_eq!(expanded("-I${package-dir}/third_party"), "-I/home/me/my app/third_party");
        assert_eq!(expanded("${name}-${version}${name}"), "app-1.2.3-rc.1app");
        assert_eq!(expanded("-fno-rtti"), "-fno-rtti");
        assert_eq!(expanded(""), "");
    }

    #[test]
    fn two_dollars_are_one_and_a_lone_dollar_stays() {
        assert_eq!(expanded("$$"), "$");
        assert_eq!(expanded("COST=$${name}"), "COST=${name}");
        assert_eq!(expanded("$$$${version}"), "$${version}");
        assert_eq!(expanded("-Wl,-rpath,$ORIGIN/../lib"), "-Wl,-rpath,$ORIGIN/../lib");
        assert_eq!(expanded("end$"), "end$");
        assert_eq!(expanded("$}"), "$}");
    }

    #[test]
    fn text_is_kept_as_written() {
        let entry = Expandable::try_from("V=${version}".to_owned()).unwrap();
        assert_eq!(entry.as_str(), "V=${version}");
        assert_eq!(entry, "V=${version}");
        assert_eq!(entry.to_string(), "V=${version}");
    }

    #[test]
    fn unknown_and_unterminated_placeholders_are_refused_with_the_known_ones() {
        let known = "the placeholders are `${name}`, `${version}` and `${package-dir}`; \
                     write `$$` for a `$` of its own";
        for (text, problem) in [
            ("V=${VERSION}", "unknown placeholder `${VERSION}` in \"V=${VERSION}\""),
            ("${package_dir}/x", "unknown placeholder `${package_dir}` in \"${package_dir}/x\""),
            ("${}", "unknown placeholder `${}` in \"${}\""),
            ("${ name }", "unknown placeholder `${ name }`"),
            ("V=${version", "`${` without a closing `}` in \"V=${version\""),
            ("${name}${", "`${` without a closing `}`"),
        ] {
            let error = Expandable::try_from(text.to_owned()).unwrap_err().to_string();
            assert!(error.starts_with(problem) && error.ends_with(known), "{error}");
        }
    }
}
