//! Creating a workspace and adding to its `members`, in the text of the
//! top manifest, so that comments and layout stay.

use std::collections::BTreeSet;

use toml_edit::{Array, DocumentMut, Item, Value};

use crate::brand;
use crate::cxx_std::CxxStd;
use crate::license::License;
use crate::workspace::{KEY, Membership, WorkspaceTable};

/// Why `members` was not changed.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LeftAlone {
    #[error("`members` already names it")]
    Member,
    #[error("`exclude` keeps it a package of its own")]
    Excluded,
    #[error("the manifest has no [workspace] table")]
    NoWorkspace,
    #[error("the manifest cannot be read: {0}")]
    Unreadable(String),
    #[error("`members` is not an array of strings")]
    MembersNotStrings,
}

/// The top manifest with `relative` added to `members`. The array stays
/// sorted if it was sorted; else the entry goes last. Nothing else changes.
pub fn add_member(text: &str, relative: &str) -> Result<String, LeftAlone> {
    let table = WorkspaceTable::parse(text)
        .map_err(|error| LeftAlone::Unreadable(error.to_string()))?
        .ok_or(LeftAlone::NoWorkspace)?;
    match table.membership(relative) {
        Membership::Top | Membership::Member => return Err(LeftAlone::Member),
        Membership::Excluded => return Err(LeftAlone::Excluded),
        Membership::Outside => {}
    }
    let mut document: DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| LeftAlone::Unreadable(error.to_string()))?;
    let workspace =
        document.get_mut(KEY).and_then(Item::as_table_like_mut).ok_or(LeftAlone::NoWorkspace)?;
    match workspace.get_mut("members") {
        None => {
            let mut members = Array::new();
            members.push(relative);
            workspace.insert("members", Item::Value(Value::Array(members)));
        }
        Some(item) => {
            let array = item.as_array_mut().ok_or(LeftAlone::MembersNotStrings)?;
            insert(array, relative)?;
        }
    }
    Ok(written(text, &document))
}

fn insert(array: &mut Array, entry: &str) -> Result<(), LeftAlone> {
    let names: Vec<&str> = array.iter().filter_map(Value::as_str).collect();
    if names.len() != array.len() {
        return Err(LeftAlone::MembersNotStrings);
    }
    let sorted = names.windows(2).all(|pair| pair[0] <= pair[1]);
    let at = if sorted {
        names.iter().position(|name| *name > entry).unwrap_or(names.len())
    } else {
        names.len()
    };
    let prefix_of = |value: &Value| -> String {
        value.decor().prefix().and_then(|prefix| prefix.as_str()).unwrap_or_default().to_owned()
    };
    let prefixes: Vec<String> = array.iter().map(prefix_of).collect();
    let indent = prefixes
        .iter()
        .rev()
        .find_map(|prefix| prefix.rsplit_once('\n').map(|(_, indent)| indent.to_owned()));
    let mut value = Value::from(entry);
    let Some(indent) = indent else {
        // On one line, the new entry is separated as the existing ones are.
        let separator = prefixes.get(1).cloned().unwrap_or_else(|| " ".to_owned());
        if at == array.len() {
            value.decor_mut().set_prefix(if array.is_empty() { String::new() } else { separator });
        } else if at == 0 {
            value.decor_mut().set_prefix(prefixes[0].clone());
            if let Some(first) = array.get_mut(0) {
                first.decor_mut().set_prefix(separator);
            }
        } else {
            value.decor_mut().set_prefix(separator);
        }
        array.insert(at, value);
        return Ok(());
    };
    // One entry to a line. What follows a comma on its line, such as a
    // comment, stays with the entry before.
    if at < array.len() {
        match prefixes[at].split_once('\n') {
            Some((first_line, rest)) => {
                value.decor_mut().set_prefix(format!("{first_line}\n{indent}"));
                if let Some(displaced) = array.get_mut(at) {
                    displaced.decor_mut().set_prefix(format!("\n{rest}"));
                }
            }
            None => value.decor_mut().set_prefix(format!("\n{indent}")),
        }
    } else if array.trailing_comma() {
        let after = array.trailing().as_str().unwrap_or_default().to_owned();
        let kept = if after.contains('\n') { after } else { "\n".to_owned() };
        value.decor_mut().set_prefix(format!("{kept}{indent}"));
        array.set_trailing("\n");
    } else if let Some(last) = array.iter_mut().last() {
        let after = last.decor().suffix().and_then(|suffix| suffix.as_str()).unwrap_or_default();
        let kept = if after.contains('\n') { after.to_owned() } else { "\n".to_owned() };
        last.decor_mut().set_suffix("");
        value.decor_mut().set_prefix(format!("{kept}{indent}"));
        value.decor_mut().set_suffix("\n");
    }
    array.insert(at, value);
    Ok(())
}

fn written(original: &str, document: &DocumentMut) -> String {
    let text = document.to_string();
    if original.contains("\r\n") { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text }
}

/// Whether a manifest's text has a `[workspace]` table.
pub fn has_workspace(text: &str) -> bool {
    text.parse::<DocumentMut>().is_ok_and(|document| document.contains_key(KEY))
}

/// The top manifest of a new workspace with nothing but `[workspace]`.
pub fn top_manifest(members: &[String], cxx_std: CxxStd, license: &License) -> String {
    format!(
        "[workspace]\nmembers = {}\n\n[workspace.package]\nversion = \"0.1.0\"\nlicense = \"{}\"\ncxx-std = \"{}\"\n",
        members_array(members),
        license.as_str(),
        cxx_std.year()
    )
}

/// `text`, a package's manifest, with a `[workspace]` table after it.
pub fn add_workspace(text: &str, members: &[String]) -> Result<String, LeftAlone> {
    let document: DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| LeftAlone::Unreadable(error.to_string()))?;
    if document.contains_key(KEY) {
        return Err(LeftAlone::Member);
    }
    let mut edited = text.to_owned();
    if !edited.is_empty() && !edited.ends_with('\n') {
        edited.push('\n');
    }
    if !edited.is_empty() && !edited.ends_with("\n\n") {
        edited.push('\n');
    }
    edited.push_str(&format!("[workspace]\nmembers = {}\n", members_array(members)));
    Ok(edited)
}

fn members_array(members: &[String]) -> String {
    let mut array = Array::new();
    for member in members {
        array.push(member.as_str());
    }
    array.to_string().trim().to_owned()
}

/// The directories that hold a package, given the paths of every manifest
/// below the top, relative to it with `/` between names: sorted, the top
/// itself and a package inside another one left out.
pub fn package_dirs(manifests: &[String]) -> Vec<String> {
    let suffix = format!("/{}", brand::MANIFEST_FILE);
    let dirs: BTreeSet<&str> =
        manifests.iter().filter_map(|path| path.strip_suffix(suffix.as_str())).collect();
    dirs.iter()
        .filter(|dir| {
            !dirs
                .iter()
                .any(|outer| dir.strip_prefix(*outer).is_some_and(|rest| rest.starts_with('/')))
        })
        .map(|dir| (*dir).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn added(text: &str, relative: &str) -> String {
        add_member(text, relative).unwrap()
    }

    #[test]
    fn an_empty_array_gets_the_entry() {
        assert_eq!(
            added("[workspace]\nmembers = []\n", "app"),
            "[workspace]\nmembers = [\"app\"]\n"
        );
    }

    #[test]
    fn a_workspace_without_members_gets_the_key() {
        let text = added("[workspace]\nexclude = [\"x\"]\n", "app");
        assert!(text.contains("members = [\"app\"]"), "{text}");
        assert!(text.contains("exclude = [\"x\"]"), "{text}");
    }

    #[test]
    fn a_sorted_array_stays_sorted() {
        assert_eq!(
            added("[workspace]\nmembers = [\"app\", \"libs/core\"]\n", "libs/alpha"),
            "[workspace]\nmembers = [\"app\", \"libs/alpha\", \"libs/core\"]\n"
        );
        assert_eq!(
            added("[workspace]\nmembers = [\"b\"]\n", "a"),
            "[workspace]\nmembers = [\"a\", \"b\"]\n"
        );
        assert_eq!(
            added("[workspace]\nmembers = [\"a\"]\n", "b"),
            "[workspace]\nmembers = [\"a\", \"b\"]\n"
        );
    }

    #[test]
    fn an_unsorted_array_gets_the_entry_last() {
        assert_eq!(
            added("[workspace]\nmembers = [\"zed\", \"app\"]\n", "libs/core"),
            "[workspace]\nmembers = [\"zed\", \"app\", \"libs/core\"]\n"
        );
    }

    #[test]
    fn a_multi_line_array_keeps_its_lines_and_comments() {
        let text = "# the shop\n[workspace]\nmembers = [\n    # the program\n    \"app\",\n    \"libs/core\", # the core\n]\n\n[workspace.package]\nversion = \"1.0.0\" # all\n";
        let edited = added(text, "libs/text");
        assert_eq!(
            edited,
            "# the shop\n[workspace]\nmembers = [\n    # the program\n    \"app\",\n    \"libs/core\", # the core\n    \"libs/text\",\n]\n\n[workspace.package]\nversion = \"1.0.0\" # all\n"
        );
        let middle = added(text, "libs/alpha");
        assert_eq!(
            middle,
            "# the shop\n[workspace]\nmembers = [\n    # the program\n    \"app\",\n    \"libs/alpha\",\n    \"libs/core\", # the core\n]\n\n[workspace.package]\nversion = \"1.0.0\" # all\n"
        );
    }

    #[test]
    fn a_multi_line_array_without_a_trailing_comma_gets_one_entry_per_line() {
        assert_eq!(
            added("[workspace]\nmembers = [\n  \"a\",\n  \"c\"\n]\n", "b"),
            "[workspace]\nmembers = [\n  \"a\",\n  \"b\",\n  \"c\"\n]\n"
        );
        assert_eq!(
            added("[workspace]\nmembers = [\n  \"a\",\n  \"c\"\n]\n", "d"),
            "[workspace]\nmembers = [\n  \"a\",\n  \"c\",\n  \"d\"\n]\n"
        );
    }

    #[test]
    fn a_comment_after_a_comma_stays_on_its_line() {
        assert_eq!(
            added(
                "[workspace]\nmembers = [\n  \"app\", # the program\n  \"libs/core\",\n]\n",
                "libs/alpha"
            ),
            "[workspace]\nmembers = [\n  \"app\", # the program\n  \"libs/alpha\",\n  \"libs/core\",\n]\n"
        );
        assert_eq!(
            added("[workspace]\nmembers = [\n]\n", "app"),
            "[workspace]\nmembers = [\"app\"\n]\n"
        );
    }

    #[test]
    fn what_is_covered_or_excluded_is_left_alone() {
        let text = "[workspace]\nmembers = [\"app\", \"libs/*\"]\nexclude = [\"libs/old\"]\n";
        assert_eq!(add_member(text, "app"), Err(LeftAlone::Member));
        assert_eq!(add_member(text, "libs/x"), Err(LeftAlone::Member));
        assert_eq!(add_member(text, "libs/old"), Err(LeftAlone::Excluded));
        assert!(add_member(text, "tools/gen").is_ok());
    }

    #[test]
    fn a_manifest_that_cannot_be_edited_says_why() {
        assert_eq!(add_member("[package]\nname = \"a\"\n", "x"), Err(LeftAlone::NoWorkspace));
        assert!(matches!(add_member("[workspace\n", "x"), Err(LeftAlone::Unreadable(_))));
        assert!(matches!(
            add_member("[workspace]\nmembers = \"app\"\n", "x"),
            Err(LeftAlone::Unreadable(_))
        ));
        assert!(matches!(
            add_member("[workspace]\nmembers = [1]\n", "x"),
            Err(LeftAlone::Unreadable(_))
        ));
    }

    #[test]
    fn crlf_stays() {
        assert_eq!(
            added("[workspace]\r\nmembers = []\r\n", "app"),
            "[workspace]\r\nmembers = [\"app\"]\r\n"
        );
    }

    #[test]
    fn a_new_top_has_the_members_and_the_shared_values() {
        let std = "20".parse().unwrap();
        let license = "MIT OR Apache-2.0".parse().unwrap();
        assert_eq!(
            top_manifest(&[], std, &license),
            "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nlicense = \"MIT OR Apache-2.0\"\ncxx-std = \"20\"\n"
        );
        let members = ["app".to_owned(), "libs/core".to_owned()];
        assert!(
            top_manifest(&members, std, &license)
                .starts_with("[workspace]\nmembers = [\"app\", \"libs/core\"]\n")
        );
        assert!(WorkspaceTable::parse(&top_manifest(&members, std, &license)).unwrap().is_some());
    }

    #[test]
    fn a_package_manifest_gets_a_workspace_table_after_everything_it_has() {
        let members = ["a".to_owned(), "b/c".to_owned()];
        let text = "[package]\nname = \"top\" # mine\n\n[dependencies]\nfmt = \"10\"";
        assert_eq!(
            add_workspace(text, &members).unwrap(),
            "[package]\nname = \"top\" # mine\n\n[dependencies]\nfmt = \"10\"\n\n[workspace]\nmembers = [\"a\", \"b/c\"]\n"
        );
        assert_eq!(
            add_workspace("[package]\nname = \"t\"\n\n", &[]).unwrap(),
            "[package]\nname = \"t\"\n\n[workspace]\nmembers = []\n"
        );
        assert_eq!(add_workspace("[workspace]\n", &members), Err(LeftAlone::Member));
        assert!(matches!(add_workspace("[package\n", &members), Err(LeftAlone::Unreadable(_))));
    }

    #[test]
    fn packages_are_the_directories_with_a_manifest_outside_other_packages() {
        let manifests: Vec<String> = [
            "libs/core/Fracht.toml",
            "Fracht.toml",
            "app/Fracht.toml",
            "app/examples/demo/Fracht.toml",
            "libs/Fracht.toml.bak",
            "tools/gen/Fracht.toml",
            "app2/Fracht.toml",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(package_dirs(&manifests), ["app", "app2", "libs/core", "tools/gen"]);
        assert!(package_dirs(&[]).is_empty());
    }
}
