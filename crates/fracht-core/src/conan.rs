//! `[conan]`: the root package has Conan install libraries and uses the
//! `.pc` files Conan generates for them. What differs between the major
//! versions of Conan is in one [`Dialect`] per version.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::checksum::Sha256;
use crate::path::RelativePath;
use crate::script_env::Sourcing;
use crate::version::Version;

/// The program that is run unless the variable names another.
pub const PROGRAM: &str = "conan";
/// Written into the output directory after an install that succeeded.
pub const RECORD_FILE: &str = "fracht-install.json";
/// The file that Conan's `VirtualRunEnv` generator writes into the
/// directory of the generated files, wherever a layout puts that.
const GENERATORS_MARKER: &str = "conanrun.sh";
/// The profile Conan takes when none is given.
const DEFAULT_PROFILE: &str = "default";
/// Next to the conanfile, Conan's own lockfile.
const LOCKFILE: &str = "conan.lock";
/// The most profile files followed from the profiles of one install, so
/// that a cycle that spells its path anew each time ends.
const MAX_PROFILE_FILES: usize = 256;

/// The `[conan]` table.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawTable")]
pub struct ConanTable {
    /// A `conanfile.txt` or `conanfile.py`, relative to the package root.
    pub conanfile: RelativePath,
    /// The profile of the machine the program runs on, by name or path,
    /// passed to Conan as it is written.
    pub profile: Option<ProfileName>,
    /// The profile of the machine that builds; `profile` if it is not written.
    pub build_profile: Option<ProfileName>,
}

impl ConanTable {
    /// The table as it reads on a target where `over` applies: a profile
    /// that `over` names replaces the unconditional one.
    pub fn with(&self, over: &TargetConan) -> Self {
        Self {
            conanfile: self.conanfile.clone(),
            profile: over.profile.clone().or_else(|| self.profile.clone()),
            build_profile: over.build_profile.clone().or_else(|| self.build_profile.clone()),
        }
    }
}

/// The keys of `[target.'cfg(…)'.conan]`: only the profiles can differ by system.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetConan {
    pub profile: Option<ProfileName>,
    pub build_profile: Option<ProfileName>,
}

impl TargetConan {
    pub fn is_empty(&self) -> bool {
        self.profile.is_none() && self.build_profile.is_none()
    }

    /// Adds what `later` names, which replaces what this names.
    pub fn extend(&mut self, later: &Self) {
        if later.profile.is_some() {
            self.profile.clone_from(&later.profile);
        }
        if later.build_profile.is_some() {
            self.build_profile.clone_from(&later.build_profile);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct RawTable {
    conanfile: RelativePath,
    profile: Option<String>,
    build_profile: Option<String>,
}

impl TryFrom<RawTable> for ConanTable {
    type Error = EmptyProfile;

    fn try_from(raw: RawTable) -> Result<Self, Self::Error> {
        let named = |value: Option<String>, what: &'static str, key: &'static str| {
            value.map(|name| ProfileName::parse(name, what, key)).transpose()
        };
        Ok(Self {
            conanfile: raw.conanfile,
            profile: named(raw.profile, "profile", "profile")?,
            build_profile: named(raw.build_profile, "build profile", "build-profile")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct ProfileName(String);

impl ProfileName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(name: String, what: &'static str, key: &'static str) -> Result<Self, EmptyProfile> {
        if name.trim().is_empty() {
            return Err(EmptyProfile { what, key });
        }
        Ok(Self(name))
    }
}

/// A profile name that is empty; `what` and `key` say which of the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "an empty {what} names nothing; \
     write the name of a Conan profile, such as \"default\", or leave `{key}` out"
)]
pub struct EmptyProfile {
    what: &'static str,
    key: &'static str,
}

impl TryFrom<String> for ProfileName {
    type Error = EmptyProfile;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        Self::parse(name, "profile", "profile")
    }
}

/// How one major version of Conan is driven.
#[derive(Debug, PartialEq, Eq)]
pub struct Dialect {
    pub major: u64,
    /// The option that names the directory Conan keeps what it learnt of the install in.
    output_option: &'static str,
    /// An option, and the first version that knows it, that roots the
    /// folders of a conanfile's `layout()`. Conan 1 without it puts the
    /// generated files of such a conanfile into the package's source tree,
    /// not below `output_option`'s directory.
    layout_root: Option<(&'static str, (u64, u64))>,
    /// Added on the command line, so that the conanfile can stay as it is:
    /// first the one that writes `.pc` files, then those of the run
    /// environment, then the one of the build environment.
    generators: &'static [&'static str],
    /// The files of the run environment, sourced in this order.
    run_scripts: &'static [(&'static str, Sourcing)],
    /// The files of the build environment: the programs of `tool_requires`
    /// and what their recipes set for building.
    build_scripts: &'static [(&'static str, Sourcing)],
    /// Where the profiles are: the variable naming Conan's home, the home
    /// below the user's home directory if it is not set, and the profiles
    /// directory below that home.
    home_variable: &'static str,
    home_in_user_home: &'static str,
    profiles_in_home: &'static str,
    /// The first version that takes `-pr:b` and `-pr:h`.
    build_profile_since: (u64, u64),
    /// Whether the single `-pr` of this version is the profile of both
    /// machines, so that `profile` alone needs no `-pr:b`. Conan 1's
    /// two-profile mode, which `-pr:b` switches on, handles the build
    /// requirements of recipes in another way.
    one_profile_covers_both: bool,
}

const DIALECTS: [Dialect; 2] = [
    Dialect {
        major: 1,
        output_option: "-if",
        layout_root: Some(("-of", (1, 45))),
        // `virtualenv` holds what recipes set with `env_info`, the way of
        // Conan 1 recipes; `VirtualRunEnv` what they set with `runenv_info`
        // and the library and program directories. The legacy
        // `virtualbuildenv` holds compiler flags, not the programs of
        // `tool_requires`; `VirtualBuildEnv` holds those.
        generators: &["pkg_config", "virtualenv", "VirtualRunEnv", "VirtualBuildEnv"],
        run_scripts: &[
            ("environment.sh.env", Sourcing::ExportingAssignments),
            ("conanrun.sh", Sourcing::AsItIs),
        ],
        build_scripts: &[("conanbuild.sh", Sourcing::AsItIs)],
        home_variable: "CONAN_USER_HOME",
        home_in_user_home: "",
        profiles_in_home: ".conan/profiles",
        build_profile_since: (1, 24),
        one_profile_covers_both: true,
    },
    Dialect {
        major: 2,
        output_option: "-of",
        layout_root: None,
        generators: &["PkgConfigDeps", "VirtualRunEnv", "VirtualBuildEnv"],
        run_scripts: &[("conanrun.sh", Sourcing::AsItIs)],
        build_scripts: &[("conanbuild.sh", Sourcing::AsItIs)],
        home_variable: "CONAN_HOME",
        home_in_user_home: ".conan2",
        profiles_in_home: "profiles",
        build_profile_since: (2, 0),
        one_profile_covers_both: false,
    },
];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "{} is Conan {version}, which fracht cannot drive\n  \
     fracht drives Conan {}; install one of them, or set CONAN to one",
    program.display(), supported()
)]
pub struct UnsupportedVersion {
    pub program: PathBuf,
    pub version: Version,
}

/// The major versions fracht drives, as a sentence names them.
pub fn supported() -> String {
    let majors: Vec<String> =
        DIALECTS.iter().map(|dialect| format!("{}.x", dialect.major)).collect();
    match majors.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => majors.concat(),
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "`build-profile` under [conan] needs Conan {since} or newer, and {} is Conan {version}\n  \
     older Conan 1 has one profile for both machines; upgrade Conan, or leave `build-profile` out \
     and let `profile` describe both",
    program.display()
)]
pub struct BuildProfileUnsupported {
    pub program: PathBuf,
    pub version: Version,
    pub since: String,
}

impl Dialect {
    pub fn of(program: &Path, version: &Version) -> Result<&'static Self, UnsupportedVersion> {
        DIALECTS.iter().find(|dialect| dialect.major == version.major).ok_or_else(|| {
            UnsupportedVersion { program: program.to_owned(), version: version.clone() }
        })
    }

    /// The arguments of `conan install`, run in the package root. `conan`
    /// is the program and `version` its version, for the error of a Conan
    /// that does not know a build profile.
    pub fn install_args(
        &self,
        table: &ConanTable,
        output_dir: &Path,
        conan: (&Path, &Version),
    ) -> Result<Vec<String>, BuildProfileUnsupported> {
        let mut args = vec![
            "install".to_owned(),
            table.conanfile.as_str().to_owned(),
            self.output_option.to_owned(),
            output_dir.to_string_lossy().into_owned(),
        ];
        if let Some((option, since)) = self.layout_root
            && (conan.1.major, conan.1.minor) >= since
        {
            args.extend([option.to_owned(), output_dir.to_string_lossy().into_owned()]);
        }
        for generator in self.generators {
            args.extend(["-g".to_owned(), (*generator).to_owned()]);
        }
        args.extend(self.profile_args(table, conan)?);
        Ok(args)
    }

    fn profile_args(
        &self,
        table: &ConanTable,
        (program, version): (&Path, &Version),
    ) -> Result<Vec<String>, BuildProfileUnsupported> {
        let option =
            |flag: &str, profile: &ProfileName| [flag.to_owned(), profile.as_str().to_owned()];
        let (host, build) = (table.profile.as_ref(), table.build_profile.as_ref());
        if build.is_some() && (version.major, version.minor) < self.build_profile_since {
            let (major, minor) = self.build_profile_since;
            return Err(BuildProfileUnsupported {
                program: program.to_owned(),
                version: version.clone(),
                since: format!("{major}.{minor}"),
            });
        }
        Ok(match (host, build) {
            (None, None) => Vec::new(),
            (Some(host), None) if self.one_profile_covers_both => option("-pr", host).to_vec(),
            (Some(host), None) => [option("-pr:h", host), option("-pr:b", host)].concat(),
            (None, Some(build)) => option("-pr:b", build).to_vec(),
            (Some(host), Some(build)) => [option("-pr:h", host), option("-pr:b", build)].concat(),
        })
    }

    /// The files of the run environment that `generators_dir` holds, in the
    /// order they are sourced; `exists` says whether there is such a file.
    pub fn run_scripts(
        &self,
        generators_dir: &Path,
        exists: impl FnMut(&Path) -> bool,
    ) -> Vec<(PathBuf, Sourcing)> {
        existing(self.run_scripts, generators_dir, exists)
    }

    /// The files of the build environment that `generators_dir` holds, in
    /// the order they are sourced.
    pub fn build_scripts(
        &self,
        generators_dir: &Path,
        exists: impl FnMut(&Path) -> bool,
    ) -> Vec<(PathBuf, Sourcing)> {
        existing(self.build_scripts, generators_dir, exists)
    }

    /// The files Conan may read as the profile: the one named, relative to
    /// `root`, then the one of that name in Conan's profiles directory.
    /// `var` reads the environment and `user_home` is the user's home directory.
    pub fn profile_files(
        &self,
        profile: Option<&ProfileName>,
        root: &Path,
        var: impl Fn(&str) -> Option<String>,
        user_home: Option<&Path>,
    ) -> Vec<PathBuf> {
        let name = profile.map_or(DEFAULT_PROFILE, ProfileName::as_str);
        if Path::new(name).is_absolute() {
            return vec![PathBuf::from(name)];
        }
        let in_home = self.profiles_dir(var, user_home).map(|dir| dir.join(name));
        let named = profile.map(|_| root.join(name));
        named.into_iter().chain(in_home).collect()
    }

    /// Where Conan keeps its named profiles.
    pub fn profiles_dir(
        &self,
        var: impl Fn(&str) -> Option<String>,
        user_home: Option<&Path>,
    ) -> Option<PathBuf> {
        let home = match var(self.home_variable).filter(|value| !value.is_empty()) {
            Some(home) => Some(PathBuf::from(home)),
            None => user_home.map(|home| home.join(self.home_in_user_home)),
        };
        home.map(|home| home.join(self.profiles_in_home))
    }
}

/// The names in the `include(…)` statements of a profile, which Conan reads
/// from the lines before its first `[section]`, in both major versions. An
/// include that holds a Jinja expression (`{{`, `{%`) or a Conan 1 variable
/// (`$NAME`) is left out: what it names is known only to Conan, which
/// evaluates it.
pub fn profile_includes(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            break;
        }
        let name = line.strip_prefix("include(").and_then(|rest| rest.strip_suffix(')'));
        if let Some(name) = name.map(str::trim)
            && !name.is_empty()
            && !["$", "{{", "{%"].iter().any(|mark| name.contains(mark))
        {
            names.push(name.to_owned());
        }
    }
    names
}

/// The files Conan may read for an include in the profile `from`: the
/// name itself if it is an absolute path; below the including file's
/// directory if it starts with `./` or `..`; otherwise in `profiles_dir`
/// first, then below the including file's directory.
fn include_files(name: &str, from: &Path, profiles_dir: Option<&Path>) -> Vec<PathBuf> {
    if Path::new(name).is_absolute() {
        return vec![PathBuf::from(name)];
    }
    let beside = from.parent().map(|dir| dir.join(name).components().collect::<PathBuf>());
    if name.starts_with("./") || name.starts_with(".\\") || name.starts_with("..") {
        return beside.into_iter().collect();
    }
    profiles_dir.map(|dir| dir.join(name)).into_iter().chain(beside).collect()
}

/// `roots` and, after each, the files it includes, and theirs, each file
/// once, in the order a depth-first walk meets them. A file that is not
/// there, or that `read` cannot give, has no includes but stays listed, so
/// that it counts when it appears. A cycle ends where it comes back, and at
/// most [`MAX_PROFILE_FILES`] files are listed.
pub fn profile_closure(
    roots: &[PathBuf],
    profiles_dir: Option<&Path>,
    mut read: impl FnMut(&Path) -> Option<String>,
) -> Vec<PathBuf> {
    fn visit(
        file: &Path,
        profiles_dir: Option<&Path>,
        read: &mut impl FnMut(&Path) -> Option<String>,
        found: &mut Vec<PathBuf>,
    ) {
        if found.len() >= MAX_PROFILE_FILES || found.iter().any(|seen| seen == file) {
            return;
        }
        found.push(file.to_owned());
        let Some(text) = read(file) else { return };
        for name in profile_includes(&text) {
            for candidate in include_files(&name, file, profiles_dir) {
                visit(&candidate, profiles_dir, read, found);
            }
        }
    }
    let mut found = Vec::new();
    for root in roots {
        visit(root, profiles_dir, &mut read, &mut found);
    }
    found
}

fn existing(
    scripts: &[(&str, Sourcing)],
    generators_dir: &Path,
    mut exists: impl FnMut(&Path) -> bool,
) -> Vec<(PathBuf, Sourcing)> {
    scripts
        .iter()
        .map(|(file, sourcing)| (generators_dir.join(file), *sourcing))
        .filter(|(path, _)| exists(path))
        .collect()
}

/// Where the generated files are: the directory with the marker file of
/// the run environment, which a conanfile's `layout()` can move below the
/// output directory, else the output directory. `dirs` are the output
/// directory and those below it, shallow ones first.
pub fn generators_dir(
    output_dir: &Path,
    dirs: &[PathBuf],
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    let marked = dirs.iter().find(|dir| exists(&dir.join(GENERATORS_MARKER)));
    marked.cloned().unwrap_or_else(|| output_dir.to_owned())
}

/// The lockfile Conan may read next to the conanfile.
pub fn lockfile(root: &Path, table: &ConanTable) -> PathBuf {
    let conanfile = root.join(table.conanfile.as_str());
    conanfile.parent().unwrap_or(root).join(LOCKFILE)
}

/// What an install was made from. An install is current while the record
/// it left is equal to the one made now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub conan: Version,
    pub program: PathBuf,
    pub args: Vec<String>,
    /// The files Conan reads, each with its digest, or none if it is not there.
    pub inputs: Vec<(PathBuf, Option<Sha256>)>,
}

impl Record {
    pub fn render(&self) -> String {
        // Versions, paths, strings and digests always serialize.
        let json = serde_json::to_string_pretty(self).unwrap_or_default();
        format!("{json}\n")
    }

    /// `None` for a record that is not readable, as after a change of its form.
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// Kept in fracht's home, outside the project, after fracht's own
/// `conan install` succeeded: a checkout can bring an install record and
/// scripts, but not this. The scripts of an install are sourced only while
/// they are the ones it lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Proof {
    /// The output directory, canonical.
    pub output_dir: PathBuf,
    /// The digest of the record that the install left there.
    pub record: Sha256,
    /// Where Conan generated its files, below `output_dir`.
    pub generators_dir: PathBuf,
    /// Every script in `generators_dir`, with its digest: those fracht
    /// sources and those they source in turn.
    pub scripts: Vec<(PathBuf, Sha256)>,
}

impl Proof {
    /// The name of the file holding the proof for `output_dir`, canonical.
    pub fn file_name(output_dir: &Path) -> String {
        format!("{}.json", Sha256::of(output_dir.as_os_str().as_encoded_bytes()))
    }

    pub fn render(&self) -> String {
        // Paths, digests and lists of them always serialize.
        let json = serde_json::to_string_pretty(self).unwrap_or_default();
        format!("{json}\n")
    }

    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// Whether the install in `output_dir` that left a record with the
    /// digest `record` is the one proven. `digest` reads a script as it is now.
    pub fn proves(
        &self,
        output_dir: &Path,
        record: &Sha256,
        mut digest: impl FnMut(&Path) -> Option<Sha256>,
    ) -> bool {
        self.output_dir == output_dir
            && self.record == *record
            && self.generators_dir.starts_with(output_dir)
            && self.scripts.iter().all(|(path, expected)| {
                path.parent() == Some(self.generators_dir.as_path())
                    && digest(path).as_ref() == Some(expected)
            })
    }

    pub fn lists(&self, script: &Path) -> bool {
        self.scripts.iter().any(|(path, _)| path == script)
    }
}

/// Whether a file Conan generated is a script that the run or build
/// environment may source. The `deactivate` scripts are left out: sourcing
/// the others writes them anew.
pub fn is_script(name: &str) -> bool {
    (name.ends_with(".sh") || name.ends_with(".sh.env")) && !name.starts_with("deactivate")
}

impl fmt::Display for ConanTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.conanfile.as_str())?;
        match (&self.profile, &self.build_profile) {
            (Some(profile), Some(build)) => {
                write!(f, " with profile {} and build profile {}", profile.as_str(), build.as_str())
            }
            (Some(profile), None) => write!(f, " with profile {}", profile.as_str()),
            (None, Some(build)) => write!(f, " with build profile {}", build.as_str()),
            (None, None) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(profile: Option<&str>) -> ConanTable {
        profiles(profile, None)
    }

    fn profiles(profile: Option<&str>, build: Option<&str>) -> ConanTable {
        let name = |name: &str| ProfileName::try_from(name.to_owned()).unwrap();
        ConanTable {
            conanfile: RelativePath::try_from("conanfile.txt".to_owned()).unwrap(),
            profile: profile.map(name),
            build_profile: build.map(name),
        }
    }

    fn args(version: &str, table: &ConanTable) -> String {
        let program = Path::new("/bin/conan");
        let version = Version::parse(version).unwrap();
        let args = dialect(&version.to_string())
            .install_args(table, Path::new("/o"), (program, &version))
            .unwrap();
        args.join(" ")
    }

    impl ConanTable {
        fn with_conanfile(mut self, name: &str) -> Self {
            self.conanfile = RelativePath::try_from(name.to_owned()).unwrap();
            self
        }
    }

    fn dialect(version: &str) -> &'static Dialect {
        Dialect::of(Path::new("/bin/conan"), &Version::parse(version).unwrap()).unwrap()
    }

    #[test]
    fn conan_1_roots_a_layout_below_the_output_directory_from_the_version_that_knows_how() {
        let roots = |version: &str| args(version, &table(None)).contains(" -of /o");
        assert!(roots("1.45.0") && roots("1.66.0"));
        assert!(!roots("1.44.1") && !roots("1.37.0") && !roots("1.24.0"));
        assert_eq!(args("2.35.0", &table(None)).matches(" -of ").count(), 1);
    }

    #[test]
    fn each_major_version_gets_its_own_options_and_generators() {
        assert_eq!(
            args("1.66.0", &table(Some("gcc11"))).replace("/o", "/p/build/conan"),
            "install conanfile.txt -if /p/build/conan -of /p/build/conan -g pkg_config \
             -g virtualenv -g VirtualRunEnv -g VirtualBuildEnv -pr gcc11"
        );
        assert_eq!(
            args("2.35.0", &table(None)).replace("/o", "/p/build/conan"),
            "install conanfile.txt -of /p/build/conan -g PkgConfigDeps -g VirtualRunEnv \
             -g VirtualBuildEnv"
        );
    }

    #[test]
    fn the_profiles_reach_conan_as_its_version_takes_them() {
        let tail = |version: &str, table: &ConanTable| {
            let all = args(version, table);
            all.rsplit_once("VirtualBuildEnv")
                .map_or(String::new(), |(_, rest)| rest.trim().to_owned())
        };
        for (profile, build, conan1, conan2) in [
            (None, None, "", ""),
            (Some("arm"), None, "-pr arm", "-pr:h arm -pr:b arm"),
            (None, Some("x86"), "-pr:b x86", "-pr:b x86"),
            (Some("arm"), Some("x86"), "-pr:h arm -pr:b x86", "-pr:h arm -pr:b x86"),
        ] {
            let table = profiles(profile, build);
            assert_eq!(tail("1.66.0", &table), conan1, "{profile:?} {build:?}");
            assert_eq!(tail("2.35.0", &table), conan2, "{profile:?} {build:?}");
        }
    }

    #[test]
    fn a_conan_too_old_for_a_build_profile_is_refused_and_one_profile_is_not() {
        let program = Path::new("/bin/conan");
        let with_build = profiles(None, Some("x86"));
        let old = Version::new(1, 23, 0);
        let error = dialect("1.23.0")
            .install_args(&with_build, Path::new("/o"), (program, &old))
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("`build-profile` under [conan] needs Conan 1.24 or newer"));
        assert!(error.contains("/bin/conan is Conan 1.23.0"), "{error}");
        assert!(
            dialect("1.23.0")
                .install_args(&table(Some("a")), Path::new("/o"), (program, &old))
                .is_ok()
        );
        let first = Version::new(1, 24, 0);
        assert!(
            dialect("1.24.0").install_args(&with_build, Path::new("/o"), (program, &first)).is_ok()
        );
    }

    #[test]
    fn other_major_versions_are_refused_with_those_that_work() {
        let error =
            Dialect::of(Path::new("/x/conan"), &Version::new(3, 0, 1)).unwrap_err().to_string();
        assert_eq!(
            error,
            "/x/conan is Conan 3.0.1, which fracht cannot drive\n  \
             fracht drives Conan 1.x and 2.x; install one of them, or set CONAN to one"
        );
        assert!(Dialect::of(Path::new("conan"), &Version::new(0, 9, 0)).is_err());
    }

    #[test]
    fn run_scripts_are_those_of_the_version_that_exist() {
        let dir = Path::new("/out");
        let all = |_: &Path| true;
        assert_eq!(
            dialect("1.60.0").run_scripts(dir, all),
            [
                (PathBuf::from("/out/environment.sh.env"), Sourcing::ExportingAssignments),
                (PathBuf::from("/out/conanrun.sh"), Sourcing::AsItIs)
            ]
        );
        let only_env = |path: &Path| path.ends_with("environment.sh.env");
        assert_eq!(dialect("1.60.0").run_scripts(dir, only_env).len(), 1);
        assert_eq!(
            dialect("2.0.0").run_scripts(dir, all),
            [(PathBuf::from("/out/conanrun.sh"), Sourcing::AsItIs)]
        );
        for version in ["1.66.0", "2.35.0"] {
            assert_eq!(
                dialect(version).build_scripts(dir, all),
                [(PathBuf::from("/out/conanbuild.sh"), Sourcing::AsItIs)]
            );
            assert!(dialect(version).build_scripts(dir, only_env).is_empty());
        }
    }

    #[test]
    fn profiles_are_looked_for_where_conan_looks() {
        let root = Path::new("/p");
        let home = Some(Path::new("/home/u"));
        let unset = |_: &str| None;
        let paths = |files: Vec<PathBuf>| {
            files.iter().map(|file| file.display().to_string()).collect::<Vec<_>>()
        };
        let gcc11 = table(Some("gcc11")).profile;
        assert_eq!(
            paths(dialect("1.66.0").profile_files(gcc11.as_ref(), root, unset, home)),
            ["/p/gcc11", "/home/u/.conan/profiles/gcc11"]
        );
        assert_eq!(
            paths(dialect("2.1.0").profile_files(gcc11.as_ref(), root, unset, home)),
            ["/p/gcc11", "/home/u/.conan2/profiles/gcc11"]
        );
        assert_eq!(
            paths(dialect("2.1.0").profile_files(None, root, unset, home)),
            ["/home/u/.conan2/profiles/default"]
        );
        let set = |name: &str| (name == "CONAN_HOME").then(|| "/c2".to_owned());
        assert_eq!(
            paths(dialect("2.1.0").profile_files(None, root, set, home)),
            ["/c2/profiles/default"]
        );
        let set = |name: &str| (name == "CONAN_USER_HOME").then(|| "/c1".to_owned());
        assert_eq!(
            paths(dialect("1.66.0").profile_files(None, root, set, None)),
            ["/c1/.conan/profiles/default"]
        );
        let absolute = table(Some("/etc/conan/gcc11")).profile;
        assert_eq!(
            paths(dialect("2.1.0").profile_files(absolute.as_ref(), root, unset, home)),
            ["/etc/conan/gcc11"]
        );
        assert!(dialect("2.1.0").profile_files(None, root, unset, None).is_empty());
    }

    fn closure(files: &[(&str, &str)], roots: &[&str]) -> Vec<String> {
        let roots: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        let read = |path: &Path| {
            files
                .iter()
                .find(|(name, _)| Path::new(name) == path)
                .map(|(_, text)| (*text).to_owned())
        };
        profile_closure(&roots, Some(Path::new("/h/profiles")), read)
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    }

    #[test]
    fn includes_are_read_from_the_lines_before_the_first_section() {
        let text = "# c\ninclude(base)\n  include( ./b )  \nCC=gcc\ninclude(\n\
                    include(x\n[settings]\ninclude(late)\n";
        assert_eq!(profile_includes(text), ["base", "./b"]);
        let unresolved = "include({{ profile_dir }}/a)\ninclude({% if x %}a{% endif %})\n\
                          include($BASE/x)\ninclude(ok)\n";
        assert_eq!(profile_includes(unresolved), ["ok"]);
        assert!(profile_includes("[settings]\ninclude(a)\n").is_empty());
    }

    #[test]
    fn an_include_is_looked_for_where_conan_looks() {
        let from = Path::new("/p/profiles/arm");
        let dir = Some(Path::new("/h/profiles"));
        let paths = |name| {
            include_files(name, from, dir)
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(paths("base"), ["/h/profiles/base", "/p/profiles/base"]);
        assert_eq!(paths("./base"), ["/p/profiles/base"]);
        assert_eq!(paths("../common/base"), ["/p/profiles/../common/base"]);
        assert_eq!(paths("/etc/conan/base"), ["/etc/conan/base"]);
        assert_eq!(include_files("base", from, None), [PathBuf::from("/p/profiles/base")]);
    }

    #[test]
    fn a_profile_brings_the_profiles_it_includes_and_theirs_each_once() {
        let files = [
            ("/p/arm", "include(mid)\ninclude(./other)\n[settings]\n"),
            ("/h/profiles/mid", "include(leaf)\ninclude(/p/other)\n"),
            ("/h/profiles/leaf", "[settings]\n"),
            ("/p/other", "include(leaf)\n"),
        ];
        assert_eq!(
            closure(&files, &["/p/arm"]),
            ["/p/arm", "/h/profiles/mid", "/h/profiles/leaf", "/p/other", "/p/leaf", "/p/mid"]
        );
    }

    #[test]
    fn cycles_and_missing_files_end_and_stay_listed() {
        let files = [("/p/a", "include(./b)\n"), ("/p/b", "include(./a)\ninclude(./gone)\n")];
        assert_eq!(closure(&files, &["/p/a"]), ["/p/a", "/p/b", "/p/gone"]);
        assert_eq!(closure(&files, &["/p/a", "/p/b"]), ["/p/a", "/p/b", "/p/gone"]);
        let listed = |roots: &[PathBuf]| {
            profile_closure(roots, None, |_| Some("include(../loop/a)\n".to_owned()))
        };
        let roots = [PathBuf::from("/p/loop/a")];
        assert_eq!(listed(&roots).len(), MAX_PROFILE_FILES);
        assert_eq!(listed(&roots), listed(&roots));
    }

    #[test]
    fn generated_files_are_where_the_run_environment_is() {
        let out = Path::new("/p/build/conan");
        let dirs = [
            out.to_owned(),
            out.join("build"),
            out.join("build/Release"),
            out.join("build/Release/generators"),
        ];
        let layout = |path: &Path| path == out.join("build/Release/generators/conanrun.sh");
        assert_eq!(generators_dir(out, &dirs, layout), out.join("build/Release/generators"));
        let flat = |path: &Path| path == out.join("conanrun.sh");
        assert_eq!(generators_dir(out, &dirs, flat), out);
        assert_eq!(generators_dir(out, &dirs, |_| false), out);
    }

    #[test]
    fn the_lockfile_is_next_to_the_conanfile() {
        let mut nested = table(None);
        nested.conanfile = RelativePath::try_from("conan/conanfile.py".to_owned()).unwrap();
        assert_eq!(lockfile(Path::new("/p"), &nested), Path::new("/p/conan/conan.lock"));
        assert_eq!(lockfile(Path::new("/p"), &table(None)), Path::new("/p/conan.lock"));
    }

    #[test]
    fn records_read_back_and_compare() {
        let record = Record {
            conan: Version::new(2, 35, 0),
            program: PathBuf::from("/bin/conan"),
            args: vec!["install".to_owned()],
            inputs: vec![
                (PathBuf::from("/p/conanfile.txt"), Some(Sha256::of(b"[requires]\n"))),
                (PathBuf::from("/p/conan.lock"), None),
            ],
        };
        assert_eq!(Record::parse(&record.render()), Some(record.clone()));
        assert_eq!(Record::parse("{}"), None);
        let mut changed = record.clone();
        changed.inputs[1].1 = Some(Sha256::of(b"{}"));
        assert_ne!(changed, record);
    }

    fn proof() -> Proof {
        let generated = PathBuf::from("/p/build/conan/build/Release/generators");
        Proof {
            output_dir: PathBuf::from("/p/build/conan"),
            record: Sha256::of(b"record"),
            generators_dir: generated.clone(),
            scripts: vec![
                (generated.join("conanrun.sh"), Sha256::of(b"run")),
                (generated.join("conanrunenv-release-x86_64.sh"), Sha256::of(b"env")),
            ],
        }
    }

    fn written(path: &Path) -> Option<Sha256> {
        let name = path.file_name()?.to_str()?;
        Some(Sha256::of(if name == "conanrun.sh" { b"run" } else { b"env" }))
    }

    #[test]
    fn a_proof_holds_only_for_its_directory_record_and_scripts() {
        let proof = proof();
        let out = Path::new("/p/build/conan");
        let record = Sha256::of(b"record");
        assert!(proof.proves(out, &record, written));
        assert_eq!(Proof::parse(&proof.render()), Some(proof.clone()));
        assert!(!proof.proves(Path::new("/moved/build/conan"), &record, written));
        assert!(!proof.proves(out, &Sha256::of(b"forged"), written));
        let edited = |path: &Path| match path.file_name()?.to_str()? {
            "conanrun.sh" => Some(Sha256::of(b"edited")),
            _ => written(path),
        };
        assert!(!proof.proves(out, &record, edited));
        assert!(!proof.proves(out, &record, |_| None), "a script that is gone");
        let mut elsewhere = proof.clone();
        elsewhere.scripts.push((PathBuf::from("/etc/profile.sh"), Sha256::of(b"env")));
        assert!(!elsewhere.proves(out, &record, written));
        assert!(proof.lists(&proof.generators_dir.join("conanrun.sh")));
        assert!(!proof.lists(Path::new("/p/build/conan/conanrun.sh")));
        assert_eq!(Proof::parse("{\"output-dir\": \"/p\"}"), None);
    }

    #[test]
    fn proofs_of_two_directories_are_two_files() {
        let one = Proof::file_name(Path::new("/a/build/conan"));
        assert_eq!(one, Proof::file_name(Path::new("/a/build/conan")));
        assert_ne!(one, Proof::file_name(Path::new("/b/build/conan")));
        assert!(one.ends_with(".json") && !one.contains('/'));
    }

    #[test]
    fn the_scripts_are_those_that_can_be_sourced() {
        for name in
            ["conanrun.sh", "conanbuildenv-release-x86_64.sh", "environment.sh.env", "activate.sh"]
        {
            assert!(is_script(name), "{name}");
        }
        for name in [
            "deactivate_conanrun.sh",
            "deactivate.sh",
            "conanrun.ps1",
            "environment.ps1.env",
            "zlib.pc",
            "conaninfo.txt",
        ] {
            assert!(!is_script(name), "{name}");
        }
    }

    #[test]
    fn the_table_needs_a_conanfile_and_takes_two_profiles() {
        use crate::manifest::testing::parse_with;
        let manifest =
            parse_with("[conan]\nconanfile = \"conanfile.py\"\nprofile = \"gcc11\"\n").unwrap();
        let conan = manifest.conan.unwrap();
        assert_eq!(conan.conanfile, "conanfile.py");
        assert_eq!(conan.to_string(), "conanfile.py with profile gcc11");
        let manifest = parse_with(
            "[conan]\nconanfile = \"c.py\"\nprofile = \"arm\"\nbuild-profile = \"x86\"\n",
        )
        .unwrap();
        let conan = manifest.conan.unwrap();
        assert_eq!(conan, profiles(Some("arm"), Some("x86")).with_conanfile("c.py"));
        assert_eq!(conan.to_string(), "c.py with profile arm and build profile x86");
        assert_eq!(profiles(None, Some("x86")).to_string(), "conanfile.txt with build profile x86");
        for (extra, problem) in [
            ("[conan]\nprofile = \"x\"\n", "missing field `conanfile`"),
            ("[conan]\nconanfile = \"../c.txt\"\n", "leaves the package"),
            ("[conan]\nconanfile = \"c.txt\"\nprofile = \"\"\n", "an empty profile names nothing"),
            (
                "[conan]\nconanfile = \"c.txt\"\nbuild-profile = \" \"\n",
                "an empty build profile names nothing; write the name of a Conan profile, \
                 such as \"default\", or leave `build-profile` out",
            ),
            ("[conan]\nconanfile = \"c.txt\"\nbuild = \"missing\"\n", "unknown field `build`"),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.contains(problem), "{extra}: {error}");
        }
    }
}
