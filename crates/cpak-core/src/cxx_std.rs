use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A C++ standard, ordered from oldest to newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum CxxStd {
    Cxx98,
    Cxx11,
    Cxx14,
    Cxx17,
    Cxx20,
    Cxx23,
    Cxx26,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown C++ standard `{0}`; expected one of 98, 11, 14, 17, 20, 23, 26")]
pub struct UnknownStandard(String);

impl CxxStd {
    pub const ALL: [Self; 7] =
        [Self::Cxx98, Self::Cxx11, Self::Cxx14, Self::Cxx17, Self::Cxx20, Self::Cxx23, Self::Cxx26];

    /// The two-digit year, as written in a manifest.
    pub fn year(self) -> &'static str {
        match self {
            Self::Cxx98 => "98",
            Self::Cxx11 => "11",
            Self::Cxx14 => "14",
            Self::Cxx17 => "17",
            Self::Cxx20 => "20",
            Self::Cxx23 => "23",
            Self::Cxx26 => "26",
        }
    }

    /// Values for `-std=`, the final name first. Compilers released before a
    /// standard was finished only know its draft name.
    pub fn flag_names(self) -> &'static [&'static str] {
        match self {
            Self::Cxx98 => &["c++98"],
            Self::Cxx11 => &["c++11", "c++0x"],
            Self::Cxx14 => &["c++14", "c++1y"],
            Self::Cxx17 => &["c++17", "c++1z"],
            Self::Cxx20 => &["c++20", "c++2a"],
            Self::Cxx23 => &["c++23", "c++2b"],
            Self::Cxx26 => &["c++26", "c++2c"],
        }
    }
}

impl FromStr for CxxStd {
    type Err = UnknownStandard;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // C++03 is a bug-fix release of C++98 and compilers treat them as one.
        let year = if text == "03" { "98" } else { text };
        Self::ALL
            .into_iter()
            .find(|standard| standard.year() == year)
            .ok_or_else(|| UnknownStandard(text.to_owned()))
    }
}

impl TryFrom<String> for CxxStd {
    type Error = UnknownStandard;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<CxxStd> for String {
    fn from(standard: CxxStd) -> Self {
        standard.year().to_owned()
    }
}

impl fmt::Display for CxxStd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "C++{}", self.year())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standards_order_by_age_not_by_number() {
        assert!(CxxStd::Cxx98 < CxxStd::Cxx11);
        assert!(CxxStd::Cxx17 < CxxStd::Cxx20);
    }

    #[test]
    fn parses_manifest_spelling() {
        assert_eq!("17".parse(), Ok(CxxStd::Cxx17));
        assert_eq!("03".parse(), Ok(CxxStd::Cxx98));
        assert!("c++17".parse::<CxxStd>().is_err());
    }
}
