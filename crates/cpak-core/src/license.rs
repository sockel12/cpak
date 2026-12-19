//! The licence a package names in its manifest.

use std::fmt;
use std::str::FromStr;

/// What a new package gets unless told otherwise.
pub const DEFAULT: &str = "MIT";

/// An SPDX licence expression such as `MIT` or `MIT OR Apache-2.0`. Its
/// characters are checked, not whether the licences it names exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct License(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "invalid licence `{0}`: expected an SPDX expression such as `MIT`, `MIT OR Apache-2.0` or `LicenseRef-Proprietary`"
)]
pub struct LicenseError(String);

impl License {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for License {
    type Err = LicenseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || " .+-():".contains(c);
        let has_name = text.contains(|c: char| c.is_ascii_alphanumeric());
        if has_name && text.chars().all(allowed) && text.trim() == text {
            Ok(Self(text.to_owned()))
        } else {
            Err(LicenseError(text.to_owned()))
        }
    }
}

impl fmt::Display for License {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spdx_expressions_are_accepted() {
        for text in
            [DEFAULT, "MIT OR Apache-2.0", "(MIT OR Apache-2.0) AND Unicode-3.0", "GPL-2.0+"]
        {
            assert_eq!(text.parse::<License>().unwrap().as_str(), text);
        }
        assert!("LicenseRef-Proprietary".parse::<License>().is_ok());
    }

    #[test]
    fn text_that_would_break_the_manifest_is_refused() {
        for text in ["", " ", " MIT", "MIT\"\nname = \"other", "MIT/Apache", "()"] {
            assert_eq!(text.parse::<License>(), Err(LicenseError(text.to_owned())), "{text:?}");
        }
    }
}
