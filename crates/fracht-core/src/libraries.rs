//! Which packages are built as shared libraries: `[libraries]` of the root
//! package, `library` under `[package]` of each package, and the rule that
//! keeps a static library from ending up twice in one running program.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

use crate::manifest::{LinkMode, ProfileKind};
use crate::name::PackageName;
use crate::target::Os;
use crate::version::Version;

/// How a package's own code is linked: into an archive that each user
/// links, or into a shared library that each user loads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryKind {
    #[default]
    Static,
    Shared,
}

impl LibraryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Shared => "shared",
        }
    }
}

impl fmt::Display for LibraryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `[libraries]`, which only the root package's manifest has a say with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "WrittenTable")]
pub struct LibrariesTable {
    pub default: LibraryKind,
    pub shared: BTreeSet<PackageName>,
    pub static_: BTreeSet<PackageName>,
    /// The manifest that holds the table, when advice must name it: the
    /// top of a workspace, which is not where a command runs.
    #[serde(skip)]
    pub manifest: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenTable {
    #[serde(default)]
    default: LibraryKind,
    #[serde(default)]
    shared: Vec<PackageName>,
    #[serde(default, rename = "static")]
    static_: Vec<PackageName>,
}

/// A package that `[libraries]` lists as both shared and static.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "`{name}` is in both `shared` and `static` under [libraries]; \
     a package is built one way, so remove it from one of the lists"
)]
pub struct ListedTwice {
    pub name: PackageName,
}

impl TryFrom<WrittenTable> for LibrariesTable {
    type Error = ListedTwice;

    fn try_from(written: WrittenTable) -> Result<Self, Self::Error> {
        let shared: BTreeSet<PackageName> = written.shared.into_iter().collect();
        let static_: BTreeSet<PackageName> = written.static_.into_iter().collect();
        if let Some(name) = shared.intersection(&static_).next() {
            return Err(ListedTwice { name: name.clone() });
        }
        Ok(Self { default: written.default, shared, static_, manifest: None })
    }
}

/// Who decided how a package is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The root's `shared` or `static` list names it.
    Listed,
    /// Its own `library` under `[package]`.
    Own,
    /// The root's `default`.
    Default,
    /// Nobody: static.
    Unset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    pub kind: LibraryKind,
    pub reason: Reason,
}

impl Decision {
    pub fn is_shared(self) -> bool {
        self.kind == LibraryKind::Shared
    }
}

impl fmt::Display for Decision {
    /// Why the package is built so, as a note after its name says it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.reason {
            Reason::Listed => write!(f, "named in `{}` under [libraries]", self.kind),
            Reason::Own => write!(f, "`library = \"{}\"` under its [package]", self.kind),
            Reason::Default => write!(f, "`default = \"{}\"` under [libraries]", self.kind),
            Reason::Unset => f.write_str("the default"),
        }
    }
}

impl LibrariesTable {
    /// The root's list first, then the package's own `library`, then the
    /// root's `default`. A package that comes with fracht, such as
    /// googletest, is shared only if the list names it.
    pub fn decide(&self, name: &PackageName, own: Option<LibraryKind>, builtin: bool) -> Decision {
        let decision = |kind, reason| Decision { kind, reason };
        if self.shared.contains(name) {
            return decision(LibraryKind::Shared, Reason::Listed);
        }
        if self.static_.contains(name) {
            return decision(LibraryKind::Static, Reason::Listed);
        }
        if builtin {
            return decision(LibraryKind::Static, Reason::Unset);
        }
        if let Some(kind) = own {
            return decision(kind, Reason::Own);
        }
        if self.default == LibraryKind::Shared {
            return decision(LibraryKind::Shared, Reason::Default);
        }
        decision(LibraryKind::Static, Reason::Unset)
    }

    /// The names of the lists that are no package of `packages`.
    pub fn unused<'a>(&'a self, packages: &BTreeSet<&PackageName>) -> Vec<&'a PackageName> {
        let listed = self.shared.iter().chain(&self.static_);
        let mut unused: Vec<&PackageName> =
            listed.filter(|name| !packages.contains(name)).collect();
        unused.sort();
        unused
    }

    /// How to make `package`, built as `decision` says, static instead.
    pub fn how_to_make_static(&self, package: &PackageName, decision: Decision) -> String {
        match decision.reason {
            Reason::Listed => format!("remove `{package}` from `shared` {}", self.under()),
            Reason::Own => format!("add `{package}` to `static` {}", self.under()),
            Reason::Default | Reason::Unset => format!(
                "add `{package}` to `static` {}, or remove `default = \"shared\"`",
                self.under()
            ),
        }
    }

    /// How to make `package` shared: what to write, as the message names it.
    fn how_to_make_shared(&self, package: &PackageName) -> String {
        if self.static_.contains(package) {
            return format!("remove `{package}` from `static` {}", self.under());
        }
        let mut names: BTreeSet<&PackageName> = self.shared.iter().collect();
        names.insert(package);
        let names: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
        format!("add it to `shared` {}: shared = [{}]", self.under(), names.join(", "))
    }

    /// Where the table is, as advice names it.
    fn under(&self) -> String {
        match &self.manifest {
            Some(manifest) => format!("under [libraries] of {manifest}"),
            None => "under [libraries]".to_owned(),
        }
    }
}

/// The part of a shared library's name that changes when its interface
/// breaks: the major version, or below 1.0.0, where a minor version breaks,
/// `0.<minor>`, and below 0.1.0 `0.0.<patch>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Soversion(String);

impl Soversion {
    pub fn of(version: &Version) -> Self {
        Self(match (version.major, version.minor) {
            (0, 0) => format!("0.0.{}", version.patch),
            (0, minor) => format!("0.{minor}"),
            (major, _) => major.to_string(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The file of a package's shared library, which is also the name it is
/// loaded by: `lib<name>.so.<soversion>`, or `lib<name>.<soversion>.dylib`
/// on macOS.
pub fn shared_library(name: &str, soversion: &Soversion, os: Option<Os>) -> String {
    match os {
        Some(Os::Macos) => format!("lib{name}.{}.dylib", soversion.as_str()),
        _ => format!("lib{name}.so.{}", soversion.as_str()),
    }
}

/// The file a linker looks for with `-l<name>`, which CMake installs for a
/// shared library.
pub fn linker_name(name: &str, os: Option<Os>) -> String {
    match os {
        Some(Os::Macos) => format!("lib{name}.dylib"),
        _ => format!("lib{name}.so"),
    }
}

/// Whether fracht builds shared libraries of packages for `os`.
pub fn supports(os: Option<Os>) -> bool {
    matches!(os, Some(Os::Linux | Os::Macos))
}

/// A package as the duplication rule sees it.
#[derive(Clone, Debug)]
pub struct Node<'a> {
    pub name: &'a str,
    /// Built as a shared library. A package without code is never shared.
    pub shared: bool,
    /// Has code of its own to link: sources, or libraries that CMake builds.
    pub has_code: bool,
    pub dependencies: &'a [usize],
}

/// The packages whose code an image links in: those reached from `from`
/// through packages that are not shared, `from` included. A shared package
/// stops the walk; its code and what it reaches are in its own image.
pub fn statically_reached(nodes: &[Node<'_>], from: &[usize]) -> BTreeSet<usize> {
    let mut reached = BTreeSet::new();
    let mut pending: Vec<usize> = from.to_vec();
    while let Some(index) = pending.pop() {
        let Some(node) = nodes.get(index) else { continue };
        if node.shared || !reached.insert(index) {
            continue;
        }
        pending.extend(node.dependencies.iter().copied());
    }
    reached
}

/// Every package reached from `from`, through shared ones too.
fn reachable(nodes: &[Node<'_>], from: &[usize]) -> BTreeSet<usize> {
    let mut reached = BTreeSet::new();
    let mut pending: Vec<usize> = from.to_vec();
    while let Some(index) = pending.pop() {
        let Some(node) = nodes.get(index) else { continue };
        if reached.insert(index) {
            pending.extend(node.dependencies.iter().copied());
        }
    }
    reached
}

/// One file that is loaded when a program runs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Image {
    /// The program, or the test program, itself.
    Program,
    /// The shared library of a package.
    Library(String),
}

/// A static package whose code would be in more than one image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Duplicate {
    pub package: String,
    /// Sorted, the program first.
    pub images: Vec<Image>,
}

/// The first static package, by name, that more than one image of a
/// program reaches through static packages only. `program` is what the
/// program itself is linked from: the root package and, for the test
/// programs, its dev-dependencies. A package without code has nothing to
/// duplicate.
pub fn duplicated(nodes: &[Node<'_>], program: &[usize]) -> Option<Duplicate> {
    let mut images: Vec<(Image, BTreeSet<usize>)> =
        vec![(Image::Program, statically_reached(nodes, program))];
    for index in reachable(nodes, program) {
        let node = &nodes[index];
        if node.shared {
            let reached = statically_reached(nodes, node.dependencies);
            images.push((Image::Library(node.name.to_owned()), reached));
        }
    }
    let mut found: BTreeMap<&str, Vec<Image>> = BTreeMap::new();
    for (image, reached) in &images {
        for &index in reached {
            let node = &nodes[index];
            if node.has_code {
                found.entry(node.name).or_default().push(image.clone());
            }
        }
    }
    let (package, mut images) = found.into_iter().find(|(_, images)| images.len() > 1)?;
    images.sort();
    Some(Duplicate { package: package.to_owned(), images })
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LibrariesError {
    #[error(
        "package `{package}` is a static library that {images} would link in, \
         so its code and its global variables would exist {times} in one running program\n  \
         build `{package}` as a shared library too: {advice}"
    )]
    Duplicated { package: String, images: String, times: &'static str, advice: String },
    #[error(
        "package `{package}` is built as a shared library ({decision}), but [profile.{profile}] \
         has `link = \"static\"`, and a fully static program loads no shared library\n  \
         {advice}, or set `link = \"dynamic\"` under [profile.{profile}]"
    )]
    FullyStatic { package: String, decision: String, profile: &'static str, advice: String },
    #[error(
        "package `{package}` is built as a shared library ({decision}), but [profile.{profile}] \
         has `link = \"static-runtime\"`, which would give each shared library a C++ runtime of \
         its own\n  \
         {advice}, or set `link = \"dynamic\"` under [profile.{profile}]; \
         `fracht bundle` then ships the C++ runtime with the program"
    )]
    StaticRuntime { package: String, decision: String, profile: &'static str, advice: String },
    #[error(
        "package `{package}` is built as a shared library ({decision}), but fracht builds \
         shared libraries of packages for Linux and macOS only so far, and this build is for {target}\n  \
         {advice}"
    )]
    Unsupported { package: String, decision: String, target: String, advice: String },
}

/// Refuses a shared package where the profile or the target cannot have
/// one. `shared` holds the packages built as shared libraries, each with
/// its decision.
pub fn check_build(
    table: &LibrariesTable,
    shared: &[(&PackageName, Decision)],
    link: LinkMode,
    profile: ProfileKind,
    target: (&str, Option<Os>),
) -> Result<(), LibrariesError> {
    let Some(&(package, decision)) = shared.first() else { return Ok(()) };
    let advice = table.how_to_make_static(package, decision);
    let (package, decision_text) = (package.to_string(), decision.to_string());
    let profile = profile.dir_name();
    match link {
        LinkMode::Static => {
            return Err(LibrariesError::FullyStatic {
                package,
                decision: decision_text,
                profile,
                advice,
            });
        }
        LinkMode::StaticRuntime => {
            return Err(LibrariesError::StaticRuntime {
                package,
                decision: decision_text,
                profile,
                advice,
            });
        }
        LinkMode::Dynamic => {}
    }
    let (triple, os) = target;
    if !supports(os) {
        return Err(LibrariesError::Unsupported {
            package,
            decision: decision_text,
            target: triple.to_owned(),
            advice,
        });
    }
    Ok(())
}

/// The error for `duplicate` in the programs, or with `tests` in the test
/// programs, of `root`.
pub fn duplication_error(
    table: &LibrariesTable,
    duplicate: &Duplicate,
    root: &str,
    tests: bool,
) -> LibrariesError {
    let names: Vec<String> = duplicate
        .images
        .iter()
        .map(|image| match image {
            Image::Program if tests => format!("the test programs of `{root}`"),
            Image::Program => format!("the programs of `{root}`"),
            Image::Library(name) => format!("the shared library of `{name}`"),
        })
        .collect();
    let images = match names.split_last() {
        Some((last, [first])) => format!("both {first} and {last}"),
        Some((last, rest)) if !rest.is_empty() => format!("each of {} and {last}", rest.join(", ")),
        _ => names.concat(),
    };
    let package = duplicate.package.parse::<PackageName>().ok();
    let advice = match &package {
        Some(name) => table.how_to_make_shared(name),
        None => format!("add it to `shared` {}", table.under()),
    };
    let times = if names.len() > 2 { "more than once" } else { "twice" };
    LibrariesError::Duplicated { package: duplicate.package.clone(), images, times, advice }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    fn table(text: &str) -> LibrariesTable {
        parse_with(&format!("[libraries]\n{text}")).unwrap().libraries.unwrap_or_default()
    }

    #[test]
    fn the_root_s_list_comes_first_then_the_package_s_own_word_then_the_root_s_default() {
        let listed = table("shared = [\"geometry\"]\nstatic = [\"zlib\"]\n");
        let shared = |reason| Decision { kind: LibraryKind::Shared, reason };
        let static_ = |reason| Decision { kind: LibraryKind::Static, reason };
        assert_eq!(listed.decide(&name("geometry"), None, false), shared(Reason::Listed));
        assert_eq!(
            listed.decide(&name("geometry"), Some(LibraryKind::Static), false),
            shared(Reason::Listed)
        );
        assert_eq!(
            listed.decide(&name("zlib"), Some(LibraryKind::Shared), false),
            static_(Reason::Listed)
        );
        assert_eq!(
            listed.decide(&name("plugin-api"), Some(LibraryKind::Shared), false),
            shared(Reason::Own)
        );
        assert_eq!(listed.decide(&name("other"), None, false), static_(Reason::Unset));

        let everything = table("default = \"shared\"\nstatic = [\"zlib\"]\n");
        assert_eq!(everything.decide(&name("fmt"), None, false), shared(Reason::Default));
        assert_eq!(everything.decide(&name("zlib"), None, false), static_(Reason::Listed));
        assert_eq!(
            everything.decide(&name("fmt"), Some(LibraryKind::Static), false),
            static_(Reason::Own)
        );
        assert_eq!(
            everything.decide(&name("googletest"), None, true),
            static_(Reason::Unset),
            "a built-in package is shared only when named"
        );
        let named = table("shared = [\"googletest\"]\n");
        assert_eq!(named.decide(&name("googletest"), None, true), shared(Reason::Listed));
        assert_eq!(
            LibrariesTable::default().decide(&name("x"), None, false),
            static_(Reason::Unset)
        );
    }

    #[test]
    fn the_table_refuses_a_name_in_both_lists_and_unknown_keys() {
        for (text, expected) in [
            (
                "shared = [\"zlib\"]\nstatic = [\"zlib\"]\n",
                "`zlib` is in both `shared` and `static` under [libraries]",
            ),
            ("default = \"dynamic\"\n", "unknown variant `dynamic`"),
            ("shared = [\"Zlib\"]\n", "must start with a lowercase letter"),
            ("plugins = []\n", "unknown field `plugins`"),
        ] {
            let error = parse_with(&format!("[libraries]\n{text}")).unwrap_err().to_string();
            assert!(error.contains(expected), "{text}: {error}");
        }
        let error = parse_with("library = \"dll\"\n").unwrap_err().to_string();
        assert!(error.contains("unknown variant `dll`"), "{error}");
    }

    #[test]
    fn names_that_are_no_package_of_the_build_are_reported_in_order() {
        let listed = table("shared = [\"mesh\", \"geometry\"]\nstatic = [\"zlib\"]\n");
        let geometry = name("geometry");
        let packages: BTreeSet<&PackageName> = [&geometry].into();
        let unused: Vec<&str> = listed.unused(&packages).iter().map(|n| n.as_str()).collect();
        assert_eq!(unused, ["mesh", "zlib"]);
    }

    #[test]
    fn the_soname_holds_what_breaks_compatibility() {
        let soversion = |text: &str| Soversion::of(&text.parse().unwrap()).as_str().to_owned();
        assert_eq!(soversion("1.4.2"), "1");
        assert_eq!(soversion("12.0.0-beta.1"), "12");
        assert_eq!(soversion("0.3.7"), "0.3");
        assert_eq!(soversion("0.0.4"), "0.0.4");
        let one = Soversion::of(&"1.2.3".parse().unwrap());
        assert_eq!(shared_library("ourmodule", &one, Some(Os::Linux)), "libourmodule.so.1");
        assert_eq!(shared_library("ourmodule", &one, Some(Os::Macos)), "libourmodule.1.dylib");
        assert_eq!(linker_name("z", Some(Os::Linux)), "libz.so");
        assert_eq!(linker_name("z", Some(Os::Macos)), "libz.dylib");
        assert!(supports(Some(Os::Linux)) && supports(Some(Os::Macos)));
        assert!(!supports(Some(Os::Windows)) && !supports(None));
    }

    /// `(name, shared, has_code, dependencies)`
    fn nodes<'a>(specs: &'a [(&'a str, bool, bool, &'a [usize])]) -> Vec<Node<'a>> {
        specs
            .iter()
            .map(|&(name, shared, has_code, dependencies)| Node {
                name,
                shared,
                has_code,
                dependencies,
            })
            .collect()
    }

    #[test]
    fn a_static_package_behind_a_shared_one_is_in_that_image_only() {
        // app -> geometry (shared) -> zlib
        let graph = nodes(&[
            ("app", false, true, &[1]),
            ("geometry", true, true, &[2]),
            ("zlib", false, true, &[]),
        ]);
        assert_eq!(statically_reached(&graph, &[0]), [0].into());
        assert_eq!(statically_reached(&graph, graph[1].dependencies), [2].into());
        assert_eq!(duplicated(&graph, &[0]), None);
    }

    #[test]
    fn a_static_package_that_the_program_and_a_shared_one_reach_is_duplicated() {
        // app -> geometry (shared) -> zlib, app -> zlib
        let graph = nodes(&[
            ("app", false, true, &[1, 2]),
            ("geometry", true, true, &[2]),
            ("zlib", false, true, &[]),
        ]);
        assert_eq!(
            duplicated(&graph, &[0]),
            Some(Duplicate {
                package: "zlib".to_owned(),
                images: vec![Image::Program, Image::Library("geometry".to_owned())],
            })
        );
    }

    #[test]
    fn a_diamond_of_two_shared_packages_over_a_static_one_is_duplicated_and_a_shared_one_is_not() {
        // app -> left (shared), right (shared); both -> base
        let base_static = nodes(&[
            ("app", false, true, &[1, 2]),
            ("left", true, true, &[3]),
            ("right", true, true, &[3]),
            ("base", false, true, &[]),
        ]);
        let duplicate = duplicated(&base_static, &[0]).unwrap();
        assert_eq!(duplicate.package, "base");
        assert_eq!(
            duplicate.images,
            [Image::Library("left".to_owned()), Image::Library("right".to_owned())]
        );
        let base_shared = nodes(&[
            ("app", false, true, &[1, 2]),
            ("left", true, true, &[3]),
            ("right", true, true, &[3]),
            ("base", true, true, &[]),
        ]);
        assert_eq!(duplicated(&base_shared, &[0]), None);
        // A diamond of static packages below one shared one stays in its image.
        let below = nodes(&[
            ("app", false, true, &[1]),
            ("top", true, true, &[2, 3]),
            ("left", false, true, &[4]),
            ("right", false, true, &[4]),
            ("base", false, true, &[]),
        ]);
        assert_eq!(duplicated(&below, &[0]), None);
    }

    #[test]
    fn a_package_of_headers_only_has_nothing_to_duplicate_but_passes_on_what_it_reaches() {
        // app -> geometry (shared) -> math (headers) ; app -> math
        let headers = nodes(&[
            ("app", false, true, &[1, 2]),
            ("geometry", true, true, &[2]),
            ("math", false, false, &[]),
        ]);
        assert_eq!(duplicated(&headers, &[0]), None);
        // The headers of math call zlib, which both images then link.
        let through = nodes(&[
            ("app", false, true, &[1, 2]),
            ("geometry", true, true, &[2]),
            ("math", false, false, &[3]),
            ("zlib", false, true, &[]),
        ]);
        assert_eq!(duplicated(&through, &[0]).unwrap().package, "zlib");
    }

    #[test]
    fn the_test_program_counts_its_dev_dependencies_and_a_shared_root_is_an_image_of_its_own() {
        // app (shared) -> zlib; the tests also use mock -> zlib
        let graph = nodes(&[
            ("app", true, true, &[1]),
            ("zlib", false, true, &[]),
            ("mock", false, true, &[1]),
        ]);
        assert_eq!(duplicated(&graph, &[0]), None, "the programs only load app");
        let duplicate = duplicated(&graph, &[0, 2]).unwrap();
        assert_eq!(duplicate.package, "zlib");
        assert_eq!(duplicate.images, [Image::Program, Image::Library("app".to_owned())]);
    }

    #[test]
    fn the_messages_name_the_package_the_images_and_what_to_write() {
        let listed = table("shared = [\"geometry\"]\n");
        let duplicate = Duplicate {
            package: "zlib".to_owned(),
            images: vec![Image::Program, Image::Library("geometry".to_owned())],
        };
        assert_eq!(
            duplication_error(&listed, &duplicate, "app", false).to_string(),
            "package `zlib` is a static library that both the programs of `app` and the shared \
             library of `geometry` would link in, so its code and its global variables would \
             exist twice in one running program\n  \
             build `zlib` as a shared library too: add it to `shared` under [libraries]: \
             shared = [\"geometry\", \"zlib\"]"
        );
        let tests = duplication_error(&listed, &duplicate, "app", true).to_string();
        assert!(tests.contains("both the test programs of `app` and"), "{tests}");
        let three = Duplicate {
            images: vec![
                Image::Program,
                Image::Library("geometry".to_owned()),
                Image::Library("render".to_owned()),
            ],
            ..duplicate.clone()
        };
        assert_eq!(
            duplication_error(&listed, &three, "app", false).to_string(),
            "package `zlib` is a static library that each of the programs of `app`, the shared \
             library of `geometry` and the shared library of `render` would link in, so its code and its \
             global variables would exist more than once in one running program\n  \
             build `zlib` as a shared library too: add it to `shared` under [libraries]: \
             shared = [\"geometry\", \"zlib\"]"
        );
        let excepted = table("default = \"shared\"\nstatic = [\"zlib\"]\n");
        let error = duplication_error(&excepted, &duplicate, "app", false).to_string();
        assert!(error.ends_with("remove `zlib` from `static` under [libraries]"), "{error}");
        let at_top = LibrariesTable { manifest: Some("/w/Fracht.toml".to_owned()), ..excepted };
        let error = duplication_error(&at_top, &duplicate, "app", false).to_string();
        assert!(
            error.ends_with("remove `zlib` from `static` under [libraries] of /w/Fracht.toml"),
            "in a workspace the advice names the top: {error}"
        );

        let geometry = name("geometry");
        let listed_decision = Decision { kind: LibraryKind::Shared, reason: Reason::Listed };
        let linux = ("x86_64-pc-linux-gnu", Some(Os::Linux));
        let shared = [(&geometry, listed_decision)];
        let check = |link, target| check_build(&listed, &shared, link, ProfileKind::Dev, target);
        assert_eq!(check(LinkMode::Dynamic, linux), Ok(()));
        assert_eq!(
            check(LinkMode::Static, linux).unwrap_err().to_string(),
            "package `geometry` is built as a shared library (named in `shared` under \
             [libraries]), but [profile.dev] has `link = \"static\"`, and a fully static program \
             loads no shared library\n  \
             remove `geometry` from `shared` under [libraries], or set `link = \"dynamic\"` \
             under [profile.dev]"
        );
        let runtime = check(LinkMode::StaticRuntime, linux).unwrap_err().to_string();
        assert!(runtime.contains("a C++ runtime of its own"), "{runtime}");
        let windows = check(LinkMode::Dynamic, ("x86_64-w64-mingw32", Some(Os::Windows)));
        let windows = windows.unwrap_err().to_string();
        assert!(
            windows.contains(
                "for Linux and macOS only so far, and this build is for x86_64-w64-mingw32"
            ),
            "{windows}"
        );
        let own = Decision { kind: LibraryKind::Shared, reason: Reason::Own };
        assert_eq!(own.to_string(), "`library = \"shared\"` under its [package]");
        assert_eq!(
            listed.how_to_make_static(&geometry, own),
            "add `geometry` to `static` under [libraries]"
        );
        assert_eq!(check_build(&listed, &[], LinkMode::Static, ProfileKind::Dev, linux), Ok(()));
    }
}
