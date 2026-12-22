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

    /// The names compilers know it by, the final name first. Compilers released before a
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

/// A C++ standard as a manifest names it: the level the package needs, and
/// whether its own sources are compiled with GNU extensions. The level of a
/// build is the root's; the dialect is each package's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CxxStandard {
    pub level: CxxStd,
    pub gnu: bool,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnknownCxxStandard {
    #[error("unknown C++ standard `{given}`; it is written \"{spelling}\"")]
    Misspelled { given: String, spelling: String },
    #[error(
        "unknown C++ standard `{0}`; expected one of 98, 11, 14, 17, 20, 23, 26, \
         or gnu98, gnu11, gnu14, gnu17, gnu20, gnu23, gnu26 for the GNU dialect"
    )]
    Unknown(String),
}

/// Draft names, and the year a manifest uses for each.
const DRAFT_YEARS: [(&str, &str); 6] =
    [("0x", "11"), ("1y", "14"), ("1z", "17"), ("2a", "20"), ("2b", "23"), ("2c", "26")];

impl CxxStandard {
    pub const fn strict(level: CxxStd) -> Self {
        Self { level, gnu: false }
    }

    /// The value as written in a manifest, such as `17` or `gnu17`.
    pub fn spelling(self) -> String {
        let prefix = if self.gnu { "gnu" } else { "" };
        format!("{prefix}{}", self.level.year())
    }

    /// The names compilers know it by, the final name first.
    pub fn flag_names(self) -> Vec<String> {
        let names = self.level.flag_names().iter();
        let gnu = |name: &&str| name.replacen("c++", "gnu++", 1);
        if self.gnu { names.map(gnu).collect() } else { names.map(|n| (*n).to_owned()).collect() }
    }
}

impl From<CxxStd> for CxxStandard {
    fn from(level: CxxStd) -> Self {
        Self::strict(level)
    }
}

impl FromStr for CxxStandard {
    type Err = UnknownCxxStandard;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (gnu, year) = match text.strip_prefix("gnu") {
            Some(year) => (true, year),
            None => (false, text),
        };
        if let Ok(level) = year.parse::<CxxStd>() {
            return Ok(Self { level, gnu });
        }
        let year = year.strip_prefix("++").unwrap_or(year);
        let year = if gnu { year } else { year.strip_prefix("c++").unwrap_or(year) };
        let year = DRAFT_YEARS.iter().find(|(draft, _)| *draft == year).map_or(year, |(_, y)| *y);
        match year.parse::<CxxStd>() {
            Ok(level) => Err(UnknownCxxStandard::Misspelled {
                given: text.to_owned(),
                spelling: Self { level, gnu }.spelling(),
            }),
            Err(_) => Err(UnknownCxxStandard::Unknown(text.to_owned())),
        }
    }
}

impl TryFrom<String> for CxxStandard {
    type Error = UnknownCxxStandard;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<CxxStandard> for String {
    fn from(standard: CxxStandard) -> Self {
        standard.spelling()
    }
}

impl fmt::Display for CxxStandard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.gnu { write!(f, "GNU {}", self.level) } else { write!(f, "{}", self.level) }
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
    fn manifest_names_the_level_and_the_dialect() {
        let parsed = |text: &str| text.parse::<CxxStandard>();
        assert_eq!(parsed("17"), Ok(CxxStandard::strict(CxxStd::Cxx17)));
        assert_eq!(parsed("gnu17"), Ok(CxxStandard { level: CxxStd::Cxx17, gnu: true }));
        assert_eq!(parsed("03"), Ok(CxxStandard::strict(CxxStd::Cxx98)));
        assert_eq!(parsed("gnu03").map(CxxStandard::spelling).as_deref(), Ok("gnu98"));
        for (given, spelling) in [
            ("gnu++17", "gnu17"),
            ("c++17", "17"),
            ("c++0x", "11"),
            ("gnu++1z", "gnu17"),
            ("gnu2a", "gnu20"),
        ] {
            assert_eq!(
                parsed(given).unwrap_err().to_string(),
                format!("unknown C++ standard `{given}`; it is written \"{spelling}\""),
            );
        }
        assert!(parsed("18").unwrap_err().to_string().contains("expected one of 98"));
        assert!(parsed("gnu").unwrap_err().to_string().contains("expected one of 98"));
    }

    #[test]
    fn gnu_dialect_has_the_gnu_flags_and_its_own_name() {
        let gnu11 = CxxStandard { level: CxxStd::Cxx11, gnu: true };
        assert_eq!(gnu11.flag_names(), ["gnu++11", "gnu++0x"]);
        assert_eq!(CxxStandard::strict(CxxStd::Cxx11).flag_names(), ["c++11", "c++0x"]);
        assert_eq!(gnu11.to_string(), "GNU C++11");
        assert_eq!(CxxStandard::strict(CxxStd::Cxx11).to_string(), "C++11");
    }

    #[test]
    fn parses_manifest_spelling() {
        assert_eq!("17".parse(), Ok(CxxStd::Cxx17));
        assert_eq!("03".parse(), Ok(CxxStd::Cxx98));
        assert!("c++17".parse::<CxxStd>().is_err());
    }
}
