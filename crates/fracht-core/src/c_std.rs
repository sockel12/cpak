use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// An edition of the C standard, ordered from oldest to newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CYear {
    C90,
    C99,
    C11,
    C17,
    C23,
}

impl CYear {
    pub const ALL: [Self; 5] = [Self::C90, Self::C99, Self::C11, Self::C17, Self::C23];

    pub fn year(self) -> &'static str {
        match self {
            Self::C90 => "90",
            Self::C99 => "99",
            Self::C11 => "11",
            Self::C17 => "17",
            Self::C23 => "23",
        }
    }

    /// The names compilers know it by without the dialect, the final name first.
    /// Compilers released before a standard was finished only know its draft name.
    fn flag_years(self) -> &'static [&'static str] {
        match self {
            // GCC before 4.5 knows C90 only as c89.
            Self::C90 => &["89"],
            Self::C99 => &["99", "9x"],
            Self::C11 => &["11", "1x"],
            Self::C17 => &["17"],
            Self::C23 => &["23", "2x"],
        }
    }
}

/// A C standard as a manifest names it: an edition, strict or with GNU extensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CStd {
    pub year: CYear,
    pub gnu: bool,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnknownCStandard {
    #[error("unknown C standard `{given}`; it is written \"{spelling}\"")]
    Misspelled { given: String, spelling: String },
    #[error(
        "unknown C standard `{0}`; expected one of 90, 99, 11, 17, 23, \
         or gnu90, gnu99, gnu11, gnu17, gnu23 for the GNU dialect"
    )]
    Unknown(String),
}

impl CStd {
    pub const fn strict(year: CYear) -> Self {
        Self { year, gnu: false }
    }

    pub const fn gnu(year: CYear) -> Self {
        Self { year, gnu: true }
    }

    /// The value as written in a manifest, such as `11` or `gnu11`.
    pub fn spelling(self) -> String {
        let prefix = if self.gnu { "gnu" } else { "" };
        format!("{prefix}{}", self.year.year())
    }

    /// The names compilers know it by, the final name first.
    pub fn flag_names(self) -> Vec<String> {
        let prefix = if self.gnu { "gnu" } else { "c" };
        self.year.flag_years().iter().map(|year| format!("{prefix}{year}")).collect()
    }
}

/// Spellings that compilers or people use, and the one a manifest uses instead.
const OTHER_SPELLINGS: [(&str, &str); 9] = [
    ("89", "90"),
    ("9x", "99"),
    ("1x", "11"),
    ("18", "17"),
    ("2x", "23"),
    ("iso9899:1990", "90"),
    ("iso9899:1999", "99"),
    ("iso9899:2011", "11"),
    ("iso9899:2018", "17"),
];

impl FromStr for CStd {
    type Err = UnknownCStandard;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (gnu, year) = match text.strip_prefix("gnu") {
            Some(year) => (true, year),
            None => (false, text),
        };
        if let Some(year) = CYear::ALL.into_iter().find(|known| known.year() == year) {
            return Ok(Self { year, gnu });
        }
        let year = if gnu { year } else { year.strip_prefix('c').unwrap_or(year) };
        let spelling =
            CYear::ALL.into_iter().find(|known| known.year() == year).map(CYear::year).or_else(
                || OTHER_SPELLINGS.iter().find(|(other, _)| *other == year).map(|(_, s)| *s),
            );
        match spelling {
            Some(spelling) => Err(UnknownCStandard::Misspelled {
                given: text.to_owned(),
                spelling: format!("{}{spelling}", if gnu { "gnu" } else { "" }),
            }),
            None => Err(UnknownCStandard::Unknown(text.to_owned())),
        }
    }
}

impl TryFrom<String> for CStd {
    type Error = UnknownCStandard;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<CStd> for String {
    fn from(standard: CStd) -> Self {
        standard.spelling()
    }
}

impl fmt::Display for CYear {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "C{}", self.year())
    }
}

impl fmt::Display for CStd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.gnu { write!(f, "GNU {}", self.year) } else { write!(f, "{}", self.year) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_dialects() {
        assert_eq!("99".parse(), Ok(CStd::strict(CYear::C99)));
        assert_eq!("gnu11".parse(), Ok(CStd::gnu(CYear::C11)));
        assert_eq!("23".parse(), Ok(CStd::strict(CYear::C23)));
        for standard in
            CYear::ALL.into_iter().flat_map(|year| [CStd::strict(year), CStd::gnu(year)])
        {
            assert_eq!(standard.spelling().parse(), Ok(standard));
        }
    }

    #[test]
    fn other_spellings_name_the_right_one() {
        let error = |text: &str| text.parse::<CStd>().unwrap_err().to_string();
        for (given, spelling) in [
            ("89", "90"),
            ("c89", "90"),
            ("c99", "99"),
            ("c1x", "11"),
            ("18", "17"),
            ("c18", "17"),
            ("c2x", "23"),
            ("gnu89", "gnu90"),
            ("gnu18", "gnu17"),
            ("gnu2x", "gnu23"),
            ("iso9899:1999", "99"),
        ] {
            assert_eq!(
                error(given),
                format!("unknown C standard `{given}`; it is written \"{spelling}\""),
            );
        }
        assert!(error("17c").starts_with("unknown C standard `17c`; expected one of 90"));
        assert!(error("gnu++17").contains("expected one of"));
        assert!(error("").contains("expected one of"));
    }

    #[test]
    fn flag_names_put_the_final_name_first() {
        assert_eq!(CStd::strict(CYear::C11).flag_names(), ["c11", "c1x"]);
        assert_eq!(CStd::gnu(CYear::C23).flag_names(), ["gnu23", "gnu2x"]);
        assert_eq!(CStd::gnu(CYear::C90).flag_names(), ["gnu89"]);
    }

    #[test]
    fn shown_with_its_dialect() {
        assert_eq!(CStd::strict(CYear::C99).to_string(), "C99");
        assert_eq!(CStd::gnu(CYear::C11).to_string(), "GNU C11");
        assert!(CStd::strict(CYear::C99) < CStd::strict(CYear::C11));
    }
}
