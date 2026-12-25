//! The registry index format, shared by the client, `fracht publish` and the
//! registry server. See docs/content/reference/registry-protocol.md.

use serde::{Deserialize, Serialize};

use crate::checksum::Sha256;
use crate::cxx_std::CxxStandard;
#[cfg(test)]
use crate::cxx_std::CxxStd;
use crate::feature::{FeatureSet, Features};
use crate::language;
use crate::layout::{self, Sources};
use crate::manifest::{DependencyKind, DependencySource, Manifest};
use crate::name::{PackageName, RegistryName};
use crate::target::DependencyCfg;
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
    /// The C++ standard the package asks of its dependents; see
    /// [`language::offered_cxx_std`]. None for a library of C.
    #[serde(rename = "cxx-std", default, skip_serializing_if = "Option::is_none")]
    pub cxx_std: Option<CxxStandard>,
    #[serde(default)]
    pub deps: Vec<IndexDependency>,
    /// `[build-dependencies]`: the packages whose programs its
    /// `[[generate]]` steps run.
    #[serde(rename = "build-deps", default, skip_serializing_if = "Vec::is_empty")]
    pub build_deps: Vec<IndexDependency>,
    /// `[features]` as written.
    #[serde(default, skip_serializing_if = "Features::is_empty")]
    pub features: Features,
    /// Digest of the package archive.
    pub sha256: Sha256,
    #[serde(default)]
    pub yanked: bool,
    /// The format of the line; see [`FORMAT`].
    #[serde(default = "first_format", skip_serializing_if = "is_first_format")]
    pub v: u32,
}

/// The newest format of an index line that this fracht understands. A line
/// that needs a reader to know features says `"v": 2`, one with
/// build-dependencies `"v": 3`, one with conditional dependencies `"v": 4`;
/// lines of a newer format are left out, as if the version were not
/// published, before anything else of them is read.
pub const FORMAT: u32 = 4;
/// The format of a line whose reader must know features.
const FEATURES_FORMAT: u32 = 2;
/// The format of a line whose reader must know build-dependencies.
const BUILD_FORMAT: u32 = 3;

/// What is read of every line before its format is known.
#[derive(Deserialize)]
struct Format {
    #[serde(default = "first_format_wide")]
    v: u64,
}

fn first_format_wide() -> u64 {
    first_format().into()
}

/// What a line of a newer format is assumed to keep, to tell its version
/// from another; a line without it is kept but tells nothing.
#[derive(Deserialize)]
struct Release {
    vers: Version,
    sha256: Sha256,
}

/// A line of the index file, read as far as its format allows.
enum Line {
    Known(IndexEntry),
    Newer(Option<Release>),
}

fn read_line(index: usize, line: &str) -> Result<Line, IndexError> {
    let invalid = |source| IndexError::InvalidLine { line: index + 1, source };
    let format: Format = serde_json::from_str(line).map_err(invalid)?;
    if format.v > u64::from(FORMAT) {
        return Ok(Line::Newer(serde_json::from_str(line).ok()));
    }
    serde_json::from_str(line).map(Line::Known).map_err(invalid)
}

/// The non-blank lines of an index file with their numbers, counted from 0.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty())
}

fn first_format() -> u32 {
    1
}

fn is_first_format(v: &u32) -> bool {
    *v == 1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexDependency {
    pub name: PackageName,
    pub req: VersionReq,
    /// Name of another registry; absent means the one this entry is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryName>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    #[serde(default, skip_serializing_if = "FeatureSet::is_empty")]
    pub features: FeatureSet,
    #[serde(rename = "default-features", default = "yes", skip_serializing_if = "is_yes")]
    pub default_features: bool,
    /// The condition of its `[target.'cfg(…)']` table; a line without
    /// it is a dependency on every system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<DependencyCfg>,
}

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

impl IndexDependency {
    /// Whether a reader must know features to read the dependency right.
    fn needs_features(&self) -> bool {
        self.optional || !self.features.is_empty() || !self.default_features
    }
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
    /// `files` are the paths in the package archive.
    pub fn from_manifest(
        manifest: &Manifest,
        files: &[String],
        archive: Sha256,
    ) -> Result<Self, IndexError> {
        let listed = |kind| {
            manifest
                .dependency_entries(kind)
                .map(|entry| match &entry.dependency.source {
                    DependencySource::Registry { req, registry } => Ok(IndexDependency {
                        name: entry.name.clone(),
                        req: req.clone(),
                        registry: registry.clone(),
                        optional: entry.dependency.optional,
                        features: entry.dependency.features.clone(),
                        default_features: entry.dependency.default_features,
                        target: entry.condition.cloned(),
                    }),
                    _ => Err(IndexError::UnpublishableDependency(entry.name.clone())),
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let deps = listed(DependencyKind::Normal)?;
        let build_deps = listed(DependencyKind::Build)?;
        let features = manifest.features.clone();
        let all = || deps.iter().chain(&build_deps);
        let needs_features = !features.is_empty() || all().any(IndexDependency::needs_features);
        // A reader that does not know build-dependencies would build the
        // package without the tools its steps run, and one that does not
        // know conditions would build the dependencies of every system.
        let v = if all().any(|dependency| dependency.target.is_some()) {
            FORMAT
        } else if !build_deps.is_empty() {
            BUILD_FORMAT
        } else if needs_features {
            FEATURES_FORMAT
        } else {
            1
        };
        Ok(Self {
            name: manifest.package.name.clone(),
            vers: manifest.package.version.clone(),
            cxx_std: offered_cxx_std(manifest, files),
            deps,
            build_deps,
            features,
            sha256: archive,
            yanked: false,
            v,
        })
    }

    /// The entry as it is to read in `registry`. A dependency without a
    /// registry of its own comes from `default` for its author, but from
    /// `registry` for whoever reads the line, so it gets the name written out;
    /// a dependency from `registry` itself names none.
    pub fn published_to(mut self, registry: &RegistryName) -> Self {
        for dependency in self.deps.iter_mut().chain(&mut self.build_deps) {
            let source = dependency.registry.take().unwrap_or_else(RegistryName::default_registry);
            dependency.registry = (source != *registry).then_some(source);
        }
        self
    }

    pub fn to_line(&self) -> String {
        // Serializing these plain types cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// A package that was arranged before it was packed arranges the same way
/// again; should that fail, it asks for the standard it names.
fn offered_cxx_std(manifest: &Manifest, files: &[String]) -> Option<CxxStandard> {
    let sources = if manifest.uses_fixed_layout() {
        match layout::arrange(files, &manifest.layout_rules()) {
            Ok(sources) => sources,
            Err(_) => return manifest.package.cxx_std,
        }
    } else {
        Sources::default()
    };
    language::offered_cxx_std(manifest, &sources)
}

/// The versions of an index file in a format this fracht knows. A line of
/// a known format that does not parse fails the whole file: leaving it out
/// would hide a published version without anybody noticing.
pub fn parse_index(text: &str) -> Result<Vec<IndexEntry>, IndexError> {
    let mut entries = Vec::new();
    for (index, line) in lines(text) {
        if let Line::Known(entry) = read_line(index, line)? {
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// An index file as it was written. A change rewrites only the lines it
/// changes, so the others keep keys that this version of fracht does not know,
/// and lines of a newer format stay as and where they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexFile {
    entries: Vec<IndexEntry>,
    /// The line of each entry. Blank lines are dropped.
    lines: Vec<String>,
    newer: Vec<NewerLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NewerLine {
    /// Its place among the lines that are not blank.
    at: usize,
    line: String,
    release: Option<(Version, Sha256)>,
}

impl IndexFile {
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        let mut file = Self::default();
        for (at, (index, line)) in lines(text).enumerate() {
            match read_line(index, line)? {
                Line::Known(entry) => {
                    file.entries.push(entry);
                    file.lines.push(line.to_owned());
                }
                Line::Newer(release) => file.newer.push(NewerLine {
                    at,
                    line: line.to_owned(),
                    release: release.map(|release| (release.vers, release.sha256)),
                }),
            }
        }
        Ok(file)
    }

    /// The versions in a format this fracht knows.
    pub fn entries(&self) -> &[IndexEntry] {
        &self.entries
    }

    pub fn to_text(&self) -> String {
        let mut lines: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        for newer in &self.newer {
            lines.insert(newer.at.min(lines.len()), &newer.line);
        }
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    /// The archive of `version` if a line of a newer format has it.
    fn newer_release(&self, version: &Version) -> Option<&Sha256> {
        self.newer
            .iter()
            .filter_map(|newer| newer.release.as_ref())
            .find_map(|(known, sha256)| is_same_release(known, version).then_some(sha256))
    }

    fn set(&mut self, entries: Vec<IndexEntry>) {
        let mut unused: Vec<Option<(&IndexEntry, String)>> =
            self.entries.iter().zip(self.lines.drain(..)).map(Some).collect();
        let mut lines = Vec::with_capacity(entries.len());
        for entry in &entries {
            let kept = unused
                .iter_mut()
                .find(|old| old.as_ref().is_some_and(|(known, _)| *known == entry))
                .and_then(Option::take);
            lines.push(kept.map_or_else(|| entry.to_line(), |(_, line)| line));
        }
        self.lines = lines;
        self.entries = entries;
    }
}

/// Whether two versions are one release. Build metadata does not tell
/// releases apart (SemVer 2.0, section 10). Case is ignored because on a
/// case-insensitive file system `1.0.0-RC1` and `1.0.0-rc1` would share one
/// archive path.
pub fn is_same_release(a: &Version, b: &Version) -> bool {
    (a.major, a.minor, a.patch) == (b.major, b.minor, b.patch)
        && a.pre.as_str().eq_ignore_ascii_case(b.pre.as_str())
}

/// Whether two names stand for one package: `-` and `_` count as the same,
/// as crates.io treats them.
pub fn is_same_name(a: &PackageName, b: &PackageName) -> bool {
    a.as_str().replace('-', "_") == b.as_str().replace('-', "_")
}

/// One change that `fracht publish` or `fracht yank` makes to an index file
/// on plain storage. Each is applied to the file as it is read just before
/// writing, so that the lines of other writers stay, and checked again after
/// writing, since such storage may let a slower writer replace the file.
#[derive(Clone, Copy, Debug)]
pub enum IndexChange<'a> {
    /// The line of a version whose archive is not uploaded yet, yanked so that
    /// nobody resolves to it; it reserves the version.
    Claim(&'a IndexEntry),
    /// The line in its final form, once the archive is uploaded.
    Complete(&'a IndexEntry),
    /// Takes back a claim whose archive could not be uploaded.
    Withdraw(&'a IndexEntry),
    Yank {
        version: &'a Version,
        yanked: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeState {
    /// The file is as the change wants it.
    Holds,
    /// The change is not or no longer in the file.
    Missing,
    /// The version is in the file with the archive of somebody else.
    Taken {
        sha256: Sha256,
    },
    NoSuchVersion,
}

impl IndexChange<'_> {
    /// Changes `entries`; anything but [`ChangeState::Holds`] leaves them as they were.
    pub fn apply(&self, entries: &mut Vec<IndexEntry>) -> ChangeState {
        let version = self.version();
        let position = entries.iter().position(|known| is_same_release(&known.vers, version));
        match (self, position) {
            (Self::Yank { .. }, None) => ChangeState::NoSuchVersion,
            (Self::Yank { yanked, .. }, Some(at)) => {
                entries[at].yanked = *yanked;
                ChangeState::Holds
            }
            (Self::Withdraw(_), None) => ChangeState::Holds,
            (Self::Claim(mine) | Self::Complete(mine) | Self::Withdraw(mine), Some(at))
                if entries[at].sha256 != mine.sha256 =>
            {
                if matches!(self, Self::Withdraw(_)) {
                    ChangeState::Holds
                } else {
                    ChangeState::Taken { sha256: entries[at].sha256.clone() }
                }
            }
            (Self::Withdraw(_), Some(at)) => {
                entries.remove(at);
                ChangeState::Holds
            }
            (Self::Claim(_), Some(_)) => ChangeState::Holds,
            (Self::Claim(mine), None) => {
                entries.push(IndexEntry { yanked: true, ..(*mine).clone() });
                ChangeState::Holds
            }
            (Self::Complete(mine), Some(at)) => {
                entries[at].yanked = mine.yanked;
                ChangeState::Holds
            }
            (Self::Complete(mine), None) => {
                entries.push((*mine).clone());
                ChangeState::Holds
            }
        }
    }

    /// Changes `file` like [`IndexChange::apply`] changes its entries. A
    /// version that a line of a newer format has is taken.
    pub fn apply_to_file(&self, file: &mut IndexFile) -> ChangeState {
        if let Self::Claim(mine) | Self::Complete(mine) = self
            && let Some(theirs) = file.newer_release(&mine.vers)
        {
            return ChangeState::Taken { sha256: theirs.clone() };
        }
        let mut entries = file.entries.clone();
        let state = self.apply(&mut entries);
        if state == ChangeState::Holds {
            file.set(entries);
        }
        state
    }

    /// Whether `entries`, read back after writing, still show the change.
    pub fn check(&self, entries: &[IndexEntry]) -> ChangeState {
        let mut after = entries.to_vec();
        match self.apply(&mut after) {
            ChangeState::Holds if after == entries => ChangeState::Holds,
            ChangeState::Holds => ChangeState::Missing,
            other => other,
        }
    }

    fn version(&self) -> &Version {
        match self {
            Self::Claim(entry) | Self::Complete(entry) | Self::Withdraw(entry) => &entry.vers,
            Self::Yank { version, .. } => version,
        }
    }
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

    fn line(version: &str, digit: char) -> IndexEntry {
        let text = format!(
            r#"{{"name":"demo","vers":"{version}","cxx-std":"17","deps":[],"sha256":"{}","yanked":false}}"#,
            digit.to_string().repeat(64)
        );
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn a_claim_reserves_the_version_yanked_and_completing_it_releases_it() {
        let (other, mine) = (line("0.1.0", 'a'), line("0.2.0", 'b'));
        let mut entries = vec![other.clone()];
        assert_eq!(IndexChange::Claim(&mine).apply(&mut entries), ChangeState::Holds);
        assert_eq!(entries, [other.clone(), IndexEntry { yanked: true, ..mine.clone() }]);
        assert_eq!(IndexChange::Claim(&mine).check(&entries), ChangeState::Holds);
        assert_eq!(IndexChange::Complete(&mine).check(&entries), ChangeState::Missing);
        assert_eq!(IndexChange::Complete(&mine).apply(&mut entries), ChangeState::Holds);
        assert_eq!(entries, [other.clone(), mine.clone()]);
        assert_eq!(IndexChange::Complete(&mine).check(&entries), ChangeState::Holds);
    }

    #[test]
    fn a_line_that_another_writer_dropped_is_missing_and_put_back() {
        let (other, mine) = (line("0.1.0", 'a'), line("0.2.0", 'b'));
        let dropped = vec![other.clone()];
        assert_eq!(IndexChange::Complete(&mine).check(&dropped), ChangeState::Missing);
        let mut entries = dropped;
        assert_eq!(IndexChange::Complete(&mine).apply(&mut entries), ChangeState::Holds);
        assert_eq!(entries, [other, mine]);
    }

    #[test]
    fn the_same_version_with_another_archive_is_taken_and_left_alone() {
        let (theirs, mine) = (line("0.2.0", 'a'), line("0.2.0", 'b'));
        let mut entries = vec![theirs.clone()];
        let taken = ChangeState::Taken { sha256: theirs.sha256.clone() };
        assert_eq!(IndexChange::Claim(&mine).apply(&mut entries), taken);
        assert_eq!(IndexChange::Complete(&mine).check(&entries), taken);
        assert_eq!(IndexChange::Withdraw(&mine).apply(&mut entries), ChangeState::Holds);
        assert_eq!(entries, [theirs]);
    }

    #[test]
    fn withdrawing_removes_only_the_own_claim() {
        let mine = line("0.2.0", 'b');
        let mut entries = Vec::new();
        IndexChange::Claim(&mine).apply(&mut entries);
        assert_eq!(IndexChange::Withdraw(&mine).check(&entries), ChangeState::Missing);
        assert_eq!(IndexChange::Withdraw(&mine).apply(&mut entries), ChangeState::Holds);
        assert!(entries.is_empty());
    }

    #[test]
    fn a_yank_changes_one_flag_and_needs_the_version() {
        let (first, second) = (line("0.1.0", 'a'), line("0.2.0", 'b'));
        let mut entries = vec![first.clone(), second.clone()];
        let version = second.vers.clone();
        let yank = IndexChange::Yank { version: &version, yanked: true };
        assert_eq!(yank.check(&entries), ChangeState::Missing);
        assert_eq!(yank.apply(&mut entries), ChangeState::Holds);
        assert_eq!(entries, [first.clone(), IndexEntry { yanked: true, ..second }]);
        assert_eq!(yank.check(&entries), ChangeState::Holds);
        assert_eq!(yank.check(&[first]), ChangeState::NoSuchVersion);
    }

    #[test]
    fn build_metadata_and_case_do_not_make_another_release() {
        let version = |text: &str| -> Version { text.parse().unwrap() };
        assert!(is_same_release(&version("1.0.0"), &version("1.0.0+build.2")));
        assert!(is_same_release(&version("1.0.0-rc1+a"), &version("1.0.0-RC1+b")));
        assert!(!is_same_release(&version("1.0.0-rc1"), &version("1.0.0")));
        assert!(!is_same_release(&version("1.0.0"), &version("1.0.1")));
    }

    #[test]
    fn dash_and_underscore_make_no_other_name() {
        assert!(is_same_name(&name("my-lib_x"), &name("my_lib-x")));
        assert!(is_same_name(&name("ab"), &name("ab")));
        assert!(!is_same_name(&name("ab-c"), &name("abc")));
    }

    #[test]
    fn a_version_with_other_build_metadata_is_the_same_version() {
        let theirs = line("1.0.0+a", 'a');
        let mine = line("1.0.0+b", 'b');
        let mut entries = vec![theirs.clone()];
        let taken = ChangeState::Taken { sha256: theirs.sha256.clone() };
        assert_eq!(IndexChange::Claim(&mine).apply(&mut entries), taken);
        let version = "1.0.0".parse().unwrap();
        let yank = IndexChange::Yank { version: &version, yanked: true };
        assert_eq!(yank.apply(&mut entries), ChangeState::Holds);
        assert_eq!(entries, [IndexEntry { yanked: true, ..theirs }]);
    }

    #[test]
    fn a_change_rewrites_only_the_lines_it_changes() {
        let (old, mine) = (line("0.9.0", 'a'), line("1.0.0", 'b'));
        let unknown_key = old.to_line().replace("}", ",\"future-key\":1}");
        let text = format!("{unknown_key}\n\n{}\n", mine.to_line());
        let mut file = IndexFile::parse(&text).unwrap();
        assert_eq!(file.entries(), [old, mine.clone()]);

        let version = mine.vers.clone();
        let yank = IndexChange::Yank { version: &version, yanked: true };
        assert_eq!(yank.apply_to_file(&mut file), ChangeState::Holds);
        let yanked = IndexEntry { yanked: true, ..mine.clone() };
        assert_eq!(file.to_text(), format!("{unknown_key}\n{}\n", yanked.to_line()));

        let other = line("1.1.0", 'c');
        let taken = IndexChange::Complete(&IndexEntry { sha256: other.sha256.clone(), ..mine });
        let before = file.clone();
        assert!(matches!(taken.apply_to_file(&mut file), ChangeState::Taken { .. }));
        assert_eq!(file, before);
        assert_eq!(IndexChange::Complete(&other).apply_to_file(&mut file), ChangeState::Holds);
        assert!(file.to_text().starts_with(&unknown_key));
        assert!(file.to_text().ends_with(&format!("{}\n", other.to_line())));
        assert_eq!(IndexFile::parse("").unwrap().to_text(), "");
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
        let entry = IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"archive")).unwrap();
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
    fn features_and_optional_dependencies_are_written_where_set_and_marked_as_a_newer_format() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n\
             [features]\ndefault = [\"fast\"]\nfast = [\"zip/simd\"]\ntls = [\"dep:ssl\"]\n\
             [dependencies]\nzip = { version = \"1\", features = [\"x\"], default-features = false }\n\
             ssl = { version = \"3\", optional = true }\nfmt = \"10\"\n",
        )
        .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"x")).unwrap();
        let line = entry.to_line();
        for expected in [
            r#""features":{"default":["fast"],"fast":["zip/simd"],"tls":["dep:ssl"]}"#,
            r#"{"name":"fmt","req":"^10"}"#,
            r#"{"name":"ssl","req":"^3","optional":true}"#,
            r#"{"name":"zip","req":"^1","features":["x"],"default-features":false}"#,
            r#""v":2"#,
        ] {
            assert!(line.contains(expected), "{expected} in {line}");
        }
        assert_eq!(parse_index(&line).unwrap(), [entry]);

        let plain = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\n[dependencies]\nfmt = \"10\"\n",
        )
        .unwrap();
        let line = IndexEntry::from_manifest(&plain, &[], Sha256::of(b"x")).unwrap().to_line();
        assert!(!line.contains("features") && !line.contains("\"v\""), "{line}");
    }

    #[test]
    fn build_dependencies_are_written_and_mark_the_line_as_a_format_older_clients_pass_over() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n\
             [build-dependencies]\nschemac = { version = \"1.4\", registry = \"tools\" }\n",
        )
        .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"x")).unwrap();
        let line = entry.to_line();
        for expected in
            [r#""build-deps":[{"name":"schemac","req":"^1.4","registry":"tools"}]"#, r#""v":3"#]
        {
            assert!(line.contains(expected), "{expected} in {line}");
        }
        assert_eq!(parse_index(&line).unwrap(), std::slice::from_ref(&entry));
        let published = entry.published_to(&"tools".parse().unwrap());
        assert_eq!(published.build_deps[0].registry, None);

        // What fracht 0.6, which knows formats up to 2, does with such a line.
        let format: Format = serde_json::from_str(&line).unwrap();
        assert!(format.v > 2, "a reader of format 2 leaves the line out");

        let path = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\n\
             [build-dependencies]\nschemac = { path = \"../schemac\" }\n",
        )
        .unwrap();
        let error = IndexEntry::from_manifest(&path, &[], Sha256::of(b"x")).unwrap_err();
        assert!(
            error.to_string().starts_with("dependency `schemac` is not from a registry"),
            "{error}"
        );
    }

    #[test]
    fn a_conditional_dependency_carries_its_condition_and_marks_a_newer_format() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n\
             [dependencies]\nfmt = \"10\"\n\
             [target.'cfg(unix)'.dependencies]\nfmt = { version = \"10\", features = [\"posix\"] }\n\
             [target.'cfg(os = \"windows\")'.build-dependencies]\nrc = \"1\"\n\
             [target.'cfg(windows)'.dev-dependencies]\nmock = \"1\"\n",
        )
        .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"x")).unwrap();
        let line = entry.to_line();
        for expected in [
            r#"{"name":"fmt","req":"^10"}"#,
            r#"{"name":"fmt","req":"^10","features":["posix"],"target":"cfg(unix)"}"#,
            r#""build-deps":[{"name":"rc","req":"^1","target":"cfg(os = \"windows\")"}]"#,
            r#""v":4"#,
        ] {
            assert!(line.contains(expected), "{expected} in {line}");
        }
        assert!(!line.contains("mock"), "{line}");
        let parsed = parse_index(&line).unwrap();
        assert_eq!(parsed, std::slice::from_ref(&entry));
        let conditions: Vec<Option<String>> =
            parsed[0].deps.iter().map(|dep| dep.target.as_ref().map(ToString::to_string)).collect();
        assert_eq!(conditions, [None, Some("cfg(unix)".to_owned())]);

        // fracht 0.6 knows formats up to 2 and 0.7 before this one up to 3.
        let format: Format = serde_json::from_str(&line).unwrap();
        assert!(format.v > u64::from(BUILD_FORMAT), "an older reader leaves the line out");

        let old = r#"{"name":"app","vers":"1.0.0","deps":[{"name":"fmt","req":"^10"}],"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","v":3}"#;
        assert_eq!(parse_index(old).unwrap()[0].deps[0].target, None);
        let refused =
            old.replace(r#""req":"^10""#, r#""req":"^10","target":"cfg(feature = \"x\")""#);
        let refused = refused.replace(r#""v":3"#, r#""v":4"#);
        assert!(parse_index(&refused).is_err(), "{refused}");
    }

    #[test]
    fn line_for_another_registry_names_where_each_dependency_comes_from() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n[dependencies]\n\
             fmt = \"10\"\nown = { version = \"1\", registry = \"company\" }\n\
             other = { version = \"2\", registry = \"vendor\" }\n",
        )
        .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"x")).unwrap();
        let registries = |entry: &IndexEntry| -> Vec<Option<String>> {
            entry
                .deps
                .iter()
                .map(|dependency| dependency.registry.clone().map(String::from))
                .collect()
        };

        let company = entry.clone().published_to(&"company".parse().unwrap());
        assert_eq!(
            registries(&company),
            [Some("default".to_owned()), Some("vendor".to_owned()), None]
        );
        let default = entry.published_to(&RegistryName::default_registry());
        assert_eq!(
            registries(&default),
            [None, Some("vendor".to_owned()), Some("company".to_owned())]
        );
    }

    #[test]
    fn c_library_whose_only_cxx_is_its_tests_asks_for_no_cxx_standard() {
        let manifest = Manifest::parse(
            "[package]\nname = \"z\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\nc-std = \"99\"\n",
        )
        .unwrap();
        let entry = |files: &[&str]| {
            let files: Vec<String> = files.iter().map(|&file| file.to_owned()).collect();
            IndexEntry::from_manifest(&manifest, &files, Sha256::of(b"x")).unwrap()
        };
        let c = entry(&["Fracht.toml", "include/z.h", "src/z.c", "tests/z_test.cpp"]);
        assert_eq!(c.cxx_std, None);
        assert!(!c.to_line().contains("cxx-std"), "{}", c.to_line());
        assert_eq!(parse_index(&c.to_line()).unwrap(), [c]);
        let cxx = entry(&["Fracht.toml", "include/z.h", "src/z.c", "src/z.cpp"]);
        assert_eq!(cxx.cxx_std, Some(CxxStd::Cxx17.into()));
        assert_eq!(entry(&["Fracht.toml", "include/z.h"]).cxx_std, Some(CxxStd::Cxx17.into()));
    }

    #[test]
    fn gnu_dialect_is_kept_as_written_and_compared_by_level() {
        let manifest =
            Manifest::parse("[package]\nname = \"g\"\nversion = \"1.0.0\"\ncxx-std = \"gnu17\"\n")
                .unwrap();
        let entry = IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"x")).unwrap();
        assert!(entry.to_line().contains("\"cxx-std\":\"gnu17\""), "{}", entry.to_line());
        let parsed = parse_index(&entry.to_line()).unwrap();
        assert_eq!(parsed, std::slice::from_ref(&entry));
        let level = entry.cxx_std.map(|std| std.level);
        assert_eq!(level, Some(CxxStd::Cxx17));
        assert!(crate::resolve::fits(level, Some(CxxStd::Cxx17)));
        assert!(!crate::resolve::fits(level, Some(CxxStd::Cxx14)));
    }

    #[test]
    fn path_dependency_cannot_be_published() {
        let manifest = Manifest::parse(
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n[dependencies]\nlocal = { path = \"../l\" }\n",
        )
        .unwrap();
        assert!(IndexEntry::from_manifest(&manifest, &[], Sha256::of(b"x")).is_err());
    }

    /// A line as a format after this one might write it: `deps` changed shape.
    fn newer_line(version: &str) -> String {
        format!(
            r#"{{"name":"demo","vers":"{version}","deps":{{"zlib":"^1"}},"sha256":"{}","v":5}}"#,
            "c".repeat(64)
        )
    }

    #[test]
    fn a_line_of_a_newer_format_is_left_out_unread() {
        let old = line("0.9.0", 'a');
        let text = format!("{}\n{}\n", newer_line("1.0.0"), old.to_line());
        assert_eq!(parse_index(&text).unwrap(), std::slice::from_ref(&old));
        assert_eq!(IndexFile::parse(&text).unwrap().entries(), [old]);
        let unreadable = format!("{}\n", newer_line("1.0.0").replace("\"v\":5", "\"v\":\"5\""));
        assert!(parse_index(&unreadable).is_err());
    }

    #[test]
    fn a_line_of_a_newer_format_stays_as_it_is_and_keeps_its_version() {
        let (first, last) = (line("0.8.0", 'a'), line("0.9.0", 'b'));
        let newer = newer_line("1.0.0");
        let text = format!("{}\n{newer}\n{}\n", first.to_line(), last.to_line());
        let mut file = IndexFile::parse(&text).unwrap();

        let version = first.vers.clone();
        let yank = IndexChange::Yank { version: &version, yanked: true };
        assert_eq!(yank.apply_to_file(&mut file), ChangeState::Holds);
        let yanked = IndexEntry { yanked: true, ..first };
        assert_eq!(file.to_text(), format!("{}\n{newer}\n{}\n", yanked.to_line(), last.to_line()));

        let mine = line("1.0.0", 'd');
        let taken = ChangeState::Taken { sha256: "c".repeat(64).parse().unwrap() };
        assert_eq!(IndexChange::Claim(&mine).apply_to_file(&mut file), taken);
        assert_eq!(IndexChange::Complete(&mine).apply_to_file(&mut file), taken);
        let added = line("1.1.0", 'e');
        assert_eq!(IndexChange::Complete(&added).apply_to_file(&mut file), ChangeState::Holds);
        assert_eq!(
            file.to_text(),
            format!("{}\n{newer}\n{}\n{}\n", yanked.to_line(), last.to_line(), added.to_line())
        );
    }

    #[test]
    fn a_line_whose_dependency_names_an_invalid_registry_is_invalid() {
        let line = format!(
            "{{\"name\":\"a\",\"vers\":\"1.0.0\",\"sha256\":\"{}\",\
             \"deps\":[{{\"name\":\"b\",\"req\":\"^1\",\"registry\":\"../x\"}}]}}\n",
            "a".repeat(64)
        );
        let error = parse_index(&line).unwrap_err().to_string();
        assert!(
            error.contains("line 1") && error.contains("invalid registry name `../x`"),
            "{error}"
        );
    }

    #[test]
    fn bad_line_is_reported_with_its_number() {
        let error = parse_index("\n{not json}\n").unwrap_err().to_string();
        assert!(error.starts_with("line 2"), "{error}");
    }
}
