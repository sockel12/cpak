//! `Fracht.lock` records the versions a resolution chose, so that the next
//! build, on any machine, uses the same ones.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::brand;
use crate::checksum::Sha256;
use crate::manifest::GitReference;
use crate::name::PackageName;
use crate::version::Version;

const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lockfile {
    version: u32,
    #[serde(default, rename = "package")]
    pub packages: Vec<LockedPackage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPackage {
    pub name: PackageName,
    pub version: Version,
    /// The registry the package came from, `url+<url>`, or a [`GitSource`].
    /// Absent for path dependencies.
    pub source: Option<String>,
    pub checksum: Option<Sha256>,
}

#[derive(Debug, thiserror::Error)]
pub enum LockfileError {
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error(
        "line {line} is a merge conflict marker, left by a merge that was not finished\n  \
         take one side, for example with `git checkout --ours {file}`, then build: \
         {tool} adds what the manifest needs beyond it",
        file = brand::LOCK_FILE,
        tool = brand::TOOL_NAME
    )]
    MergeConflict { line: usize },
    #[error("it has format version {0}, which this version of {tool} does not know; upgrade {tool}", tool = brand::TOOL_NAME)]
    UnknownFormat(u32),
}

impl Lockfile {
    pub fn new(mut packages: Vec<LockedPackage>) -> Self {
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        Self { version: FORMAT, packages }
    }

    pub fn parse(text: &str) -> Result<Self, LockfileError> {
        let marker = |line: &str| {
            ["<<<<<<<", "|||||||", "=======", ">>>>>>>"].iter().any(|start| line.starts_with(start))
        };
        if let Some(index) = text.lines().position(marker) {
            return Err(LockfileError::MergeConflict { line: index + 1 });
        }
        let lockfile: Self = toml::from_str(text)?;
        if lockfile.version == FORMAT {
            Ok(lockfile)
        } else {
            Err(LockfileError::UnknownFormat(lockfile.version))
        }
    }

    pub fn render(&self) -> String {
        // Serializing strings and numbers cannot fail.
        let body = toml::to_string(self).unwrap_or_default();
        format!(
            "# Written by {}. Commit this file; do not edit it by hand.\n{body}",
            brand::TOOL_NAME
        )
    }

    /// True if both lock the same packages, where `older` may be written by
    /// fracht 0.1, which did not record the reference of a git source.
    pub fn agrees_with(&self, older: &Lockfile) -> bool {
        let same_source = |new: &Option<String>, old: &Option<String>| {
            let git = |source: &Option<String>| source.as_deref().and_then(GitSource::parse);
            match (git(new), git(old)) {
                (Some(new), Some(old)) if old.reference.is_none() => {
                    new.url == old.url && new.commit == old.commit
                }
                _ => new == old,
            }
        };
        self.packages.len() == older.packages.len()
            && self.packages.iter().zip(&older.packages).all(|(new, old)| {
                new.name == old.name
                    && new.version == old.version
                    && new.checksum == old.checksum
                    && same_source(&new.source, &old.source)
            })
    }

    pub fn versions(&self) -> BTreeMap<PackageName, Version> {
        self.packages
            .iter()
            .map(|package| (package.name.clone(), package.version.clone()))
            .collect()
    }
}

/// Where a package from git came from: `git+<url>?tag=<tag>#<commit>`, with
/// `branch` or `rev` in place of `tag` as the manifest says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSource {
    pub url: String,
    /// Absent in lockfiles of fracht 0.1.
    pub reference: Option<GitReference>,
    pub commit: String,
}

impl GitSource {
    pub fn parse(source: &str) -> Option<Self> {
        let (location, commit) = source.strip_prefix("git+")?.rsplit_once('#')?;
        // git refuses `?` in the names of tags and branches.
        let (url, reference) = match location.rsplit_once('?') {
            Some((url, query)) => match query.split_once('=')? {
                ("tag", tag) => (url, Some(GitReference::Tag(tag.to_owned()))),
                ("branch", branch) => (url, Some(GitReference::Branch(branch.to_owned()))),
                ("rev", rev) => (url, Some(GitReference::Rev(rev.to_owned()))),
                _ => (location, None),
            },
            None => (location, None),
        };
        Some(Self { url: url.to_owned(), reference, commit: commit.to_owned() })
    }

    pub fn render(&self) -> String {
        let query = match &self.reference {
            Some(GitReference::Tag(tag)) => format!("?tag={tag}"),
            Some(GitReference::Branch(branch)) => format!("?branch={branch}"),
            Some(GitReference::Rev(rev)) => format!("?rev={rev}"),
            None => String::new(),
        };
        format!("git+{}{query}#{}", self.url, self.commit)
    }
}

/// A reference as a sentence names it: tag `v1.0.0`.
pub fn describe(reference: &GitReference) -> String {
    match reference {
        GitReference::Tag(tag) => format!("tag `{tag}`"),
        GitReference::Branch(branch) => format!("branch `{branch}`"),
        GitReference::Rev(rev) => format!("rev `{rev}`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, version: &str, source: Option<&str>) -> LockedPackage {
        LockedPackage {
            name: name.parse().unwrap(),
            version: version.parse().unwrap(),
            source: source.map(str::to_owned),
            checksum: None,
        }
    }

    #[test]
    fn rendering_is_sorted_and_parses_back() {
        let lockfile = Lockfile::new(vec![
            package("zlib", "1.3.1", Some("builtin")),
            package("app-lib", "0.1.0", None),
        ]);
        let text = lockfile.render();
        assert_eq!(
            text,
            "# Written by fracht. Commit this file; do not edit it by hand.\nversion = 1\n\n\
             [[package]]\nname = \"app-lib\"\nversion = \"0.1.0\"\n\n\
             [[package]]\nname = \"zlib\"\nversion = \"1.3.1\"\nsource = \"builtin\"\n"
        );
        assert_eq!(Lockfile::parse(&text).unwrap(), lockfile);
    }

    #[test]
    fn git_source_keeps_its_reference() {
        let commit = "5f60dc9b83".repeat(4);
        for reference in [
            GitReference::Tag("v2.0.0".to_owned()),
            GitReference::Branch("feature/x#1".to_owned()),
            GitReference::Rev("9f2c1ab".to_owned()),
        ] {
            let url = "https://example.com/g.git?x=1".to_owned();
            let source = GitSource { url, reference: Some(reference), commit: commit.clone() };
            assert_eq!(GitSource::parse(&source.render()), Some(source));
        }
        let rendered = GitSource {
            url: "https://example.com/g.git".to_owned(),
            reference: Some(GitReference::Tag("v1".to_owned())),
            commit: "abc".to_owned(),
        }
        .render();
        assert_eq!(rendered, "git+https://example.com/g.git?tag=v1#abc");
    }

    #[test]
    fn git_source_of_fracht_0_1_has_no_reference() {
        let old = GitSource::parse("git+https://example.com/g.git#abc").unwrap();
        assert_eq!(
            (old.url.as_str(), old.reference, old.commit.as_str()),
            ("https://example.com/g.git", None, "abc")
        );
        assert_eq!(GitSource::parse("default"), None);
    }

    #[test]
    fn lockfile_without_git_references_agrees_with_one_that_has_them() {
        let lock = |source: &str| Lockfile::new(vec![package("g", "1.0.0", Some(source))]);
        let new = lock("git+https://example.com/g.git?tag=v1#abc");
        assert!(new.agrees_with(&lock("git+https://example.com/g.git#abc")));
        assert!(!new.agrees_with(&lock("git+https://example.com/g.git#def")));
        assert!(!new.agrees_with(&lock("git+https://example.com/g.git?tag=v0#abc")));
        assert!(!new.agrees_with(&Lockfile::new(Vec::new())));
    }

    #[test]
    fn merge_conflict_is_named_by_its_line() {
        let text = "version = 1\n<<<<<<< HEAD\n[[package]]\n=======\n>>>>>>> other\n";
        let error = Lockfile::parse(text).unwrap_err().to_string();
        assert!(error.starts_with("line 2 is a merge conflict marker"), "{error}");
    }

    #[test]
    fn newer_format_is_refused_with_advice() {
        let error = Lockfile::parse("version = 2\n").unwrap_err().to_string();
        assert!(error.contains("upgrade fracht"), "{error}");
    }
}
