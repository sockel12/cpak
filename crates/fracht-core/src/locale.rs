//! The environment under which compilers and clang-tidy speak English,
//! whatever language the user chose, so that fracht can read and keep what
//! they print.
//!
//! GNU gettext takes the language of messages from `LC_ALL`, else
//! `LC_MESSAGES`, else `LANG`, and ignores `LANGUAGE` once that locale is
//! `C`. Only the messages category changes: `LC_CTYPE`, which decides how a
//! compiler reads characters, keeps its value.

use std::ffi::{OsStr, OsString};

/// The categories that a set `LC_ALL` decides besides `LC_MESSAGES`, as glibc knows them.
const OTHER_CATEGORIES: [&str; 11] = [
    "LC_CTYPE",
    "LC_NUMERIC",
    "LC_TIME",
    "LC_COLLATE",
    "LC_MONETARY",
    "LC_PAPER",
    "LC_NAME",
    "LC_ADDRESS",
    "LC_TELEPHONE",
    "LC_MEASUREMENT",
    "LC_IDENTIFICATION",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvChange {
    Set(&'static str, OsString),
    Remove(&'static str),
}

/// What to change in an environment whose `LC_ALL` is `lc_all`.
pub fn english_messages(lc_all: Option<&OsStr>) -> Vec<EnvChange> {
    let messages = EnvChange::Set("LC_MESSAGES", OsString::from("C"));
    match lc_all.filter(|value| !value.is_empty()) {
        None => vec![messages],
        Some(value) if value == "C" || value == "POSIX" => Vec::new(),
        // `LC_ALL` overrides every category, `LC_MESSAGES` included; what it
        // said for the others moves to them.
        Some(value) => {
            let mut changes = vec![EnvChange::Remove("LC_ALL")];
            changes.extend(OTHER_CATEGORIES.map(|name| EnvChange::Set(name, value.to_owned())));
            changes.push(messages);
            changes
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_lc_all_only_the_messages_category_changes() {
        let english = vec![EnvChange::Set("LC_MESSAGES", "C".into())];
        assert_eq!(english_messages(None), english);
        assert_eq!(english_messages(Some(OsStr::new(""))), english);
    }

    #[test]
    fn a_set_lc_all_is_spread_over_the_other_categories() {
        let changes = english_messages(Some(OsStr::new("de_DE.UTF-8")));
        assert_eq!(changes[0], EnvChange::Remove("LC_ALL"));
        assert!(changes.contains(&EnvChange::Set("LC_CTYPE", "de_DE.UTF-8".into())));
        assert!(changes.contains(&EnvChange::Set("LC_COLLATE", "de_DE.UTF-8".into())));
        assert_eq!(changes.last(), Some(&EnvChange::Set("LC_MESSAGES", "C".into())));
        assert_eq!(changes.len(), 13);
    }

    #[test]
    fn an_lc_all_that_is_already_english_stays() {
        assert!(english_messages(Some(OsStr::new("C"))).is_empty());
        assert!(english_messages(Some(OsStr::new("POSIX"))).is_empty());
    }
}
