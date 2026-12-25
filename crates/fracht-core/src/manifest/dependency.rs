//! The tables of `[dependencies]` and `[dev-dependencies]`.

use std::fmt;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserializer, MapAccess, Visitor};

use crate::checksum::Sha256;
use crate::feature::{FeatureName, FeatureSet};
use crate::name::RegistryName;
use crate::version::VersionReq;

/// A dependency: where it comes from and which of its features are asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub source: DependencySource,
    /// Switched on only by a feature of the dependent.
    pub optional: bool,
    pub features: FeatureSet,
    pub default_features: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencySource {
    Registry { req: VersionReq, registry: Option<RegistryName> },
    Path { path: String, req: Option<VersionReq> },
    Git { url: String, reference: GitReference, req: Option<VersionReq> },
    Url { url: String, sha256: Sha256 },
}

impl Dependency {
    /// A required dependency with its default features.
    pub fn new(source: DependencySource) -> Self {
        Self { source, optional: false, features: FeatureSet::new(), default_features: true }
    }

    /// The versions the dependent accepts.
    pub fn requirement(&self) -> VersionReq {
        self.source.requirement()
    }
}

impl DependencySource {
    /// Whether two sources name the same place, whatever versions they accept.
    pub fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Registry { registry: one, .. }, Self::Registry { registry: other, .. }) => {
                one == other
            }
            (Self::Path { path: one, .. }, Self::Path { path: other, .. }) => one == other,
            (
                Self::Git { url: one, reference: at, .. },
                Self::Git { url: other, reference: other_at, .. },
            ) => one == other && at == other_at,
            _ => false,
        }
    }

    /// The versions the dependent accepts. A dependency pinned to a place
    /// without naming versions accepts whatever is there.
    pub fn requirement(&self) -> VersionReq {
        match self {
            Self::Registry { req, .. } => req.clone(),
            Self::Path { req, .. } | Self::Git { req, .. } => {
                req.clone().unwrap_or(VersionReq::STAR)
            }
            Self::Url { .. } => VersionReq::STAR,
        }
    }
}

/// Which of the three tables a dependency is under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DependencyKind {
    Normal,
    Dev,
    Build,
}

impl DependencyKind {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Dev, Self::Build];

    /// The name of its table, such as `dev-dependencies`.
    pub fn table(self) -> &'static str {
        match self {
            Self::Normal => "dependencies",
            Self::Dev => "dev-dependencies",
            Self::Build => "build-dependencies",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitReference {
    Tag(String),
    Rev(String),
    Branch(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DependencyTable {
    pub(super) version: Option<VersionReq>,
    pub(super) registry: Option<RegistryName>,
    pub(super) path: Option<String>,
    pub(super) git: Option<String>,
    pub(super) tag: Option<String>,
    pub(super) rev: Option<String>,
    pub(super) branch: Option<String>,
    pub(super) url: Option<String>,
    pub(super) sha256: Option<Sha256>,
    #[serde(default)]
    pub(super) optional: bool,
    #[serde(default)]
    pub(super) features: Vec<FeatureName>,
    #[serde(default = "yes", rename = "default-features")]
    pub(super) default_features: bool,
    /// Replaced by what the workspace gives before a member's manifest is
    /// read, so it is left only where there is no workspace.
    pub(super) workspace: Option<bool>,
}

fn yes() -> bool {
    true
}

/// A string is a requirement on the default registry; a table is read
/// directly rather than as one of several forms, so that a mistake in it is
/// reported as itself and at its key.
impl<'de> Deserialize<'de> for Dependency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Forms;
        impl<'de> Visitor<'de> for Forms {
            type Value = Dependency;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a version requirement such as \"1.2\", or a table such as { path = \"../dep\" }")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Dependency, E> {
                let req = text.parse().map_err(E::custom)?;
                Ok(Dependency::new(DependencySource::Registry { req, registry: None }))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Dependency, A::Error> {
                let table = DependencyTable::deserialize(MapAccessDeserializer::new(map))?;
                Dependency::try_from(table).map_err(de::Error::custom)
            }
        }
        deserializer.deserialize_any(Forms)
    }
}

/// What is wrong with a dependency written as a table.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DependencyError {
    #[error(
        "`workspace` takes the dependency from [workspace.dependencies], but this package \
         is not a member of a workspace; write the requirement itself, or list the package \
         under `members` of the {} with [workspace] above it",
        crate::brand::MANIFEST_FILE
    )]
    WorkspaceWithoutWorkspace,
    #[error("a dependency needs `version`, `path`, `git` or `url`")]
    NoSource,
    /// Keys that do not go together; the text says which.
    #[error("{0}")]
    Combination(&'static str),
    #[error("a git dependency needs exactly one of `tag`, `rev` or `branch`")]
    GitReference,
    #[error("a `url` dependency needs `sha256`")]
    UrlWithoutChecksum,
    #[error("`path`, `git` and `url` exclude each other")]
    SourcesExclude,
    #[error("`{key}` is `{value}`, which git would read as an option; it cannot start with `-`")]
    GitOption { key: String, value: String },
    #[error(
        "`git` is `{url}`, which names the remote helper `{helper}` instead of a repository; \
         write a URL such as https://example.com/repo.git, or a path"
    )]
    GitHelper { url: String, helper: String },
}

impl TryFrom<DependencyTable> for Dependency {
    type Error = DependencyError;

    fn try_from(mut table: DependencyTable) -> Result<Self, Self::Error> {
        if table.workspace.is_some() {
            return Err(DependencyError::WorkspaceWithoutWorkspace);
        }
        let optional = table.optional;
        let default_features = table.default_features;
        let features = std::mem::take(&mut table.features).into_iter().collect();
        let source = DependencySource::try_from(table)?;
        Ok(Self { source, optional, features, default_features })
    }
}

impl TryFrom<DependencyTable> for DependencySource {
    type Error = DependencyError;

    fn try_from(table: DependencyTable) -> Result<Self, Self::Error> {
        let DependencyTable { version, registry, path, git, tag, rev, branch, url, sha256, .. } =
            table;
        let has_reference = tag.is_some() || rev.is_some() || branch.is_some();

        match (path, git, url) {
            (None, None, None) => {
                let req = version.ok_or(DependencyError::NoSource)?;
                reject(has_reference, "`tag`, `rev` and `branch` need `git`")?;
                reject(sha256.is_some(), "`sha256` needs `url`")?;
                Ok(Self::Registry { req, registry })
            }
            (Some(path), None, None) => {
                reject(
                    has_reference || sha256.is_some() || registry.is_some(),
                    "`path` only combines with `version`",
                )?;
                Ok(Self::Path { path, req: version })
            }
            (None, Some(url), None) => {
                reject(
                    sha256.is_some() || registry.is_some(),
                    "`git` only combines with `version` and a reference",
                )?;
                git_url(&url)?;
                let reference = match (tag, rev, branch) {
                    (Some(tag), None, None) => GitReference::Tag(git_argument("tag", tag)?),
                    (None, Some(rev), None) => GitReference::Rev(git_argument("rev", rev)?),
                    (None, None, Some(branch)) => {
                        GitReference::Branch(git_argument("branch", branch)?)
                    }
                    _ => {
                        return Err(DependencyError::GitReference);
                    }
                };
                Ok(Self::Git { url, reference, req: version })
            }
            (None, None, Some(url)) => {
                reject(
                    has_reference || version.is_some() || registry.is_some(),
                    "`url` only combines with `sha256`",
                )?;
                let sha256 = sha256.ok_or(DependencyError::UrlWithoutChecksum)?;
                Ok(Self::Url { url, sha256 })
            }
            _ => Err(DependencyError::SourcesExclude),
        }
    }
}

/// git reads an argument that starts with `-` as an option, wherever it stands.
fn git_argument(key: &str, value: String) -> Result<String, DependencyError> {
    if value.starts_with('-') {
        return Err(DependencyError::GitOption { key: key.to_owned(), value });
    }
    Ok(value)
}

/// git hands a URL of the form `<transport>::<address>` to the remote
/// helper `git-remote-<transport>`, which may run any command, as `ext::` does.
fn git_url(url: &str) -> Result<(), DependencyError> {
    git_argument("git", url.to_owned())?;
    let scheme_end = url
        .char_indices()
        .find(|&(at, c)| {
            !(c.is_ascii_alphabetic() || (at > 0 && (c.is_ascii_digit() || "+-.".contains(c))))
        })
        .map_or(url.len(), |(at, _)| at);
    if scheme_end > 0 && url[scheme_end..].starts_with("::") {
        return Err(DependencyError::GitHelper {
            url: url.to_owned(),
            helper: url[..scheme_end].to_owned(),
        });
    }
    Ok(())
}

fn reject(condition: bool, message: &'static str) -> Result<(), DependencyError> {
    if condition { Err(DependencyError::Combination(message)) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::ManifestError;
    use crate::manifest::testing::parse_with;

    fn dependency(spec: &str) -> Result<DependencySource, ManifestError> {
        Ok(full(spec)?.source)
    }

    fn full(spec: &str) -> Result<Dependency, ManifestError> {
        let manifest = parse_with(&format!("[dependencies]\ndep = {spec}\n"))?;
        Ok(manifest.dependencies.into_values().next().unwrap())
    }

    #[test]
    fn a_dependency_may_ask_for_features_and_be_optional() {
        let plain = full("\"1\"").unwrap();
        assert!(!plain.optional && plain.default_features && plain.features.is_empty());
        let asking = full(
            "{ version = \"1\", features = [\"tls\", \"zip\", \"tls\"], default-features = false }",
        )
        .unwrap();
        let features: Vec<&str> = asking.features.iter().map(FeatureName::as_str).collect();
        assert_eq!(features, ["tls", "zip"]);
        assert!(!asking.default_features && !asking.optional);
        let manifest = parse_with(
            "[features]\nx = [\"dep:dep\"]\n[dependencies]\ndep = { path = \"../d\", optional = true }\n",
        )
        .unwrap();
        assert!(manifest.dependencies.values().all(|dependency| dependency.optional));
        let error = full("{ version = \"1\", features = [\"TLS\"] }").unwrap_err().to_string();
        assert!(error.contains("TLS"), "{error}");
    }

    #[test]
    fn dependency_forms() {
        let registry = dependency("\"10.2\"").unwrap();
        assert!(matches!(registry, DependencySource::Registry { registry: None, .. }));
        let named = dependency("{ version = \">=1.12, <2\", registry = \"company\" }").unwrap();
        assert!(matches!(named, DependencySource::Registry { registry: Some(_), .. }));
        assert!(matches!(
            dependency("{ path = \"../dep\" }").unwrap(),
            DependencySource::Path { .. }
        ));
        let git = dependency("{ git = \"https://example.com/dep.git\", tag = \"v1\" }").unwrap();
        assert!(matches!(git, DependencySource::Git { reference: GitReference::Tag(_), .. }));
        let digest = "ab".repeat(32);
        let url = dependency(&format!(
            "{{ url = \"https://example.com/d.tar.gz\", sha256 = \"{digest}\" }}"
        ));
        assert!(matches!(url.unwrap(), DependencySource::Url { .. }));
    }

    #[test]
    fn contradictory_dependency_is_rejected_with_a_reason() {
        let error =
            dependency("{ git = \"https://example.com/dep.git\" }").unwrap_err().to_string();
        assert!(error.contains("exactly one of `tag`, `rev` or `branch`"), "{error}");
        let error = dependency("{ path = \"x\", url = \"y\" }").unwrap_err().to_string();
        assert!(error.contains("exclude each other"), "{error}");
    }

    #[test]
    fn git_gets_neither_options_nor_remote_helpers() {
        let refused = |spec: &str| dependency(spec).unwrap_err().to_string();
        let error = refused("{ git = \"--upload-pack=touch x\", branch = \"main\" }");
        assert!(
            error.contains("`git` is `--upload-pack=touch x`, which git would read as an option")
        );
        assert!(error.contains("line 6"), "{error}");
        for key in ["tag", "rev", "branch"] {
            let error =
                refused(&format!("{{ git = \"https://e.example/g.git\", {key} = \"-x\" }}"));
            assert!(error.contains(&format!("`{key}` is `-x`, which git would read")), "{error}");
        }
        for helper in ["ext::sh -c touch% x", "fd::17", "a+b.c-d::x", "C::x"] {
            let error = refused(&format!("{{ git = {helper:?}, tag = \"v1\" }}"));
            assert!(error.contains("names the remote helper"), "{error}");
        }
        for fine in [
            "https://e.example/g.git",
            "ssh://[::1]/g.git",
            "git@e.example:g.git",
            "/srv/g",
            "../g",
        ] {
            let spec = format!("{{ git = {fine:?}, branch = \"feature/-x\" }}");
            assert!(dependency(&spec).is_ok(), "{fine}");
        }
    }

    #[test]
    fn mistakes_in_a_dependency_are_named_as_themselves() {
        for (spec, expected) in [
            ("{ pth = \"../x\" }", "unknown field `pth`, expected one of `version`, `registry`"),
            ("\"^^1\"", "unexpected character '^'"),
            ("10", "invalid type: integer `10`, expected a version requirement such as \"1.2\""),
            ("{ version = \"1.2.3.4\" }", "expected comma after patch version number, found '.'"),
        ] {
            let error = dependency(spec).unwrap_err().to_string();
            assert!(error.contains(expected) && error.contains("line 6"), "{spec}: {error}");
        }
    }
}
