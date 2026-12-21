//! `[profile.dev]` and `[profile.release]`.

use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use super::Manifest;
use super::keyed::{Key, Unknown, keyed_table};
use super::tables::{DEFINES, FLAGS, LINK_FLAGS, Lists};
use crate::target::{Os, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Dev,
    Release,
}

impl ProfileKind {
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Release => "release",
        }
    }
}

/// The settings of one profile. They come from the root package and apply
/// to every package of the build, so all of them are part of what names the
/// build directory of a dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub opt_level: OptLevel,
    pub debug: bool,
    pub link: LinkMode,
    /// Taken as written: profiles have no placeholders.
    pub lists: Lists<String>,
}

impl Profile {
    const DEV: Self =
        Self { opt_level: OptLevel::O0, debug: true, link: LinkMode::Dynamic, lists: Lists::new() };
    const RELEASE: Self = Self {
        opt_level: OptLevel::O2,
        debug: false,
        link: LinkMode::Dynamic,
        lists: Lists::new(),
    };
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profiles {
    pub(super) dev: ProfileOverrides,
    pub(super) release: ProfileOverrides,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ProfileOverrides {
    opt_level: Option<OptLevel>,
    debug: Option<bool>,
    link: Option<LinkMode>,
    pub(super) lists: Lists<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "toml::Value")]
pub enum OptLevel {
    O0,
    O1,
    O2,
    O3,
    Size,
}

impl TryFrom<toml::Value> for OptLevel {
    type Error = &'static str;

    fn try_from(value: toml::Value) -> Result<Self, Self::Error> {
        match (value.as_integer(), value.as_str()) {
            (Some(0), _) => Ok(Self::O0),
            (Some(1), _) => Ok(Self::O1),
            (Some(2), _) => Ok(Self::O2),
            (Some(3), _) => Ok(Self::O3),
            (_, Some("s")) => Ok(Self::Size),
            _ => Err("opt-level must be 0, 1, 2, 3 or \"s\""),
        }
    }
}

/// Why the settings of a profile cannot be used for a target.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    #[error(
        "`link = \"static-runtime\"` under [profile.{}] is for GNU toolchains, \
         but this build is for macOS\n  \
         macOS has no static C++ runtime to link; remove the setting, \
         or build with it on Linux",
        kind.dir_name()
    )]
    StaticRuntimeOnMacos { kind: ProfileKind },
}

impl Profile {
    /// Refuses settings of the profile, which is the profile `kind`, that
    /// cannot be used for `target`.
    pub fn check_target(&self, target: &Target, kind: ProfileKind) -> Result<(), ProfileError> {
        if self.link == LinkMode::StaticRuntime && target.os == Some(Os::Macos) {
            return Err(ProfileError::StaticRuntimeOnMacos { kind });
        }
        Ok(())
    }

    /// Every setting, one line each, in the words of the manifest: part of
    /// the name of a dependency's build directory, so it must change exactly
    /// when a setting does. List entries are prefixed with their length, so
    /// that no entry can pass for two.
    pub fn fingerprint(&self) -> String {
        let Self { opt_level, debug, link, lists } = self;
        let opt_level = match opt_level {
            OptLevel::O0 => "0",
            OptLevel::O1 => "1",
            OptLevel::O2 => "2",
            OptLevel::O3 => "3",
            OptLevel::Size => "s",
        };
        let link = match link {
            LinkMode::Dynamic => "dynamic",
            LinkMode::StaticRuntime => "static-runtime",
            LinkMode::Static => "static",
        };
        let mut text = format!("opt-level {opt_level}\ndebug {debug}\nlink {link}\n");
        for (key, list) in lists.named() {
            text.push_str(key);
            for entry in list {
                text.push_str(&format!(" {}:{entry}", entry.len()));
            }
            text.push('\n');
        }
        text
    }
}

/// How much of the C and C++ runtime is linked into executables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkMode {
    Dynamic,
    /// The C++ runtime is static; libc stays dynamic. For glibc systems.
    StaticRuntime,
    /// Fully static. Reliable only with musl.
    Static,
}

keyed_table!(
    ProfileOverrides, "struct ProfileOverrides", Unknown::Field,
    {
        "opt-level" => opt_level,
        "debug" => debug,
        "link" => link,
        DEFINES => lists.defines,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
    }
);

impl Manifest {
    pub fn profile(&self, kind: ProfileKind) -> Profile {
        self.profile.profile(kind)
    }
}

impl Profiles {
    pub fn profile(&self, kind: ProfileKind) -> Profile {
        let (defaults, overrides) = match kind {
            ProfileKind::Dev => (Profile::DEV, &self.dev),
            ProfileKind::Release => (Profile::RELEASE, &self.release),
        };
        Profile {
            opt_level: overrides.opt_level.unwrap_or(defaults.opt_level),
            debug: overrides.debug.unwrap_or(defaults.debug),
            link: overrides.link.unwrap_or(defaults.link),
            lists: overrides.lists.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    #[test]
    fn profile_settings_override_defaults_one_by_one() {
        let manifest =
            parse_with("[profile.release]\nlink = \"static\"\nopt-level = \"s\"\n").unwrap();
        let release = manifest.profile(ProfileKind::Release);
        assert_eq!(
            (release.link, release.opt_level, release.debug),
            (LinkMode::Static, OptLevel::Size, false)
        );
    }

    #[test]
    fn static_runtime_is_refused_for_macos_only() {
        let manifest = parse_with("[profile.release]\nlink = \"static-runtime\"\n").unwrap();
        let release = manifest.profile(ProfileKind::Release);
        let macos = Target::from_triple("arm64-apple-darwin25.1.0");
        let problem = release.check_target(&macos, ProfileKind::Release).unwrap_err().to_string();
        assert!(problem.starts_with("`link = \"static-runtime\"` under [profile.release]"));
        let linux = Target::from_triple("x86_64-pc-linux-gnu");
        assert_eq!(release.check_target(&linux, ProfileKind::Release), Ok(()));
        let dev = manifest.profile(ProfileKind::Dev);
        assert_eq!(dev.check_target(&macos, ProfileKind::Dev), Ok(()));
    }

    #[test]
    fn fingerprint_names_every_setting() {
        let manifest =
            parse_with("[profile.release]\nlink = \"static-runtime\"\nflags = [\"-g\", \"a b\"]\n")
                .unwrap();
        assert_eq!(
            manifest.profile(ProfileKind::Release).fingerprint(),
            "opt-level 2\ndebug false\nlink static-runtime\ndefines\nflags 2:-g 3:a b\nlink-flags\n"
        );
        assert_eq!(
            manifest.profile(ProfileKind::Dev).fingerprint(),
            "opt-level 0\ndebug true\nlink dynamic\ndefines\nflags\nlink-flags\n"
        );
    }

    #[test]
    fn profiles_take_defines_flags_and_link_flags_as_written() {
        let manifest = parse_with(
            "[profile.dev]\ndefines = [\"_GLIBCXX_ASSERTIONS\"]\n\
             flags = [\"-fsanitize=address\", \"${name}\"]\nlink-flags = [\"-fsanitize=address\"]\n",
        )
        .unwrap();
        let dev = manifest.profile(ProfileKind::Dev);
        assert_eq!(dev.lists.defines, ["_GLIBCXX_ASSERTIONS"]);
        assert_eq!(
            dev.lists.flags,
            ["-fsanitize=address", "${name}"],
            "no placeholders in profiles"
        );
        assert_eq!(dev.lists.link_flags, ["-fsanitize=address"]);
        assert_eq!((dev.opt_level, dev.debug), (OptLevel::O0, true));
        let release = manifest.profile(ProfileKind::Release);
        assert!(release.lists.defines.is_empty() && release.lists.flags.is_empty());
        assert!(release.lists.link_flags.is_empty());
    }
}
