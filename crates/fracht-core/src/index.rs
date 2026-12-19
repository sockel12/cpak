//! The registry index format, shared by the client, `fracht publish` and the
//! registry server. See docs/content/reference/registry-protocol.md.

use serde::{Deserialize, Serialize};

use crate::checksum::Sha256;
use crate::cxx_std::CxxStd;
use crate::manifest::{Dependency, Manifest};
use crate::name::PackageName;
use crate::settings::DEFAULT_REGISTRY;
use crate::version::{Version, VersionReq};

/// `config.json` at the index root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryConfig {
    /// Download URL with `{name}`, `{version}` and `{sha256}` placeholders.
    pub dl: String,
    /// Base URL of the publish API, for registries that have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
}

impl RegistryConfig {
    pub fn download_url(&self, entry: &IndexEntry) -> String {
        self.dl
            .replace("{name}", entry.name.as_str())
            .replace("{version}", &entry.vers.to_string())
            .replace("{sha256}", entry.sha256.as_str())
    }
}

/// One published version: one line of a package's index file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub name: PackageName,
    pub vers: Version,
    #[serde(rename = "cxx-std")]
    pub cxx_std: CxxStd,
    #[serde(default)]
    pub deps: Vec<IndexDependency>,
    /// Digest of the package archive.
    pub sha256: Sha256,
    #[serde(default)]
    pub yanked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexDependency {
    pub name: PackageName,
    pub req: VersionReq,
    /// Name of another registry; absent means the one this entry is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("line {line} of the index file is invalid: {source}")]
    InvalidLine { line: usize, source: serde_json::Error },
    #[error(
        "dependency `{0}` is not from a registry; a published package may only depend on registry packages"
    )]
    UnpublishableDependency(PackageName),
}

impl IndexEntry {
    pub fn from_manifest(manifest: &Manifest, archive: Sha256) -> Result<Self, IndexError> {
        let deps = manifest
            .dependencies
            .iter()
            .map(|(name, dependency)| match dependency {
                Dependency::Registry { req, registry } => Ok(IndexDependency {
                    name: name.clone(),
                    req: req.clone(),
                    registry: registry.clone(),
                }),
                _ => Err(IndexError::UnpublishableDependency(name.clone())),
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            name: manifest.package.name.clone(),
            vers: manifest.package.version.clone(),
            cxx_std: manifest.package.cxx_std,
            deps,
            sha256: archive,
            yanked: false,
        })
    }

    /// The entry as it is to read in `registry`. A dependency without a
    /// registry of its own comes from `default` for its author, but from
    /// `registry` for whoever reads the line, so it gets the name written out;
    /// a dependency from `registry` itself names none.
    pub fn published_to(mut self, registry: &str) -> Self {
        for dependency in &mut self.deps {
            let source = dependency.registry.take().unwrap_or_else(|| DEFAULT_REGISTRY.to_owned());
            dependency.registry = (source != registry).then_some(source);
        }
        self
    }

    pub fn to_line(&self) -> String {
        // Serializing these plain types cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }
}

pub fn parse_index(text: &str) -> Result<Vec<IndexEntry>, IndexError> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line)
                .map_err(|source| IndexError::InvalidLine { line: index + 1, source })
        })
        .collect()
}

/// Where a package's index file sits below the index root. Short names get
/// their own directories so that no directory grows without bound.
pub fn index_path(name: &PackageName) -> String {
    let name = name.as_str();
    match name.len() {
        1 => format!("1/{name}"),
        2 => format!("2/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    #[test]
    fn index_paths_follow_the_name_length() {
        assert_eq!(index_path(&name("a")), "1/a");
        assert_eq!(index_path(&name("ab")), "2/ab");
        assert_eq!(index_path(&name("fmt")), "3/f/fmt");
        assert_eq!(index_path(&name("spdlog")), "sp/dl/spdlog");
    }

    #[test]
    fn entry_survives_a_round_trip_and_download_url_is_filled_in() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.2.3\"\ncxx-std = \"14\"\n[dependencies]\nfmt = \"10\"\n",
        )
        .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, Sha256::of(b"archive")).unwrap();
        let parsed = parse_index(&format!(
            "{}

",
            entry.to_line()
        ))
        .unwrap();
        assert_eq!(parsed, std::slice::from_ref(&entry));

        let config = RegistryConfig {
            dl: "https://r.example/{name}/{version}/{sha256}.fracht".into(),
            api: None,
        };
        let expected = format!("https://r.example/app/1.2.3/{}.fracht", entry.sha256);
        assert_eq!(config.download_url(&entry), expected);
    }

    #[test]
    fn line_for_another_registry_names_where_each_dependency_comes_from() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n[dependencies]\n\
             fmt = \"10\"\nown = { version = \"1\", registry = \"company\" }\n\
             other = { version = \"2\", registry = \"vendor\" }\n",
        )
        .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, Sha256::of(b"x")).unwrap();
        let registries = |entry: &IndexEntry| -> Vec<Option<String>> {
            entry.deps.iter().map(|dependency| dependency.registry.clone()).collect()
        };

        let company = entry.clone().published_to("company");
        assert_eq!(
            registries(&company),
            [Some("default".to_owned()), Some("vendor".to_owned()), None]
        );
        let default = entry.published_to("default");
        assert_eq!(
            registries(&default),
            [None, Some("vendor".to_owned()), Some("company".to_owned())]
        );
    }

    #[test]
    fn path_dependency_cannot_be_published() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n[dependencies]\nlocal = { path = \"../l\" }\n",
        )
        .unwrap();
        assert!(IndexEntry::from_manifest(&manifest, Sha256::of(b"x")).is_err());
    }

    #[test]
    fn bad_line_is_reported_with_its_number() {
        let error = parse_index("\n{not json}\n").unwrap_err().to_string();
        assert!(error.starts_with("line 2"), "{error}");
    }
}
