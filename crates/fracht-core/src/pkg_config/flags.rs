//! What the flags of `.pc` files become on fracht's command lines.

use std::path::PathBuf;

use super::search::Defaults;

/// One argument of a link line, or two that belong together, such as `-framework Cocoa`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkItem(pub Vec<String>);

/// What the system dependencies of a package add to compiling and linking.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemFlags {
    /// Searched for headers as the system's; none of the compiler's own.
    pub include_dirs: Vec<PathBuf>,
    /// Defines and other compile flags, in the order of their modules.
    pub compile: Vec<String>,
    /// Searched for libraries; none of the linker's own.
    pub link_dirs: Vec<PathBuf>,
    /// Libraries and other link arguments, each module's before those of the modules it requires.
    pub link: Vec<LinkItem>,
    /// Directories of the shared libraries the link uses that the loader does not search anyway.
    pub run_paths: Vec<PathBuf>,
    /// The library files the link reads, so that a replaced one relinks.
    pub libraries: Vec<PathBuf>,
    /// The directories of the `.pc` files, for a CMake build to search.
    pub pc_dirs: Vec<PathBuf>,
    /// Where the modules are installed, for a CMake build to search.
    pub prefixes: Vec<PathBuf>,
}

impl SystemFlags {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The flags of several packages on one command line, given in link
    /// order: directories where they first appear, link items where they
    /// last appear, so that each still follows everything that needs it.
    pub fn merged<'a>(all: impl IntoIterator<Item = &'a SystemFlags>) -> SystemFlags {
        let mut merged = SystemFlags::default();
        let mut link = Vec::new();
        for flags in all {
            push_new(&mut merged.include_dirs, &flags.include_dirs);
            for flag in &flags.compile {
                merged.compile.push(flag.clone());
            }
            push_new(&mut merged.link_dirs, &flags.link_dirs);
            link.extend(flags.link.iter().cloned());
            push_new(&mut merged.run_paths, &flags.run_paths);
            push_new(&mut merged.libraries, &flags.libraries);
            push_new(&mut merged.pc_dirs, &flags.pc_dirs);
            push_new(&mut merged.prefixes, &flags.prefixes);
        }
        merged.link = last_places(link);
        merged
    }

    /// The macros that the compile flags define, as `NAME` or `NAME=value`.
    pub fn defines(&self) -> impl Iterator<Item = &str> {
        let defines = self.compile.iter().filter_map(|flag| flag.strip_prefix("-D"));
        defines.filter(|define| !define.is_empty())
    }
}

/// The flags as GCC-like drivers take them, which the tests compare.
#[cfg(test)]
impl SystemFlags {
    pub(crate) fn compile_args(&self) -> Vec<String> {
        let dirs = self.include_dirs.iter().flat_map(|dir| ["-isystem".to_owned(), path(dir)]);
        dirs.chain(self.compile.iter().cloned()).collect()
    }

    pub(crate) fn link_args(&self) -> Vec<String> {
        let dirs = self.link_dirs.iter().map(|dir| format!("-L{}", path(dir)));
        dirs.chain(self.link.iter().flat_map(|item| item.0.iter().cloned())).collect()
    }

    pub(crate) fn run_path_args(&self) -> Vec<String> {
        self.run_paths.iter().map(|dir| format!("-Wl,-rpath,{}", path(dir))).collect()
    }
}

#[cfg(test)]
fn path(dir: &std::path::Path) -> String {
    dir.to_string_lossy().into_owned()
}

pub(super) fn push_new<T: Clone + PartialEq>(into: &mut Vec<T>, items: &[T]) {
    for item in items {
        if !into.contains(item) {
            into.push(item.clone());
        }
    }
}

/// Each item once, where it last appears.
pub(super) fn last_places(items: Vec<LinkItem>) -> Vec<LinkItem> {
    let mut kept: Vec<LinkItem> = Vec::new();
    for item in items.into_iter().rev() {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    kept.reverse();
    kept
}

/// Options of the compiler that take the next word as their value.
const COMPILE_PAIRS: &[&str] = &[
    "-I",
    "-isystem",
    "-D",
    "-U",
    "-include",
    "-imacros",
    "-idirafter",
    "-iquote",
    "-isysroot",
    "-Xclang",
    "-Xpreprocessor",
    "-arch",
    "-F",
];

/// The include directories of `Cflags:` that are not the compiler's own,
/// and its other flags, a flag with its value as one entry; `-std=` is dropped,
/// because the package decides its standard.
pub(super) fn compile(words: &[String], defaults: &Defaults) -> (Vec<PathBuf>, Vec<Vec<String>>) {
    let (mut dirs, mut flags) = (Vec::new(), Vec::new());
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let dir = ["-I", "-isystem"].iter().find_map(|option| {
            let value = word.strip_prefix(option)?;
            Some(if value.is_empty() {
                words.next().cloned().unwrap_or_default()
            } else {
                value.to_owned()
            })
        });
        if let Some(dir) = dir {
            let dir = PathBuf::from(dir);
            if !defaults.is_include_dir(&dir) {
                dirs.push(dir);
            }
        } else if word.starts_with("-std=") {
        } else if COMPILE_PAIRS.contains(&word.as_str()) {
            flags.push(std::iter::once(word.clone()).chain(words.next().cloned()).collect());
        } else {
            flags.push(vec![word.clone()]);
        }
    }
    (dirs, flags)
}

/// An argument of `Libs:` as fracht reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Link {
    /// `-L`, also one of the linker's own, which is still searched for libraries.
    Dir(PathBuf),
    /// `-l`, by name.
    Library(String),
    /// `-F`: a directory searched for frameworks.
    FrameworkDir(PathBuf),
    Other(LinkItem),
}

/// The arguments of `Libs:`, without run paths: fracht decides those.
pub(super) fn link(words: &[String]) -> Vec<Link> {
    let mut links = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let mut value = |prefix: &str| -> Option<String> {
            let value = word.strip_prefix(prefix)?;
            Some(if value.is_empty() {
                words.next().cloned().unwrap_or_default()
            } else {
                value.to_owned()
            })
        };
        if let Some(dir) = value("-L") {
            links.push(Link::Dir(PathBuf::from(dir)));
        } else if let Some(name) = value("-l") {
            links.push(Link::Library(name));
        } else if let Some(dir) = value("-F") {
            links.push(Link::FrameworkDir(PathBuf::from(dir)));
        } else if word == "-Wl,-rpath" || word == "-Wl,-R" || word == "-rpath" || word == "-R" {
            words.next();
        } else if is_run_path(word) {
        } else if word == "-framework" {
            let pair = std::iter::once(word.clone()).chain(words.next().cloned()).collect();
            links.push(Link::Other(LinkItem(pair)));
        } else {
            links.push(Link::Other(LinkItem(vec![word.clone()])));
        }
    }
    links
}

/// Whether `dir` is one of the directories where the system keeps its
/// frameworks, which the loader searches anyway: `/System/Library/Frameworks`,
/// `/Library/Frameworks` and those of an SDK.
pub fn is_default_framework_dir(dir: &std::path::Path) -> bool {
    let dir = dir.to_string_lossy();
    let dir = dir.trim_end_matches('/');
    dir == "/System/Library/Frameworks"
        || dir == "/Library/Frameworks"
        || dir.ends_with(".sdk/System/Library/Frameworks")
}

fn is_run_path(word: &str) -> bool {
    let Some(linker) = word.strip_prefix("-Wl,") else {
        return word.starts_with("-R") && word.len() > 2;
    };
    ["-rpath,", "-rpath=", "--rpath,", "--rpath=", "-R"]
        .iter()
        .any(|prefix| linker.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::Target;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn compiler_directories_are_left_out_and_the_standard_dropped() {
        let defaults = Defaults::for_host(&Target::from_triple("x86_64-linux-gnu"));
        let (dirs, flags) = compile(
            &words(
                "-I/usr/include -I /opt/q/include -isystem/opt/r -std=c++11 -DQT -include q.h -pthread -I/usr/local/include/",
            ),
            &defaults,
        );
        assert_eq!(dirs, [PathBuf::from("/opt/q/include"), PathBuf::from("/opt/r")]);
        assert_eq!(flags, [vec!["-DQT"], vec!["-include", "q.h"], vec!["-pthread"]]);
    }

    #[test]
    fn the_default_framework_directories_are_the_systems() {
        for dir in [
            "/System/Library/Frameworks",
            "/Library/Frameworks/",
            "/Applications/Xcode.app/SDKs/MacOSX.sdk/System/Library/Frameworks",
        ] {
            assert!(is_default_framework_dir(std::path::Path::new(dir)), "{dir}");
        }
        assert!(!is_default_framework_dir(std::path::Path::new("/opt/qt/lib")));
        assert!(!is_default_framework_dir(std::path::Path::new("/Library/Frameworks/Sub")));
    }

    #[test]
    fn run_paths_are_dropped_and_frameworks_kept_in_pairs() {
        let links = link(&words(
            "-L/x -lz -L /y -l m -Wl,-rpath,/x -Wl,-rpath=/x -Wl,-R/x -R/x -Wl,-rpath -Wl,/x \
             -framework Cocoa -pthread /p/libq.a -Wl,--as-needed",
        ));
        let other =
            |items: &[&str]| Link::Other(LinkItem(items.iter().map(|&s| s.to_owned()).collect()));
        assert_eq!(
            links,
            [
                Link::Dir("/x".into()),
                Link::Library("z".to_owned()),
                Link::Dir("/y".into()),
                Link::Library("m".to_owned()),
                other(&["-framework", "Cocoa"]),
                other(&["-pthread"]),
                other(&["/p/libq.a"]),
                other(&["-Wl,--as-needed"]),
            ]
        );
    }

    #[test]
    fn merged_flags_keep_directories_first_and_libraries_last() {
        let item = |text: &str| LinkItem(words(text));
        let high = SystemFlags {
            include_dirs: vec!["/png/include".into()],
            compile: vec!["-DPNG".to_owned()],
            link_dirs: vec!["/png/lib".into(), "/z/lib".into()],
            link: vec![item("-lpng"), item("-lz")],
            run_paths: vec!["/png/lib".into()],
            libraries: vec!["/png/lib/libpng.so".into()],
            ..SystemFlags::default()
        };
        let low = SystemFlags {
            include_dirs: vec!["/z/include".into(), "/png/include".into()],
            link_dirs: vec!["/z/lib".into()],
            link: vec![item("-lz"), item("-framework Cocoa")],
            run_paths: vec!["/z/lib".into()],
            ..SystemFlags::default()
        };
        let merged = SystemFlags::merged([&high, &low]);
        assert_eq!(
            merged.compile_args(),
            ["-isystem", "/png/include", "-isystem", "/z/include", "-DPNG"]
        );
        assert_eq!(
            merged.link_args(),
            ["-L/png/lib", "-L/z/lib", "-lpng", "-lz", "-framework", "Cocoa"]
        );
        assert_eq!(merged.run_path_args(), ["-Wl,-rpath,/png/lib", "-Wl,-rpath,/z/lib"]);
        assert!(SystemFlags::default().is_empty() && !merged.is_empty());
    }
}
