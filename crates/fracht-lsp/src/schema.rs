//! What the tables and keys of fracht's files mean, for completion and
//! hover. The parser decides what is accepted; the tests below hold this
//! description to it: every table's keys must be exactly those the parser
//! lists when it refuses an unknown one, and every value offered must parse.

use fracht_core::c_std::CYear;
use fracht_core::cxx_std::CxxStd;
use fracht_core::target::{Arch, CompilerKind, Os};

use crate::kind::FileKind;

const DOCS: &str = "https://sockel12.github.io/fracht/reference/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Manifest,
    Dependencies,
    Configuration,
    Workspaces,
}

impl Page {
    fn file(self) -> &'static str {
        match self {
            Self::Manifest => "manifest.html",
            Self::Dependencies => "specifying-dependencies.html",
            Self::Configuration => "configuration.html",
            Self::Workspaces => "workspaces.html",
        }
    }
}

#[derive(Debug)]
pub struct TableDoc {
    pub kind: FileKind,
    /// The keys that lead to the table; `*` stands for any key.
    pub path: &'static [&'static str],
    /// An element of an array of tables, as `[[bin]]`.
    pub array: bool,
    pub about: &'static str,
    pub page: Page,
    pub anchor: &'static str,
    pub keys: Keys,
}

#[derive(Debug)]
pub enum Keys {
    Fixed(&'static [KeyDoc]),
    /// Keys the user chooses, described by what they are.
    Free(&'static str),
}

#[derive(Debug)]
pub struct KeyDoc {
    pub name: &'static str,
    pub about: &'static str,
    pub values: Values,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Values {
    Any,
    Bool,
    /// TOML literals, quoted where they are strings.
    Fixed(&'static [&'static str]),
    CxxStd,
    CStd,
}

impl Values {
    pub fn literals(self) -> Vec<String> {
        match self {
            Self::Any => Vec::new(),
            Self::Bool => vec!["true".to_owned(), "false".to_owned()],
            Self::Fixed(values) => values.iter().map(|value| (*value).to_owned()).collect(),
            Self::CxxStd => years(CxxStd::ALL.iter().map(|std| std.year())),
            Self::CStd => years(CYear::ALL.iter().map(|year| year.year())),
        }
    }
}

fn years<'a>(years: impl Iterator<Item = &'a str> + Clone) -> Vec<String> {
    let strict = years.clone().map(|year| format!("\"{year}\""));
    strict.chain(years.map(|year| format!("\"gnu{year}\""))).collect()
}

impl TableDoc {
    pub fn url(&self) -> String {
        format!("{DOCS}{}#{}", self.page.file(), self.anchor)
    }

    pub fn name(&self) -> String {
        let name = self.path.join(".").replace('*', "…");
        if self.array { format!("[[{name}]]") } else { format!("[{name}]") }
    }

    pub fn key(&self, name: &str) -> Option<&'static KeyDoc> {
        match self.keys {
            Keys::Fixed(keys) => keys.iter().find(|key| key.name == name),
            Keys::Free(_) => None,
        }
    }

    fn matches(&self, path: &[String]) -> bool {
        self.path.len() == path.len()
            && self.path.iter().zip(path).all(|(pattern, key)| *pattern == "*" || pattern == key)
    }
}

/// The table at `path` in a file of `kind`. A `[[bin]]` element is at `["bin"]`.
pub fn table(kind: FileKind, path: &[String]) -> Option<&'static TableDoc> {
    let exact = TABLES.iter().filter(|table| table.kind == kind && table.matches(path));
    let mut found: Vec<&TableDoc> = exact.collect();
    found.sort_by_key(|table| table.path.iter().filter(|key| **key == "*").count());
    found.first().copied()
}

pub fn tables(kind: FileKind) -> impl Iterator<Item = &'static TableDoc> {
    TABLES.iter().filter(move |table| table.kind == kind)
}

/// The conditions offered for `[target.'cfg(…)']`, each of which parses.
pub fn conditions() -> Vec<String> {
    let mut conditions = vec!["cfg(unix)".to_owned(), "cfg(windows)".to_owned()];
    let pairs = Os::ALL
        .iter()
        .map(|(_, name)| ("os", *name))
        .chain(Arch::ALL.iter().map(|(_, name)| ("arch", *name)))
        .chain(CompilerKind::ALL.iter().map(|(_, name)| ("compiler", *name)));
    conditions.extend(pairs.map(|(key, value)| format!("cfg({key} = \"{value}\")")));
    conditions.extend(
        ["cfg(not(windows))", "cfg(all(unix, arch = \"x86_64\"))", "cfg(any(unix, windows))"]
            .map(str::to_owned),
    );
    conditions
}

const fn key(name: &'static str, about: &'static str) -> KeyDoc {
    KeyDoc { name, about, values: Values::Any }
}

const fn choice(name: &'static str, about: &'static str, values: Values) -> KeyDoc {
    KeyDoc { name, about, values }
}

const NAME: KeyDoc = key(
    "name",
    "The package's name: lowercase ASCII letters, digits, `-` and `_`, starting with a letter, at most 64 characters.",
);
const MANIFEST_TOP: &[KeyDoc] = &[
    key("package", "The package's name, version and language standards. Required."),
    key("dependencies", "The packages this one needs, by name."),
    key("dev-dependencies", "The packages only the tests need."),
    key(
        "build-dependencies",
        "The packages whose programs `[[generate]]` steps run, as `${bin:<package>}`. Never linked.",
    ),
    key(
        "system-dependencies",
        "Libraries already on the machine, by the name of their pkg-config file, such as `zlib` for `zlib.pc`.",
    ),
    key(
        "conan",
        "Has Conan install libraries for `[system-dependencies]` from a conanfile. Root package only.",
    ),
    key(
        "libraries",
        "Which packages of the build are shared libraries instead of static ones. Root package only.",
    ),
    key("build", "How the package itself is compiled."),
    key("exports", "What packages that depend on this one get, besides its headers and library."),
    key("source", "Makes the package a recipe for code downloaded from elsewhere."),
    key("profile", "Settings of the `dev` and `release` build profiles."),
    key("tools", "Version requirements for external programs such as clang-format."),
    key("run", "What the programs and test programs that fracht starts get, as `[run.env]`."),
    key("bundle", "What `fracht bundle` copies and sets besides the programs and their libraries."),
    key("bin", "A program besides `src/main.cpp` and `src/bin/`, as `[[bin]]`."),
    key("test", "A test program besides the default one, as `[[test]]`."),
    key(
        "generate",
        "A program, such as moc or protoc, that writes sources before the package is compiled, as `[[generate]]`.",
    ),
    key("target", "Settings for some systems only, as `[target.'cfg(…)'.build]`."),
    key(
        "features",
        "Named options of the package: they switch on optional dependencies, features of dependencies and `cfg(feature = \"…\")` tables.",
    ),
    key(
        "workspace",
        "Makes this manifest the top of a workspace: members that share one `Fracht.lock` and one `build/`.",
    ),
    key(
        "patch",
        "Where packages of the whole graph come from instead, by name. Top manifest only; ignored in a dependency.",
    ),
    key(
        "override",
        "A version requirement that replaces every requirement on a package in the graph. Top manifest only.",
    ),
];
const PACKAGE: &[KeyDoc] = &[
    NAME,
    key("version", "The package's version, in SemVer 2.0, such as `\"1.4.2\"`. Required."),
    choice(
        "cxx-std",
        "The oldest C++ standard the package compiles with; `gnu` selects the GNU dialect. Required if it has C++ sources.",
        Values::CxxStd,
    ),
    choice(
        "c-std",
        "The standard of the package's C sources; `gnu` selects the GNU dialect. Required if it has C sources.",
        Values::CStd,
    ),
    key("description", "Free text. No command uses it yet."),
    key("license", "Free text, by convention an SPDX expression such as `MIT`."),
    key(
        "upstream-version",
        "The upstream version of a recipe when it is not valid SemVer, such as `1.1.1w`.",
    ),
    choice(
        "library",
        "How the package's code is built when `[libraries]` of the root package does not name it: `\"static\"`, the default, or `\"shared\"`.",
        LIBRARY_KINDS,
    ),
];
const LIBRARY_KINDS: Values = Values::Fixed(&["\"static\"", "\"shared\""]);
const LIBRARIES: &[KeyDoc] = &[
    choice(
        "default",
        "How the packages that neither list nor their own `library` name are built: `\"static\"`, the default, or `\"shared\"`.",
        LIBRARY_KINDS,
    ),
    key("shared", "Packages built as shared libraries, `lib<name>.so`, such as `[\"geometry\"]`."),
    key("static", "Packages built as static libraries even with `default = \"shared\"`."),
];
const DEPENDENCY: &[KeyDoc] = &[
    key("version", "The versions accepted, such as `\"10.2\"`, `\"~1.8\"` or `\">=1.12, <2\"`."),
    key(
        "registry",
        "The registry to take the package from, as named in `config.toml`. Combines only with `version` and the feature keys.",
    ),
    key(
        "path",
        "A directory with the package, relative to this manifest. Combines only with `version` and the feature keys.",
    ),
    key("git", "A git repository with the package. Needs exactly one of `tag`, `rev` or `branch`."),
    key("tag", "The tag of a `git` dependency."),
    key("rev", "The commit of a `git` dependency."),
    key("branch", "The branch of a `git` dependency, which moves only on `fracht update`."),
    key("url", "A `.tar.gz` package archive to download. Needs `sha256`; no `version`."),
    key("sha256", "The SHA-256 of the `url` archive, 64 hexadecimal digits."),
    choice(
        "optional",
        "Only a feature of this package that lists `dep:<name>` switches the dependency on. Not in `[dev-dependencies]`.",
        Values::Bool,
    ),
    key("features", "Features of the dependency to switch on, such as `[\"tls\"]`."),
    choice(
        "default-features",
        "`false` leaves the dependency's `default` feature off, unless another user switches it on.",
        Values::Bool,
    ),
    key(
        "workspace",
        "`true` takes the dependency from `[workspace.dependencies]` of the workspace's top; only `features` and `optional` may be added.",
    ),
];
const PATCH: &[KeyDoc] = &[
    key(
        "version",
        "With `registry`: the versions of it to take. With `path` or `git`: checked against the package there.",
    ),
    key("registry", "The registry to take the package from, as named in `config.toml`."),
    key("path", "A directory with the package, relative to this manifest."),
    key("git", "A git repository with the package. Needs exactly one of `tag`, `rev` or `branch`."),
    key("tag", "The tag of a `git` patch."),
    key("rev", "The commit of a `git` patch."),
    key("branch", "The branch of a `git` patch, which moves only on `fracht update`."),
    key("url", "A `.tar.gz` package archive to download. Needs `sha256`."),
    key("sha256", "The SHA-256 of the `url` archive, 64 hexadecimal digits."),
];
const WORKSPACE: &[KeyDoc] = &[
    key(
        "members",
        "The directories of the member packages, relative to this manifest; `*` stands for any part of one name, as in `\"libs/*\"`.",
    ),
    key(
        "exclude",
        "Directories below the top whose packages are no members, even where `members` matches them.",
    ),
    key(
        "package",
        "Values that members take with `{ workspace = true }`, as `[workspace.package]`.",
    ),
    key(
        "dependencies",
        "Dependencies that members take with `name = { workspace = true }`, as `[workspace.dependencies]`.",
    ),
];
const WORKSPACE_PACKAGE: &[KeyDoc] = &[
    key("version", "The version members take with `version = { workspace = true }`."),
    key("license", "The license members take with `license = { workspace = true }`."),
    choice(
        "cxx-std",
        "The C++ standard members take with `cxx-std = { workspace = true }`.",
        Values::CxxStd,
    ),
    choice(
        "c-std",
        "The C standard members take with `c-std = { workspace = true }`.",
        Values::CStd,
    ),
];
const CONAN: &[KeyDoc] = &[
    key(
        "conanfile",
        "The `conanfile.txt` or `conanfile.py` that `conan install` reads, relative to the package root. Required.",
    ),
    key(
        "profile",
        "The Conan profile of the machine the program runs on, by name or path. Also the build profile unless `build-profile` is written.",
    ),
    key(
        "build-profile",
        "The Conan profile of the machine that builds (`-pr:b`), by name or path, as for a cross build. Defaults to `profile`.",
    ),
];
const RUN: &[KeyDoc] = &[key(
    "env",
    "Variables for the programs and test programs that `fracht run` and `fracht test` start.",
)];
const BUNDLE: &[KeyDoc] = &[
    key("copy", "A file or directory to copy into the bundle, as `[[bundle.copy]]`."),
    key("env", "Variables that the start script of each program in the bundle sets."),
];
const BUNDLE_COPY: &[KeyDoc] = &[
    key(
        "from",
        "A path inside the package, or `${env:NAME}` with an optional path after it: a variable of the run environment. Required.",
    ),
    key("to", "Where it goes, relative to the bundle. Required."),
];
const PROFILE: &[KeyDoc] = &[
    choice(
        "opt-level",
        "The optimization level: `-O0` to `-O3`, or `-Os` for `\"s\"`. Above 0 also defines `NDEBUG`.",
        Values::Fixed(&["0", "1", "2", "3", "\"s\""]),
    ),
    choice("debug", "Whether to compile with `-g`.", Values::Bool),
    choice(
        "link",
        "`\"dynamic\"` links as usual, `\"static-runtime\"` links the C++ runtime statically (GNU toolchains), `\"static\"` links everything statically (reliable with musl).",
        Values::Fixed(&["\"dynamic\"", "\"static-runtime\"", "\"static\""]),
    ),
    key("defines", "Macros for compiling every package of the build."),
    key("flags", "Compiler flags for every package of the build."),
    key("link-flags", "Linker flags for every program and test program."),
];
const TOOLS: &[KeyDoc] = &[
    key("clang-format", "The versions of clang-format that `fracht fmt` accepts."),
    key("clang-tidy", "The versions of clang-tidy that `fracht tidy` accepts."),
    key(
        "clang-apply-replacements",
        "The versions of clang-apply-replacements that `fracht tidy --fix` accepts.",
    ),
    key("cmake", "The versions of CMake accepted for packages built with CMake."),
    key("conan", "The versions of Conan accepted for `[conan]`."),
    key("git", "The versions of git wanted for git dependencies. Not enforced."),
];
const SYSTEM: KeyDoc = choice(
    "system",
    "`\"native\"` lets fracht compile the package; `\"cmake\"` builds it with CMake.",
    Values::Fixed(&["\"native\"", "\"cmake\""]),
);
const SOURCES: KeyDoc = key(
    "sources",
    "Source files, relative to the package or, for a recipe, to the downloaded code. Patterns with `*` and `**`. Ends the fixed layout.",
);
const EXCLUDE: KeyDoc = key(
    "exclude",
    "Source files not to compile, as paths or patterns. Not for `system = \"cmake\"`.",
);
const BUILD_INCLUDE_DIRS: KeyDoc = key(
    "include-dirs",
    "Public include directories that dependents get. Only for a package that names its `sources`, and for a recipe.",
);
const PRIVATE_INCLUDE_DIRS: KeyDoc = key(
    "private-include-dirs",
    "Include directories used only to compile this package. Only for a package that names its `sources`.",
);
const BUILD_DEFINES: KeyDoc =
    key("defines", "Macros for compiling this package. Takes placeholders such as `${version}`.");
const BUILD_FLAGS: KeyDoc = key("flags", "Compiler flags for this package. Takes placeholders.");
const BUILD_LINK_FLAGS: KeyDoc = key(
    "link-flags",
    "Linker flags for this package's programs, when it is the package being built. Only for the fixed layout. Takes placeholders.",
);
const CMAKE: KeyDoc = key("cmake", "Settings for a package built with CMake, as `[build.cmake]`.");
const BUILD_TEST: KeyDoc =
    key("test", "Settings for compiling the package's own tests, as `[build.test]`.");
const BUILD: &[KeyDoc] = &[
    SYSTEM,
    SOURCES,
    EXCLUDE,
    BUILD_INCLUDE_DIRS,
    PRIVATE_INCLUDE_DIRS,
    BUILD_DEFINES,
    BUILD_FLAGS,
    BUILD_LINK_FLAGS,
    CMAKE,
    BUILD_TEST,
];
const OPTIONS: KeyDoc = key(
    "options",
    "CMake cache entries, passed as `-D<name>=<value>`; not the settings fracht makes itself, such as `CMAKE_BUILD_TYPE`. Needs `system = \"cmake\"`.",
);
const BUILD_CMAKE: &[KeyDoc] = &[
    OPTIONS,
    key(
        "minimum",
        "The oldest CMake that can build the package: one to three numbers, such as `\"3.10\"`. Needs `system = \"cmake\"`.",
    ),
    key(
        "source-dir",
        "The directory with the top-level `CMakeLists.txt`, if not the package root. Not in `build/dev`, `build/release` or `build/package`.",
    ),
];
const TEST_DEFINES: KeyDoc =
    key("defines", "Macros for the test sources, after those of `[build]`. Takes placeholders.");
const TEST_FLAGS: KeyDoc = key(
    "flags",
    "Compiler flags for the test sources, after those of `[build]`. Takes placeholders.",
);
const BUILD_TESTS: &[KeyDoc] = &[TEST_DEFINES, TEST_FLAGS];
const EXPORTS_DEFINES: KeyDoc = key(
    "defines",
    "Macros for compiling this package and everything that depends on it. Takes placeholders.",
);
const EXPORTS_FLAGS: KeyDoc = key(
    "flags",
    "Compiler flags for this package and everything that depends on it. Takes placeholders.",
);
const EXPORTS_LINK_FLAGS: KeyDoc = key(
    "link-flags",
    "Linker flags for every program that contains this package. Takes placeholders.",
);
const SYSTEM_LIBS: KeyDoc = key(
    "system-libs",
    "System libraries to link, by name, as `-l<name>`. `\"pthread\"` becomes `-pthread`.",
);
const LIBS: KeyDoc = key(
    "libs",
    "CMake builds only: the static libraries the build installs, without `lib` and `.a`, in link order.",
);
const EXPORT_MODULES: KeyDoc = key(
    "pkg-config",
    "CMake builds only: modules of the `.pc` files the build installs, such as `[\"spdlog\"]`. The libraries in link order, the defines, the include directories and the system libraries come from them and from the modules they require; `libs`, `defines` and `system-libs` beside them are added.",
);
const EXPORTS: &[KeyDoc] = &[
    EXPORTS_DEFINES,
    SYSTEM_LIBS,
    EXPORTS_FLAGS,
    EXPORTS_LINK_FLAGS,
    LIBS,
    EXPORT_MODULES,
    key("include-dirs", "CMake builds only: include directories below the install prefix."),
];
const TARGET: &[KeyDoc] = &[
    key("build", "Adds to `[build]` where the condition holds."),
    key("exports", "Adds to `[exports]` where the condition holds."),
    key(
        "system-dependencies",
        "Adds to `[system-dependencies]` where the condition holds, replacing an entry of the same name.",
    ),
    key(
        "run",
        "Adds to `[run.env]` where the condition holds, replacing a variable of the same name.",
    ),
    key("bundle", "Adds to `[bundle]` where the condition holds."),
    key(
        "generate",
        "Steps that exist only where the condition holds, as `[[target.'cfg(…)'.generate]]`; their names are unique across the package.",
    ),
    key(
        "conan",
        "Replaces `profile` or `build-profile` of `[conan]` where the condition holds. `conanfile` cannot be conditional.",
    ),
    key(
        "dependencies",
        "Dependencies that are built and linked only where the condition holds; resolved and locked on every system.",
    ),
    key(
        "dev-dependencies",
        "Dependencies of the tests that count only where the condition holds; resolved and locked on every system.",
    ),
    key(
        "build-dependencies",
        "Packages whose programs the steps run, built only where the condition holds for the target; resolved and locked on every system.",
    ),
];
const TARGET_CONAN: &[KeyDoc] = &[
    key(
        "profile",
        "Replaces `profile` of `[conan]` where the condition holds: the Conan profile of the machine the program runs on.",
    ),
    key(
        "build-profile",
        "Replaces `build-profile` of `[conan]` where the condition holds: the Conan profile of the machine that builds.",
    ),
];
const SYSTEM_DEPENDENCY: &[KeyDoc] = &[
    key(
        "version",
        "The versions accepted, such as `\">=1.2\"`, checked against the leading numbers of the file's `Version:`. Required.",
    ),
    key(
        "pkg-config",
        "The module names to try instead of the key, in order; the first found is used, such as `[\"boost-filesystem\", \"boost_filesystem\"]`.",
    ),
];
const TARGET_BUILD: &[KeyDoc] = &[
    BUILD_DEFINES,
    BUILD_FLAGS,
    BUILD_LINK_FLAGS,
    EXCLUDE,
    key("sources", "Sources added to those of `[build]`, which the package must name."),
    CMAKE,
    BUILD_TEST,
];
const TARGET_EXPORTS: &[KeyDoc] =
    &[EXPORTS_DEFINES, EXPORTS_FLAGS, EXPORTS_LINK_FLAGS, SYSTEM_LIBS, LIBS, EXPORT_MODULES];
const SOURCE: &[KeyDoc] = &[
    key("url", "Where to download the code: a `.tar.gz` file."),
    key("sha256", "The SHA-256 of the file, 64 hexadecimal digits. Required."),
    key(
        "strip-prefix",
        "The leading directory in the archive to drop, such as `fmt-10.2.1`. Without it, a single wrapping directory is dropped.",
    ),
];
const PROGRAM: &[KeyDoc] = &[
    NAME,
    key(
        "sources",
        "Required. Paths or patterns relative to the package root, such as `\"tools/pack/**\"`.",
    ),
];
const GENERATE: &[KeyDoc] = &[
    key(
        "name",
        "Required. Names the step in messages and the directory of its outputs, `build/<profile>/generated/<package>/<name>/`.",
    ),
    key(
        "tool",
        "Required. A program found in `PATH`, such as `\"moc\"`, or a file, relative to the package unless absolute; takes `${pkg-config:<module>:<variable>}` and `${package-dir}`. Or `\"${bin:<package>}\"` alone: a program that fracht builds from `[build-dependencies]`.",
    ),
    key(
        "for-each",
        "A pattern inside the package, such as `\"include/**/*.hpp\"`: the tool runs once for each matching file. Or `inputs`.",
    ),
    key(
        "containing",
        "With `for-each`: only the files that have one of these words as an identifier, such as `[\"Q_OBJECT\"]`.",
    ),
    key(
        "inputs",
        "Files and patterns inside the package that the tool reads: it runs once for all. Or `for-each`.",
    ),
    key(
        "args",
        "The arguments, one per entry, no shell. Takes `${input}`, `${stem}`, `${output}`, `${output:<n>}`, `${output-dir}`, `${depfile}`, `${package-dir}` and `${bin:<package>}` or `${bin:<package>:<program>}`. `${depfile}` is a file for the tool to write the files it read into, as make rules: `protoc --dependency_out=${depfile}`; fracht then runs the step again when one of them changes.",
    ),
    key(
        "outputs",
        "Required. The files the tool writes, below the step's directory; takes `${stem}`. Sources are compiled into the package, other files' directories are include directories.",
    ),
    choice(
        "public",
        "Whether the headers the step writes are on the include path of the packages that use this package, as its `include/` is. Default `false`.",
        Values::Bool,
    ),
];
const SETTINGS_TOP: &[KeyDoc] = &[
    key("registries", "The registries, by name. `default` serves dependencies that name none."),
    key("mirrors", "URL prefixes and what to fetch instead."),
    key("http", "Proxy, certificate authorities and time limit for downloads."),
];
const REGISTRY: &[KeyDoc] = &[
    key("index", "URL of the index root, or a directory, relative to this file's directory."),
    choice(
        "auth",
        "How to send credentials: `none`, `bearer`, `basic`, or the token alone in the header `<Name>`.",
        Values::Fixed(&["\"none\"", "\"bearer\"", "\"basic\"", "\"header:X-JFrog-Art-Api\""]),
    ),
];
const HTTP: &[KeyDoc] = &[
    key(
        "proxy",
        "Proxy URL for all requests, instead of `HTTPS_PROXY` and the like. \
         Only in your own `config.toml`; a package's is ignored.",
    ),
    key(
        "ca-bundle",
        "A PEM file with the certificate authorities to trust instead of the built-in ones, \
         relative to this file's directory. Only in your own `config.toml`; a package's is ignored.",
    ),
    key("timeout-seconds", "Time limit for one request, 300 seconds unless set."),
];
const CREDENTIALS_TOP: &[KeyDoc] =
    &[key("registries", "Credentials by registry name, as in `config.toml`.")];
const CREDENTIAL: &[KeyDoc] = &[
    key("token", "The token, for `bearer` and `header:<Name>`, or the password for `basic`."),
    key("username", "The user name, for `basic`."),
    key("password", "The password, for `basic`."),
    key("index", "The index these credentials may go to; only its scheme, host and port count."),
];

const fn manifest(
    path: &'static [&'static str],
    anchor: &'static str,
    about: &'static str,
    keys: Keys,
) -> TableDoc {
    TableDoc {
        kind: FileKind::Manifest,
        path,
        array: false,
        about,
        page: Page::Manifest,
        anchor,
        keys,
    }
}

const fn dependencies(path: &'static [&'static str], about: &'static str, keys: Keys) -> TableDoc {
    TableDoc {
        kind: FileKind::Manifest,
        path,
        array: false,
        about,
        page: Page::Dependencies,
        anchor: "forms",
        keys,
    }
}

const fn configuration(
    kind: FileKind,
    path: &'static [&'static str],
    anchor: &'static str,
    about: &'static str,
    keys: Keys,
) -> TableDoc {
    TableDoc { kind, path, array: false, about, page: Page::Configuration, anchor, keys }
}

const PROFILE_ABOUT: &str =
    "Settings of a build profile: `dev` for `fracht build`, `release` for `--release`.";

const fn workspace(
    path: &'static [&'static str],
    anchor: &'static str,
    about: &'static str,
    keys: Keys,
) -> TableDoc {
    TableDoc {
        kind: FileKind::Manifest,
        path,
        array: false,
        about,
        page: Page::Workspaces,
        anchor,
        keys,
    }
}

static TABLES: &[TableDoc] = &[
    workspace(
        &["workspace"],
        "the-workspace-table",
        "Makes this manifest the top of a workspace: its members share one `Fracht.lock` and one `build/`.",
        Keys::Fixed(WORKSPACE),
    ),
    workspace(
        &["workspace", "package"],
        "the-workspacepackage-table",
        "Values that members take with `{ workspace = true }`.",
        Keys::Fixed(WORKSPACE_PACKAGE),
    ),
    workspace(
        &["workspace", "dependencies"],
        "the-workspacedependencies-table",
        "Dependencies that members take with `name = { workspace = true }`; a `path` is relative to the top.",
        Keys::Free("a package name"),
    ),
    workspace(
        &["workspace", "dependencies", "*"],
        "the-workspacedependencies-table",
        "A dependency that members take with `{ workspace = true }`.",
        Keys::Fixed(DEPENDENCY),
    ),
    manifest(
        &[],
        "",
        "`Fracht.toml` describes a package. Only `[package]` is required.",
        Keys::Fixed(MANIFEST_TOP),
    ),
    manifest(
        &["package"],
        "package",
        "The package's name, version and language standards.",
        Keys::Fixed(PACKAGE),
    ),
    manifest(
        &["dependencies"],
        "dependencies-and-dev-dependencies",
        "The packages this one needs: a name and a version requirement, or a table.",
        Keys::Free("a package name"),
    ),
    manifest(
        &["dev-dependencies"],
        "dependencies-and-dev-dependencies",
        "The packages only the tests need. They are not passed on to dependents.",
        Keys::Free("a package name"),
    ),
    manifest(
        &["build-dependencies"],
        "build-dependencies",
        "The packages whose programs `[[generate]]` steps run. fracht builds them for the machine that builds; they are never linked.",
        Keys::Free("a package name"),
    ),
    dependencies(
        &["dependencies", "*"],
        "A dependency: from a registry, a directory, git or an archive.",
        Keys::Fixed(DEPENDENCY),
    ),
    dependencies(
        &["dev-dependencies", "*"],
        "A dependency of the tests: from a registry, a directory, git or an archive.",
        Keys::Fixed(DEPENDENCY),
    ),
    dependencies(
        &["build-dependencies", "*"],
        "A package whose programs the steps run: from a registry, a directory, git or an archive.",
        Keys::Fixed(DEPENDENCY),
    ),
    manifest(
        &["patch"],
        "patch",
        "Where packages come from for the whole graph, whoever depends on them: a name and a table with `path`, `git`, `url`, or `version` with `registry`.",
        Keys::Free("a package name"),
    ),
    manifest(
        &["patch", "*"],
        "patch",
        "Where this package comes from for every package of the graph that depends on it. Its version must satisfy every requirement on it.",
        Keys::Fixed(PATCH),
    ),
    manifest(
        &["override"],
        "override",
        "Version requirements, such as `\"11.0.2\"` or `\"=11.0.2\"`, that replace every requirement on a package in the graph, this package's own included.",
        Keys::Free("a package name"),
    ),
    manifest(
        &["system-dependencies"],
        "system-dependencies",
        "Libraries already on the machine, read from their pkg-config files: a module name and a version requirement, or a table.",
        Keys::Free("a pkg-config module name"),
    ),
    manifest(
        &["system-dependencies", "*"],
        "system-dependencies",
        "A library already on the machine, found through its pkg-config file.",
        Keys::Fixed(SYSTEM_DEPENDENCY),
    ),
    manifest(
        &["conan"],
        "conan",
        "Has Conan install libraries: fracht runs `conan install` when the conanfile or the profile changed, searches the `.pc` files it generates first and starts programs with its run environment.",
        Keys::Fixed(CONAN),
    ),
    manifest(
        &["libraries"],
        "libraries",
        "Which packages the build makes shared libraries: those of `shared`, then those whose own `library` says so, then all with `default = \"shared\"`.",
        Keys::Fixed(LIBRARIES),
    ),
    manifest(
        &["run"],
        "runenv",
        "What the programs and test programs that fracht starts get.",
        Keys::Fixed(RUN),
    ),
    manifest(
        &["run", "env"],
        "runenv",
        "Variables for the programs and test programs that fracht starts; `${package-dir}` is this package's directory. A value already set in the environment wins.",
        Keys::Free("an environment variable"),
    ),
    manifest(
        &["bundle"],
        "bundle",
        "What `fracht bundle` copies and sets besides the programs and their libraries.",
        Keys::Fixed(BUNDLE),
    ),
    manifest(
        &["bundle", "env"],
        "bundleenv",
        "Variables that the start scripts of the bundle set; `${bundle-dir}` is the bundle's directory wherever it is.",
        Keys::Free("an environment variable"),
    ),
    TableDoc {
        kind: FileKind::Manifest,
        path: &["bundle", "copy"],
        array: true,
        about: "A file or directory that `fracht bundle` copies into the bundle.",
        page: Page::Manifest,
        anchor: "bundlecopy",
        keys: Keys::Fixed(BUNDLE_COPY),
    },
    manifest(
        &["features"],
        "features",
        "Each feature with the features it switches on as well; `default` is on unless switched off.",
        Keys::Free("a feature name"),
    ),
    manifest(
        &["profile"],
        "profiledev-and-profilerelease",
        "The build profiles.",
        Keys::Fixed(&[
            key("dev", "The profile of `fracht build`: `-O0 -g` unless set."),
            key("release", "The profile of `fracht build --release`: `-O2`, `NDEBUG` unless set."),
        ]),
    ),
    manifest(
        &["profile", "*"],
        "profiledev-and-profilerelease",
        PROFILE_ABOUT,
        Keys::Fixed(PROFILE),
    ),
    manifest(
        &["tools"],
        "tools",
        "Version requirements for external programs, by program name.",
        Keys::Fixed(TOOLS),
    ),
    manifest(
        &["build"],
        "build",
        "How the package is compiled. Every key is optional.",
        Keys::Fixed(BUILD),
    ),
    manifest(
        &["build", "cmake"],
        "buildcmake",
        "Settings for a package built with CMake.",
        Keys::Fixed(BUILD_CMAKE),
    ),
    manifest(
        &["build", "cmake", "options"],
        "buildcmake",
        "CMake cache entries.",
        Keys::Free("a CMake cache entry"),
    ),
    manifest(
        &["build", "test"],
        "buildtest",
        "Settings for compiling the package's own test sources.",
        Keys::Fixed(BUILD_TESTS),
    ),
    manifest(
        &["exports"],
        "exports",
        "What dependents get besides headers and library.",
        Keys::Fixed(EXPORTS),
    ),
    manifest(
        &["target"],
        "target",
        "Settings for some systems only.",
        Keys::Free("a condition such as 'cfg(unix)'"),
    ),
    manifest(
        &["target", "*"],
        "conditions",
        "Settings where the condition holds.",
        Keys::Fixed(TARGET),
    ),
    manifest(
        &["target", "*", "build"],
        "what-can-be-conditional",
        "Adds to `[build]` where the condition holds.",
        Keys::Fixed(TARGET_BUILD),
    ),
    manifest(
        &["target", "*", "build", "cmake"],
        "what-can-be-conditional",
        "Replaces options of `[build.cmake]` where the condition holds.",
        Keys::Fixed(&[OPTIONS]),
    ),
    manifest(
        &["target", "*", "build", "cmake", "options"],
        "what-can-be-conditional",
        "CMake cache entries.",
        Keys::Free("a CMake cache entry"),
    ),
    manifest(
        &["target", "*", "build", "test"],
        "what-can-be-conditional",
        "Adds to `[build.test]` where the condition holds.",
        Keys::Fixed(BUILD_TESTS),
    ),
    manifest(
        &["target", "*", "system-dependencies"],
        "what-can-be-conditional",
        "Adds to `[system-dependencies]` where the condition holds.",
        Keys::Free("a pkg-config module name"),
    ),
    manifest(
        &["target", "*", "system-dependencies", "*"],
        "system-dependencies",
        "A library already on the machine, where the condition holds.",
        Keys::Fixed(SYSTEM_DEPENDENCY),
    ),
    manifest(
        &["target", "*", "exports"],
        "what-can-be-conditional",
        "Adds to `[exports]` where the condition holds.",
        Keys::Fixed(TARGET_EXPORTS),
    ),
    manifest(
        &["target", "*", "run"],
        "what-can-be-conditional",
        "Adds to `[run.env]` where the condition holds.",
        Keys::Fixed(RUN),
    ),
    manifest(
        &["target", "*", "run", "env"],
        "what-can-be-conditional",
        "Variables for the programs and test programs that fracht starts, where the condition holds; they replace those of `[run.env]` with the same name.",
        Keys::Free("an environment variable"),
    ),
    manifest(
        &["target", "*", "bundle"],
        "what-can-be-conditional",
        "Adds to `[bundle]` where the condition holds.",
        Keys::Fixed(BUNDLE),
    ),
    manifest(
        &["target", "*", "bundle", "env"],
        "what-can-be-conditional",
        "Variables that the start scripts of the bundle set where the condition holds; they replace those of `[bundle.env]` with the same name.",
        Keys::Free("an environment variable"),
    ),
    TableDoc {
        kind: FileKind::Manifest,
        path: &["target", "*", "bundle", "copy"],
        array: true,
        about: "A file or directory that `fracht bundle` copies into the bundle where the condition holds.",
        page: Page::Manifest,
        anchor: "what-can-be-conditional",
        keys: Keys::Fixed(BUNDLE_COPY),
    },
    TableDoc {
        kind: FileKind::Manifest,
        path: &["target", "*", "generate"],
        array: true,
        about: "A program that writes sources before the package is compiled, where the condition holds.",
        page: Page::Manifest,
        anchor: "what-can-be-conditional",
        keys: Keys::Fixed(GENERATE),
    },
    manifest(
        &["target", "*", "conan"],
        "what-can-be-conditional",
        "Replaces the profiles of `[conan]` where the condition holds.",
        Keys::Fixed(TARGET_CONAN),
    ),
    manifest(
        &["target", "*", "dependencies"],
        "what-can-be-conditional",
        "Packages built and linked only where the condition holds, which names no feature. Every system resolves and locks them.",
        Keys::Free("a package name"),
    ),
    manifest(
        &["target", "*", "dev-dependencies"],
        "what-can-be-conditional",
        "Packages only the tests need, where the condition holds. Every system resolves and locks them.",
        Keys::Free("a package name"),
    ),
    manifest(
        &["target", "*", "build-dependencies"],
        "what-can-be-conditional",
        "Packages whose programs the steps run, built where the condition holds for the target. Every system resolves and locks them.",
        Keys::Free("a package name"),
    ),
    dependencies(
        &["target", "*", "dependencies", "*"],
        "A conditional dependency: the same source and requirement as its other entries.",
        Keys::Fixed(DEPENDENCY),
    ),
    dependencies(
        &["target", "*", "dev-dependencies", "*"],
        "A conditional dependency of the tests: the same source and requirement as its other entries.",
        Keys::Fixed(DEPENDENCY),
    ),
    dependencies(
        &["target", "*", "build-dependencies", "*"],
        "A conditional build-dependency: the same source and requirement as its other entries.",
        Keys::Fixed(DEPENDENCY),
    ),
    manifest(
        &["source"],
        "source",
        "Makes the package a recipe for code someone else maintains.",
        Keys::Fixed(SOURCE),
    ),
    TableDoc {
        kind: FileKind::Manifest,
        path: &["bin"],
        array: true,
        about: "A program whose sources lie outside `src/main.cpp` and `src/bin/`.",
        page: Page::Manifest,
        anchor: "bin-and-test",
        keys: Keys::Fixed(PROGRAM),
    },
    TableDoc {
        kind: FileKind::Manifest,
        path: &["test"],
        array: true,
        about: "A test program besides the default one, from files below `tests/`.",
        page: Page::Manifest,
        anchor: "bin-and-test",
        keys: Keys::Fixed(PROGRAM),
    },
    TableDoc {
        kind: FileKind::Manifest,
        path: &["generate"],
        array: true,
        about: "A program that writes sources before the package is compiled, once per matching file or once for all inputs.",
        page: Page::Manifest,
        anchor: "generate",
        keys: Keys::Fixed(GENERATE),
    },
    configuration(
        FileKind::Settings,
        &[],
        "files",
        "fracht's settings: registries, mirrors and HTTP.",
        Keys::Fixed(SETTINGS_TOP),
    ),
    configuration(
        FileKind::Settings,
        &["registries"],
        "registriesname",
        "The registries, by name.",
        Keys::Free("a registry name"),
    ),
    configuration(
        FileKind::Settings,
        &["registries", "*"],
        "registriesname",
        "Where a registry is and how to authenticate to it.",
        Keys::Fixed(REGISTRY),
    ),
    configuration(
        FileKind::Settings,
        &["mirrors"],
        "mirrors",
        "URL prefixes and their replacements; the longest matching prefix wins.",
        Keys::Free("a URL prefix"),
    ),
    configuration(
        FileKind::Settings,
        &["http"],
        "http",
        "Settings for every download.",
        Keys::Fixed(HTTP),
    ),
    configuration(
        FileKind::Credentials,
        &[],
        "credentials",
        "Tokens and passwords of the user. Never in a package.",
        Keys::Fixed(CREDENTIALS_TOP),
    ),
    configuration(
        FileKind::Credentials,
        &["registries"],
        "credentials",
        "Credentials by registry name.",
        Keys::Free("a registry name"),
    ),
    configuration(
        FileKind::Credentials,
        &["registries", "*"],
        "credentials",
        "The credentials of one registry.",
        Keys::Fixed(CREDENTIAL),
    ),
];

#[cfg(test)]
mod tests {
    use fracht_core::manifest::Manifest;
    use fracht_core::settings::{Credentials, Settings};
    use fracht_core::target::Cfg;

    use super::*;

    const MINIMAL: &str = "[package]\nname = \"hello\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
    const PROBE: &str = "zzz-probe";
    const CMAKE_SYSTEM: &str = "[build]\nsystem = \"cmake\"\n";

    fn parse(kind: FileKind, text: &str) -> Result<(), String> {
        let full = match kind {
            FileKind::Manifest if !text.contains("[package]") => format!("{text}\n{MINIMAL}"),
            _ => text.to_owned(),
        };
        let error = match kind {
            FileKind::Manifest => Manifest::parse(&full).err().map(|error| error.to_string()),
            FileKind::Settings => Settings::parse(&full).err().map(|error| error.to_string()),
            FileKind::Credentials => Credentials::parse(&full).err().map(|error| error.to_string()),
        };
        error.map_or(Ok(()), Err)
    }

    fn header(table: &TableDoc) -> String {
        let path: Vec<&str> = table
            .path
            .iter()
            .enumerate()
            .map(|(at, key)| match (*key, table.path.first()) {
                ("*", Some(&"target")) if at == 1 => "'cfg(unix)'",
                ("*", Some(&"profile")) => "release",
                ("*", _) if at > 0 => "x",
                (key, _) => key,
            })
            .collect();
        match (path.is_empty(), table.array) {
            _ if path == ["package"] => {
                "[package]\nname = \"hello\"\nversion = \"0.1.0\"\n".to_owned()
            }
            (true, _) => String::new(),
            (false, true) => format!("[[{}]]\n", path.join(".")),
            (false, false) => format!("[{}]\n", path.join(".")),
        }
    }

    /// The words in backquotes after the first, which is the probe: the
    /// keys serde lists for an unknown field, and those fracht lists for
    /// an unknown key in a target table.
    fn listed(message: &str) -> Vec<String> {
        let mut quoted: Vec<String> =
            message.split('`').skip(1).step_by(2).skip(1).map(str::to_owned).collect();
        quoted.sort();
        quoted
    }

    #[test]
    fn every_described_table_has_exactly_the_keys_the_parser_accepts() {
        let mut probed = 0;
        for table in TABLES {
            let Keys::Fixed(keys) = table.keys else { continue };
            let text = format!("{}{PROBE} = \"1\"\n", header(table));
            let error = parse(table.kind, &text).unwrap_err();
            assert!(error.contains(PROBE), "{text}: {error}");
            let mut described: Vec<String> = keys.iter().map(|key| key.name.to_owned()).collect();
            described.sort();
            assert_eq!(listed(&error), described, "{} in {:?}: {error}", table.name(), table.kind);
            probed += 1;
        }
        assert_eq!(probed, 45);
    }

    #[test]
    fn every_table_with_keys_of_its_own_choosing_takes_any_key() {
        for table in TABLES {
            let Keys::Free(_) = table.keys else { continue };
            let value = match table.path {
                ["dependencies" | "dev-dependencies" | "build-dependencies" | "override"]
                | ["target", _, "dependencies" | "dev-dependencies" | "build-dependencies"]
                | ["workspace", "dependencies"] => "\"1\"",
                ["patch"] => "{ path = \"../x\" }",
                ["system-dependencies"] | ["target", _, "system-dependencies"] => "\"1\"",
                ["registries"] if table.kind == FileKind::Settings => "{ index = \"i\" }",
                ["registries"] => "{ token = \"t\" }",
                ["target"] => "{}",
                ["features"] => "[]",
                _ => "\"v\"",
            };
            let key = match table.path {
                ["target"] => "'cfg(unix)'",
                [.., "env"] => "ANY_KEY",
                _ => "any-key",
            };
            let cmake = if table.path.ends_with(&["options"]) { CMAKE_SYSTEM } else { "" };
            let text = format!("{cmake}{}{key} = {value}\n", header(table));
            parse(table.kind, &text).unwrap_or_else(|error| panic!("{text}: {error}"));
        }
    }

    #[test]
    fn every_value_offered_is_accepted_and_every_choice_is_offered() {
        for table in TABLES {
            let Keys::Fixed(keys) = table.keys else { continue };
            for key in keys.iter().filter(|key| key.values != Values::Any) {
                let (before, index) = match table.path {
                    ["registries", "*"] => ("", "index = \"i\"\n"),
                    // An optional dependency needs a feature that switches it on.
                    ["dependencies", "*"] | ["target", _, "dependencies", "*"] => {
                        ("[features]\nf = [\"x/y\"]\n", "version = \"1\"\n")
                    }
                    ["dev-dependencies" | "build-dependencies", "*"]
                    | ["target", _, "dev-dependencies" | "build-dependencies", "*"]
                    | ["workspace", "dependencies", "*"] => ("", "version = \"1\"\n"),
                    ["generate"] | ["target", _, "generate"] => {
                        ("", "name = \"g\"\ntool = \"t\"\ninputs = []\noutputs = [\"a.h\"]\n")
                    }
                    _ => ("", ""),
                };
                let text = |value: &str| {
                    format!("{before}{}{index}{} = {value}\n", header(table), key.name)
                };
                for value in key.values.literals() {
                    let kind = match table.path {
                        ["target", _, kind, ..] => kind,
                        [first, ..] => first,
                        [] => &"",
                    };
                    if ["dev-dependencies", "build-dependencies", "workspace"].contains(kind)
                        && key.name == "optional"
                        && value == "true"
                    {
                        continue;
                    }
                    parse(table.kind, &text(&value))
                        .unwrap_or_else(|error| panic!("{value}: {error}"));
                }
                let error = parse(table.kind, &text(&format!("\"{PROBE}\""))).unwrap_err();
                if let Values::Fixed(values) = key.values
                    && error.contains(&format!("`{PROBE}`"))
                {
                    let offered: Vec<&str> =
                        values.iter().map(|value| value.trim_matches('"')).collect();
                    let choices = listed(&error);
                    let is_offered = |choice: &String| match choice.split_once('<') {
                        Some((prefix, _)) => offered.iter().any(|value| value.starts_with(prefix)),
                        None => offered.contains(&choice.as_str()),
                    };
                    assert!(choices.iter().all(is_offered), "{}: {error}", key.name);
                    assert_eq!(choices.len(), offered.len(), "{}: {error}", key.name);
                }
            }
        }
    }

    #[test]
    fn every_condition_offered_parses() {
        for condition in conditions() {
            condition.parse::<Cfg>().unwrap_or_else(|error| panic!("{condition}: {error}"));
        }
    }

    #[test]
    fn tables_are_found_by_their_path() {
        let path = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        let found = |kind, keys: &[&str]| table(kind, &path(keys)).map(TableDoc::name);
        assert_eq!(
            found(FileKind::Manifest, &["build", "cmake"]).as_deref(),
            Some("[build.cmake]")
        );
        assert_eq!(
            found(FileKind::Manifest, &["target", "cfg(unix)", "build"]).as_deref(),
            Some("[target.….build]")
        );
        assert_eq!(
            found(FileKind::Manifest, &["dependencies", "fmt"]).as_deref(),
            Some("[dependencies.…]")
        );
        assert_eq!(
            found(FileKind::Settings, &["registries", "x"]).as_deref(),
            Some("[registries.…]")
        );
        assert_eq!(found(FileKind::Manifest, &["registries"]), None);
        let build = table(FileKind::Manifest, &path(&["build"])).unwrap();
        assert_eq!(build.url(), "https://sockel12.github.io/fracht/reference/manifest.html#build");
        assert_eq!(build.key("system").unwrap().values.literals(), ["\"native\"", "\"cmake\""]);
        let package = table(FileKind::Manifest, &path(&["package"])).unwrap();
        let cxx = package.key("cxx-std").unwrap().values.literals();
        assert!(cxx.contains(&"\"17\"".to_owned()) && cxx.contains(&"\"gnu26\"".to_owned()));
    }
}
