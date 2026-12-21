//! The id of a git commit, as the lockfile records it.

use std::fmt;
use std::str::FromStr;

/// A full commit id: 40 lowercase hex digits for SHA-1 repositories, 64 for SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommitId(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not a commit id of 40 or 64 lowercase hexadecimal digits")]
pub struct InvalidCommit(pub String);

impl CommitId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first `digits` hex digits, as `git log --oneline` shows them.
    pub fn abbreviated(&self, digits: usize) -> &str {
        self.0.get(..digits).unwrap_or(&self.0)
    }
}

impl FromStr for CommitId {
    type Err = InvalidCommit;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let hex = text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if matches!(text.len(), 40 | 64) && hex {
            Ok(Self(text.to_owned()))
        } else {
            Err(InvalidCommit(text.to_owned()))
        }
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_lowercase_ids_are_commits() {
        for valid in ["5f60dc9b83".repeat(4), "ab".repeat(32)] {
            assert_eq!(valid.parse::<CommitId>().unwrap().as_str(), valid);
        }
        for invalid in [
            String::new(),
            "HEAD".to_owned(),
            ":/../../x".to_owned(),
            "5f60dc9".to_owned(),
            "5F60DC9B83".repeat(4),
            "5f60dc9b83".repeat(5),
            format!("-{}", "a".repeat(39)),
            "g".repeat(40),
        ] {
            assert_eq!(invalid.parse::<CommitId>(), Err(InvalidCommit(invalid.clone())));
        }
        let commit: CommitId = "5f60dc9b83".repeat(4).parse().unwrap();
        assert_eq!(commit.abbreviated(7), "5f60dc9");
    }
}
