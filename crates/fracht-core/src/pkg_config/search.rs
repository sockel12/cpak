//! Where `.pc` files are looked for, and which directories the compiler and
//! the linker search anyway, built in for the host instead of asked of a
//! `pkg-config` program.

use std::path::{Path, PathBuf};

use crate::target::{Arch, Os, Target};

/// Directories searched before the others, as pkg-config reads it.
pub const SEARCH_PATH_VARIABLE: &str = "PKG_CONFIG_PATH";
/// Directories that replace the built-in ones, as pkg-config reads it.
pub const SEARCH_LIBDIR_VARIABLE: &str = "PKG_CONFIG_LIBDIR";

/// What a system searches without being told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Defaults {
    pub os: Option<Os>,
    /// Where `.pc` files of installed libraries are.
    pub search: Vec<PathBuf>,
    /// Where the compiler finds headers anyway. Passed as `-isystem`, they
    /// would move ahead of the C++ library's own headers and break its `#include_next`.
    pub include_dirs: Vec<PathBuf>,
    /// Where the linker and the dynamic loader find libraries anyway.
    pub lib_dirs: Vec<PathBuf>,
}

impl Defaults {
    pub fn for_host(target: &Target) -> Self {
        let paths = |dirs: &[&str]| dirs.iter().map(PathBuf::from).collect::<Vec<_>>();
        match target.os {
            Some(Os::Macos) => Self {
                os: target.os,
                search: paths(&[
                    "/opt/homebrew/lib/pkgconfig",
                    "/opt/homebrew/share/pkgconfig",
                    "/usr/local/lib/pkgconfig",
                    "/usr/local/share/pkgconfig",
                    "/usr/lib/pkgconfig",
                ]),
                include_dirs: paths(&["/usr/include", "/usr/local/include"]),
                lib_dirs: paths(&["/usr/lib"]),
            },
            Some(Os::Windows) | None => Self { os: target.os, ..Self::default() },
            Some(os) => {
                let multiarch = multiarch(target.arch);
                let wide = matches!(target.arch, Some(Arch::X86_64 | Arch::Aarch64));
                let mut search = Vec::new();
                let mut lib_dirs = Vec::new();
                for prefix in ["/usr/local", "/usr"] {
                    let lib = |dir: &str| Path::new(prefix).join(dir);
                    search.extend(multiarch.map(|arch| lib("lib").join(arch).join("pkgconfig")));
                    search.extend(wide.then(|| lib("lib64/pkgconfig")));
                    search.push(lib("lib/pkgconfig"));
                    search.push(lib("share/pkgconfig"));
                }
                if os == Os::Freebsd {
                    search.insert(0, PathBuf::from("/usr/local/libdata/pkgconfig"));
                    search.push(PathBuf::from("/usr/libdata/pkgconfig"));
                }
                for prefix in ["/usr", ""] {
                    let lib = |dir: &str| PathBuf::from(format!("{prefix}/{dir}"));
                    lib_dirs.extend(multiarch.map(|arch| lib("lib").join(arch)));
                    lib_dirs.extend(wide.then(|| lib("lib64")));
                    lib_dirs.push(lib("lib"));
                }
                Self {
                    os: Some(os),
                    search,
                    include_dirs: paths(&["/usr/include", "/usr/local/include"]),
                    lib_dirs,
                }
            }
        }
    }

    pub fn is_include_dir(&self, dir: &Path) -> bool {
        self.include_dirs.iter().any(|known| same_dir(known, dir))
    }

    pub fn is_lib_dir(&self, dir: &Path) -> bool {
        self.lib_dirs.iter().any(|known| same_dir(known, dir))
    }

    /// The files that are a shared library `name` on this system, most preferred first.
    pub(super) fn shared_files(&self, name: &str) -> Vec<String> {
        match self.os {
            Some(Os::Macos) => vec![format!("lib{name}.dylib"), format!("lib{name}.tbd")],
            _ => vec![format!("lib{name}.so")],
        }
    }

    pub(super) fn static_file(&self, name: &str) -> String {
        format!("lib{name}.a")
    }

    /// True for the file name of a shared library: `libz.so`, `libz.so.1`, `libz.dylib`.
    pub(super) fn is_shared_file(&self, file_name: &str) -> bool {
        file_name.ends_with(".so") || file_name.contains(".so.") || file_name.ends_with(".dylib")
    }
}

/// Debian's directory name for the architecture.
fn multiarch(arch: Option<Arch>) -> Option<&'static str> {
    Some(match arch? {
        Arch::X86_64 => "x86_64-linux-gnu",
        Arch::X86 => "i386-linux-gnu",
        Arch::Aarch64 => "aarch64-linux-gnu",
        Arch::Arm => "arm-linux-gnueabihf",
    })
}

/// `/usr/lib/` and `/usr//lib` are `/usr/lib`; links are not followed.
fn same_dir(a: &Path, b: &Path) -> bool {
    a.components().eq(b.components())
}

/// The directories searched for `.pc` files, in order: those of
/// `PKG_CONFIG_PATH`, then those of `PKG_CONFIG_LIBDIR` if it is set, even
/// if empty, or else the built-in ones. Values are lists separated by `:`.
pub fn search_dirs(path: Option<&str>, libdir: Option<&str>, defaults: &Defaults) -> Vec<PathBuf> {
    let split = |list: &str| {
        list.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from).collect::<Vec<_>>()
    };
    let mut dirs = path.map(split).unwrap_or_default();
    dirs.extend(libdir.map_or_else(|| defaults.search.clone(), split));
    let mut unique: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        if !unique.iter().any(|known| same_dir(known, &dir)) {
            unique.push(dir);
        }
    }
    unique
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|path| path.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn linux_searches_multiarch_and_lib64_with_local_first() {
        let defaults = Defaults::for_host(&Target::from_triple("x86_64-linux-gnu"));
        assert_eq!(
            strings(&defaults.search),
            [
                "/usr/local/lib/x86_64-linux-gnu/pkgconfig",
                "/usr/local/lib64/pkgconfig",
                "/usr/local/lib/pkgconfig",
                "/usr/local/share/pkgconfig",
                "/usr/lib/x86_64-linux-gnu/pkgconfig",
                "/usr/lib64/pkgconfig",
                "/usr/lib/pkgconfig",
                "/usr/share/pkgconfig",
            ]
        );
        assert_eq!(
            strings(&defaults.lib_dirs),
            [
                "/usr/lib/x86_64-linux-gnu",
                "/usr/lib64",
                "/usr/lib",
                "/lib/x86_64-linux-gnu",
                "/lib64",
                "/lib"
            ]
        );
        assert!(defaults.is_include_dir(Path::new("/usr//include/")));
        assert!(!defaults.is_include_dir(Path::new("/opt/include")));
        assert!(
            defaults.is_lib_dir(Path::new("/usr/lib64"))
                && !defaults.is_lib_dir(Path::new("/usr/local/lib"))
        );

        let narrow = Defaults::for_host(&Target::from_triple("i686-redhat-linux"));
        assert!(!strings(&narrow.search).iter().any(|dir| dir.contains("lib64")));
        assert!(strings(&narrow.search).contains(&"/usr/lib/i386-linux-gnu/pkgconfig".to_owned()));
    }

    #[test]
    fn macos_searches_homebrew() {
        let defaults = Defaults::for_host(&Target::from_triple("arm64-apple-darwin25.1.0"));
        assert_eq!(strings(&defaults.search)[0], "/opt/homebrew/lib/pkgconfig");
        assert_eq!(defaults.shared_files("z"), ["libz.dylib", "libz.tbd"]);
        assert!(Defaults::for_host(&Target::from_triple("x86_64-w64-mingw32")).search.is_empty());
    }

    #[test]
    fn the_environment_goes_first_or_replaces_the_defaults() {
        let defaults =
            Defaults { search: vec!["/usr/lib/pkgconfig".into()], ..Defaults::default() };
        assert_eq!(strings(&search_dirs(None, None, &defaults)), ["/usr/lib/pkgconfig"]);
        assert_eq!(
            strings(&search_dirs(Some("/a::/b:/usr/lib/pkgconfig/"), None, &defaults)),
            ["/a", "/b", "/usr/lib/pkgconfig/"]
        );
        assert_eq!(strings(&search_dirs(Some("/a"), Some("/c"), &defaults)), ["/a", "/c"]);
        assert!(search_dirs(None, Some(""), &defaults).is_empty());
    }
}
