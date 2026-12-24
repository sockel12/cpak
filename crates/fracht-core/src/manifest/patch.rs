//! `[patch]`, which says where a package comes from for the whole graph, and
//! `[override]`, which replaces every requirement on a package. Only those of
//! the top manifest count: of the package being built, or of the workspace.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, Visitor};

use super::dependency::DependencyTable;
use super::{Dependency, DependencySource, Manifest};
use crate::checksum::Sha256;
use crate::name::{PackageName, RegistryName};
use crate::version::VersionReq;

/// The keys of a `[patch]` entry: those of a dependency that say where it comes from.
const KEYS: &[&str] =
    &["version", "registry", "path", "git", "tag", "rev", "branch", "url", "sha256"];

/// Where a package comes from instead of where its dependents say: a
/// directory, git, an archive, or versions of a named registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    source: DependencySource,
}

impl Patch {
    /// Never a registry dependency without a registry of its own.
    pub fn source(&self) -> &DependencySource {
        &self.source
    }

    /// The patch as the dependency of the top manifest that brings it.
    pub fn dependency(&self) -> Dependency {
        Dependency::new(self.source.clone())
    }

    /// The registry and the versions of it that a patch of that form takes.
    pub fn registry(&self) -> Option<(&RegistryName, &VersionReq)> {
        match &self.source {
            DependencySource::Registry { req, registry: Some(registry) } => Some((registry, req)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PatchError {
    #[error(
        "[patch] names where a package comes from, but this entry is only the version requirement \"{0}\"\n  \
         to replace every requirement on the package, put it under [override]; \
         to take the package from elsewhere, give `path`, `git`, `url`, or `version` with `registry`"
    )]
    NoSource(String),
    #[error(
        "`{key}` has no meaning under [patch]: {reason}\n  \
         a patch only says where a package comes from; remove `{key}`"
    )]
    Refused { key: &'static str, reason: &'static str },
    #[error("{0}")]
    Dependency(#[from] super::dependency::DependencyError),
}

fn refusal(key: &str) -> Option<PatchError> {
    let (key, reason) = match key {
        "optional" => (
            "optional",
            "whether a dependency is optional is up to each package that depends on it",
        ),
        "features" => ("features", "the packages that depend on it choose its features"),
        "default-features" => (
            "default-features",
            "the packages that depend on it choose whether its default feature is on",
        ),
        "workspace" => {
            ("workspace", "[patch] is read from the top manifest only, so there is nothing to take")
        }
        _ => return None,
    };
    Some(PatchError::Refused { key, reason })
}

impl<'de> Deserialize<'de> for Patch {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Forms;
        impl<'de> Visitor<'de> for Forms {
            type Value = Patch;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a table such as { path = \"../dep\" }")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Patch, E> {
                Err(E::custom(PatchError::NoSource(text.to_owned())))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Patch, A::Error> {
                let mut table = DependencyTable {
                    version: None,
                    registry: None,
                    path: None,
                    git: None,
                    tag: None,
                    rev: None,
                    branch: None,
                    url: None,
                    sha256: None,
                    optional: false,
                    features: Vec::new(),
                    default_features: true,
                    workspace: None,
                };
                while let Some(key) = map.next_key::<String>()? {
                    if let Some(refused) = refusal(&key) {
                        return Err(de::Error::custom(refused));
                    }
                    match key.as_str() {
                        "version" => table.version = Some(map.next_value::<VersionReq>()?),
                        "registry" => table.registry = Some(map.next_value::<RegistryName>()?),
                        "path" => table.path = Some(map.next_value::<String>()?),
                        "git" => table.git = Some(map.next_value::<String>()?),
                        "tag" => table.tag = Some(map.next_value::<String>()?),
                        "rev" => table.rev = Some(map.next_value::<String>()?),
                        "branch" => table.branch = Some(map.next_value::<String>()?),
                        "url" => table.url = Some(map.next_value::<String>()?),
                        "sha256" => table.sha256 = Some(map.next_value::<Sha256>()?),
                        other => return Err(de::Error::unknown_field(other, KEYS)),
                    }
                }
                let source = DependencySource::try_from(table)
                    .map_err(|error| de::Error::custom(PatchError::from(error)))?;
                if let DependencySource::Registry { req, registry: None } = &source {
                    return Err(de::Error::custom(PatchError::NoSource(req.to_string())));
                }
                Ok(Patch { source })
            }
        }
        deserializer.deserialize_any(Forms)
    }
}

/// The requirement that replaces every requirement on a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Override(pub VersionReq);

impl<'de> Deserialize<'de> for Override {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Requirement;
        impl<'de> Visitor<'de> for Requirement {
            type Value = Override;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a version requirement such as \"11.0.2\"; [override] replaces the requirements \
                     on a package and names no source, which is what [patch] is for",
                )
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Override, E> {
                text.parse().map(Override).map_err(E::custom)
            }
        }
        deserializer.deserialize_any(Requirement)
    }
}

/// `[patch]` and `[override]` of the top manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replacements {
    pub patches: BTreeMap<PackageName, Patch>,
    pub overrides: BTreeMap<PackageName, VersionReq>,
}

impl Replacements {
    pub fn of(manifest: &Manifest) -> Self {
        Self::new(&manifest.patch, &manifest.overrides)
    }

    pub fn new(
        patches: &BTreeMap<PackageName, Patch>,
        overrides: &BTreeMap<PackageName, Override>,
    ) -> Self {
        Self {
            patches: patches.clone(),
            overrides: overrides.iter().map(|(name, req)| (name.clone(), req.0.clone())).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patches.is_empty() && self.overrides.is_empty()
    }

    /// The tables that a manifest sets, for a member of a workspace, where they are refused.
    pub fn tables(&self) -> Vec<&'static str> {
        let set = [("patch", !self.patches.is_empty()), ("override", !self.overrides.is_empty())];
        set.into_iter().filter(|(_, set)| *set).map(|(table, _)| table).collect()
    }

    /// How `fracht tree` marks a package: ` [patched]`, ` [overridden]`, both or nothing.
    pub fn marks(&self, name: &PackageName) -> String {
        let mut marks = String::new();
        if self.patches.contains_key(name) {
            marks.push_str(" [patched]");
        }
        if self.overrides.contains_key(name) {
            marks.push_str(" [overridden]");
        }
        marks
    }

    /// A warning for every entry that names a package the graph does not have.
    pub fn unused(&self, used: impl Fn(&PackageName) -> bool) -> Vec<String> {
        let patches = self.patches.keys().map(|name| ("patch", name));
        let overrides = self.overrides.keys().map(|name| ("override", name));
        patches
            .chain(overrides)
            .filter(|(_, name)| !used(name))
            .map(|(table, name)| {
                format!(
                    "`{name}` under [{table}] was not used: no package of the graph depends on `{name}`\n  \
                     correct the name, or remove it from [{table}]"
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    fn patch(spec: &str) -> Result<Patch, String> {
        let manifest =
            parse_with(&format!("[patch]\nfmt = {spec}\n")).map_err(|e| e.to_string())?;
        Ok(manifest.patch.into_values().next().unwrap())
    }

    #[test]
    fn a_patch_names_a_source() {
        assert!(matches!(
            patch("{ path = \"../my-fmt\" }").unwrap().source(),
            DependencySource::Path { req: None, .. }
        ));
        let git =
            patch("{ git = \"https://example.com/zlib.git\", tag = \"v1.3.1-fix\" }").unwrap();
        assert!(matches!(git.source(), DependencySource::Git { .. }));
        let digest = "ab".repeat(32);
        let url =
            patch(&format!("{{ url = \"https://e.example/f.tar.gz\", sha256 = \"{digest}\" }}"));
        assert!(matches!(url.unwrap().source(), DependencySource::Url { .. }));
        let named = patch("{ version = \"=10.2.1\", registry = \"company\" }").unwrap();
        let (registry, req) = named.registry().unwrap();
        assert_eq!((registry.as_str(), req.to_string().as_str()), ("company", "=10.2.1"));
        assert!(matches!(
            patch("{ path = \"../f\", version = \"11\" }").unwrap().source(),
            DependencySource::Path { req: Some(_), .. }
        ));
    }

    #[test]
    fn a_patch_without_a_source_points_to_override() {
        for spec in ["\"11.0.2\"", "{ version = \"11.0.2\" }"] {
            let error = patch(spec).unwrap_err();
            assert!(
                error.contains("[patch] names where a package comes from, but this entry is only the version requirement")
                    && error.contains("put it under [override]")
                    && error.contains("line 6"),
                "{spec}: {error}"
            );
        }
    }

    #[test]
    fn keys_that_mean_nothing_for_a_patch_are_refused() {
        for (key, value, reason) in [
            ("optional", "true", "up to each package that depends on it"),
            ("features", "[\"x\"]", "choose its features"),
            ("default-features", "false", "whether its default feature is on"),
            ("workspace", "true", "read from the top manifest only"),
        ] {
            let error = patch(&format!("{{ path = \"../f\", {key} = {value} }}")).unwrap_err();
            assert!(
                error.contains(&format!("`{key}` has no meaning under [patch]: "))
                    && error.contains(reason)
                    && error.contains(&format!("remove `{key}`")),
                "{key}: {error}"
            );
        }
        let error = patch("{ pth = \"../f\" }").unwrap_err();
        assert!(
            error.contains("unknown field `pth`, expected one of `version`, `registry`"),
            "{error}"
        );
        let error = patch("{ path = \"a\", git = \"b\", tag = \"c\" }").unwrap_err();
        assert!(error.contains("exclude each other"), "{error}");
    }

    #[test]
    fn an_override_is_a_requirement_only() {
        let manifest = parse_with("[override]\nfmt = \"11.0.2\"\nzlib = \"=1.3.1\"\n").unwrap();
        let replacements = Replacements::of(&manifest);
        let texts: Vec<String> =
            replacements.overrides.iter().map(|(name, req)| format!("{name} {req}")).collect();
        assert_eq!(texts, ["fmt ^11.0.2", "zlib =1.3.1"]);
        let error = parse_with("[override]\nfmt = { path = \"../f\" }\n").unwrap_err().to_string();
        assert!(error.contains("names no source, which is what [patch] is for"), "{error}");
        let error = parse_with("[override]\nfmt = \"^^1\"\n").unwrap_err().to_string();
        assert!(error.contains("unexpected character"), "{error}");
    }

    #[test]
    fn marks_and_unused_entries() {
        let manifest = parse_with(
            "[patch]\nfmt = { path = \"../f\" }\nzlib = { path = \"../z\" }\n[override]\nfmt = \"11\"\n",
        )
        .unwrap();
        let replacements = Replacements::of(&manifest);
        assert_eq!(replacements.marks(&"fmt".parse().unwrap()), " [patched] [overridden]");
        assert_eq!(replacements.marks(&"spdlog".parse().unwrap()), "");
        assert_eq!(replacements.tables(), ["patch", "override"]);
        let unused = replacements.unused(|name| name.as_str() == "fmt");
        assert_eq!(
            unused,
            ["`zlib` under [patch] was not used: no package of the graph depends on `zlib`\n  \
              correct the name, or remove it from [patch]"]
        );
        assert!(Replacements::default().is_empty());
    }

    #[test]
    fn neither_table_names_the_package_itself() {
        for table in ["patch", "override"] {
            let value = if table == "patch" { "{ path = \".\" }" } else { "\"1\"" };
            let error =
                parse_with(&format!("[{table}]\nhello = {value}\n")).unwrap_err().to_string();
            assert_eq!(
                error,
                format!(
                    "`hello` under [{table}] is this package itself\n  [{table}] is about the packages it depends on; remove the entry"
                )
            );
        }
    }
}
