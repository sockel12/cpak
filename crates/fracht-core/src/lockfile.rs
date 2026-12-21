//! `Fracht.lock` records the versions a resolution chose, so that the next
//! build, on any machine, uses the same ones.

use std::collections::BTreeMap;
use std::fmt;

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
    /// Absent for path dependencies.
    pub source: Option<LockedSource>,
    pub checksum: Option<Sha256>,
}

#[derive(Deserialize)]
struct Format {
    version: Option<u32>,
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
        // A newer format may have keys that this one refuses, so its version
        // is read on its own first.
        if let Ok(Format { version: Some(version) }) = toml::from_str(text)
            && version != FORMAT
        {
            return Err(LockfileError::UnknownFormat(version));
        }
        Ok(toml::from_str(text)?)
    }

    pub fn render(&self) -> String {
        // Serializing strings and numbers cannot fail.
        let body = toml::to_string(self).unwrap_or_default();
        format!(
            "# Written by {}. Commit this file; do not edit it by hand.\n{body}",
            brand::TOOL_NAME
        )
    }

    pub fn versions(&self) -> BTreeMap<PackageName, Version> {
        self.packages
            .iter()
            .map(|package| (package.name.clone(), package.version.clone()))
            .collect()
    }
}

/// Where a locked package came from, as `source` in the lockfile spells it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum LockedSource {
    /// Shipped inside the executable: `builtin`.
    Builtin,
    /// The name of the registry.
    Registry(String),
    /// `url+<url>`.
    Url(String),
    Git(GitSource),
    /// A `git+` source this version cannot read, such as one without a
    /// reference. The package counts as not locked; the text is kept so that
    /// it can be shown and compared.
    Unreadable(String),
}

const BUILTIN: &str = "builtin";
const URL_PREFIX: &str = "url+";
const GIT_PREFIX: &str = "git+";

impl From<String> for LockedSource {
    fn from(source: String) -> Self {
        if source == BUILTIN {
            Self::Builtin
        } else if let Some(url) = source.strip_prefix(URL_PREFIX) {
            Self::Url(url.to_owned())
        } else if source.starts_with(GIT_PREFIX) {
            GitSource::parse(&source).map_or(Self::Unreadable(source), Self::Git)
        } else {
            Self::Registry(source)
        }
    }
}

impl From<LockedSource> for String {
    fn from(source: LockedSource) -> Self {
        source.to_string()
    }
}

impl fmt::Display for LockedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Builtin => f.write_str(BUILTIN),
            Self::Registry(registry) => f.write_str(registry),
            Self::Url(url) => write!(f, "{URL_PREFIX}{url}"),
            Self::Git(git) => f.write_str(&git.render()),
            Self::Unreadable(source) => f.write_str(source),
        }
    }
}

/// Where a package from git came from: `git+<url>?tag=<tag>#<commit>`, with
/// `branch` or `rev` in place of `tag` as the manifest says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSource {
    pub url: String,
    pub reference: GitReference,
    pub commit: String,
}

impl GitSource {
    fn parse(source: &str) -> Option<Self> {
        let (location, commit) = source.strip_prefix(GIT_PREFIX)?.rsplit_once('#')?;
        // git refuses `?` in the names of tags and branches.
        let (url, query) = location.rsplit_once('?')?;
        let reference = match query.split_once('=')? {
            ("tag", tag) => GitReference::Tag(tag.to_owned()),
            ("branch", branch) => GitReference::Branch(branch.to_owned()),
            ("rev", rev) => GitReference::Rev(rev.to_owned()),
            _ => return None,
        };
        Some(Self { url: url.to_owned(), reference, commit: commit.to_owned() })
    }

    fn render(&self) -> String {
        let query = match &self.reference {
            GitReference::Tag(tag) => format!("?tag={tag}"),
            GitReference::Branch(branch) => format!("?branch={branch}"),
            GitReference::Rev(rev) => format!("?rev={rev}"),
        };
        format!("{GIT_PREFIX}{}{query}#{}", self.url, self.commit)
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
            source: source.map(|source| LockedSource::from(source.to_owned())),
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
            let source = GitSource { url, reference, commit: commit.clone() };
            assert_eq!(GitSource::parse(&source.render()), Some(source));
        }
        let rendered = GitSource {
            url: "https://example.com/g.git".to_owned(),
            reference: GitReference::Tag("v1".to_owned()),
            commit: "abc".to_owned(),
        }
        .render();
        assert_eq!(rendered, "git+https://example.com/g.git?tag=v1#abc");
    }

    #[test]
    fn git_source_without_a_reference_is_none() {
        assert_eq!(GitSource::parse("git+https://example.com/g.git#abc"), None);
        assert_eq!(GitSource::parse("git+https://example.com/g.git?x=1#abc"), None);
        assert_eq!(GitSource::parse("default"), None);
    }

    #[test]
    fn every_source_reads_as_its_kind_and_renders_back_unchanged() {
        let git = GitSource {
            url: "https://example.com/g.git".to_owned(),
            reference: GitReference::Branch("main".to_owned()),
            commit: "abc".to_owned(),
        };
        for (text, source) in [
            ("builtin", LockedSource::Builtin),
            ("default", LockedSource::Registry("default".to_owned())),
            (
                "url+https://example.com/a.tar.gz",
                LockedSource::Url("https://example.com/a.tar.gz".to_owned()),
            ),
            ("git+https://example.com/g.git?branch=main#abc", LockedSource::Git(git)),
            (
                "git+https://example.com/g.git#abc",
                LockedSource::Unreadable("git+https://example.com/g.git#abc".to_owned()),
            ),
        ] {
            assert_eq!(LockedSource::from(text.to_owned()), source, "{text}");
            assert_eq!(source.to_string(), text);
        }
    }

    #[test]
    fn merge_conflict_is_named_by_its_line() {
        let text = "version = 1\n<<<<<<< HEAD\n[[package]]\n=======\n>>>>>>> other\n";
        let error = Lockfile::parse(text).unwrap_err().to_string();
        assert!(error.starts_with("line 2 is a merge conflict marker"), "{error}");
    }

    #[test]
    fn newer_format_is_refused_with_advice() {
        for text in [
            "version = 2\n",
            "version = 2\nresolver = \"new\"\n",
            "version = 2\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nfeatures = [\"x\"]\n",
        ] {
            let error = Lockfile::parse(text).unwrap_err().to_string();
            assert_eq!(
                error,
                "it has format version 2, which this version of fracht does not know; upgrade fracht",
                "{text}"
            );
        }
        let error = Lockfile::parse("version = 1\nresolver = \"new\"\n").unwrap_err().to_string();
        assert!(error.contains("unknown field `resolver`"), "{error}");
    }
}
