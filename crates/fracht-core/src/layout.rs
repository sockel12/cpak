//! The fixed directory layout of a native package and the rule that a package
//! includes its own headers with quotes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::manifest::{ProfileKind, ProgramTable, Table};
use crate::name::{InvalidName, PackageName};
use crate::path::RelativePath;
use crate::pattern::{fits, matches, parts};
use crate::target::TargetName;

pub const INCLUDE_DIR: &str = "include";
pub const SOURCE_DIR: &str = "src";
pub const TEST_DIR: &str = "tests";
pub const BUILD_DIR: &str = "build";
/// Below the directory of a profile: the programs and test programs.
pub const BIN_DIR: &str = "bin";
/// Below the directory of a profile: the root and the path dependencies in
/// the form that only the tests use, laid out like the profile directory.
pub const TEST_VARIANT_DIR: &str = "test";
pub const COMPILE_COMMANDS_FILE: &str = "compile_commands.json";
pub const PACKAGE_OUTPUT_DIR: &str = "package";
pub const BUILD_LOCK_FILE: &str = ".lock";
/// Below `build/`: what Conan installs for `[conan]`.
pub const CONAN_DIR: &str = "conan";
/// Below `build/`: a directory per `--target`, each with its profiles.
pub const TARGET_DIR: &str = "target";
/// Everything fracht writes directly below `build/`. Anything else there
/// belongs to the user, such as a CMake project, and is left alone.
pub const BUILD_OUTPUTS: [&str; 7] = [
    ProfileKind::Dev.dir_name(),
    ProfileKind::Release.dir_name(),
    TARGET_DIR,
    PACKAGE_OUTPUT_DIR,
    COMPILE_COMMANDS_FILE,
    BUILD_LOCK_FILE,
    CONAN_DIR,
];
pub const REQUIRED_DIRS: [&str; 3] = [INCLUDE_DIR, SOURCE_DIR, TEST_DIR];

/// The directory below `build/` that holds everything built for a profile,
/// dependencies included: `dev`, or `target/<triple>/dev` for `--target`.
pub fn profile_dir(target: Option<&TargetName>, profile: ProfileKind) -> PathBuf {
    match target {
        None => PathBuf::from(profile.dir_name()),
        Some(target) => [TARGET_DIR, target.as_str(), profile.dir_name()].iter().collect(),
    }
}

/// The output directory of a build of the package in `root`.
pub fn out_dir(root: &Path, target: Option<&TargetName>, profile: ProfileKind) -> PathBuf {
    root.join(BUILD_DIR).join(profile_dir(target, profile))
}

/// The output directory of a member of the workspace whose top is in `top`:
/// one per member below the directory of the profile, which the members
/// share for their dependencies, so that two members may each have a
/// program or a test of the same name.
pub fn member_out_dir(
    top: &Path,
    target: Option<&TargetName>,
    profile: ProfileKind,
    member: &PackageName,
) -> PathBuf {
    out_dir(top, target, profile).join(member.as_str())
}

/// The directory Conan installs into for a command with this target:
/// `build/conan`, or `build/target/<triple>/conan` for `--target`.
pub fn conan_dir(root: &Path, target: Option<&TargetName>) -> PathBuf {
    let build = root.join(BUILD_DIR);
    match target {
        None => build.join(CONAN_DIR),
        Some(target) => build.join(TARGET_DIR).join(target.as_str()).join(CONAN_DIR),
    }
}

pub fn compile_commands_file(root: &Path) -> PathBuf {
    root.join(BUILD_DIR).join(COMPILE_COMMANDS_FILE)
}

/// Where a program or test program whose file is called `file` is linked to.
pub fn executable_path(out_dir: &Path, file: &str) -> PathBuf {
    out_dir.join(BIN_DIR).join(file)
}

/// A program or test program of the package: the name that selects it,
/// the name of its file and its sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked<'a> {
    pub name: &'a str,
    pub file: String,
    pub sources: &'a [String],
}

/// The macro that the test sources of a package get for its program `name`,
/// holding the path of the built program: `FRACHT_BIN_` and the name in
/// upper case, every character that is not a letter or a digit as `_`.
pub fn bin_macro(name: &str) -> String {
    let name =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' });
    format!("{BIN_MACRO_PREFIX}{}", name.collect::<String>())
}

const BIN_MACRO_PREFIX: &str = "FRACHT_BIN_";

/// The program of `main` first, named after the package, then `others` in their order.
pub fn programs<'a>(
    package: &'a str,
    main: Option<&'a String>,
    others: &'a [Program],
) -> Vec<Linked<'a>> {
    let main = main.map(|main| (package, std::slice::from_ref(main)));
    let others = others.iter().map(|program| (program.name.as_str(), &program.sources[..]));
    main.into_iter()
        .chain(others)
        .map(|(name, sources)| Linked { name, file: name.to_owned(), sources })
        .collect()
}

/// The default test program of `tests`, if there are any, named after the
/// package, then `others`, the `[[test]]` tables, in their order.
pub fn test_programs<'a>(
    package: &'a str,
    tests: &'a [String],
    others: &'a [Program],
) -> Vec<Linked<'a>> {
    let default = (!tests.is_empty()).then(|| Linked {
        name: package,
        file: test_program_file(package, None),
        sources: tests,
    });
    let others = others.iter().map(|program| {
        let name = program.name.as_str();
        Linked { name, file: test_program_file(package, Some(name)), sources: &program.sources[..] }
    });
    default.into_iter().chain(others).collect()
}

/// Compared exactly, as GCC does: `.C` is C++ and `.c` is C.
const CXX_EXTENSIONS: [&str; 6] = ["cc", "cpp", "cxx", "c++", "C", "CPP"];
const C_EXTENSION: &str = "c";
const HEADER_EXTENSIONS: [&str; 8] = ["h", "hh", "hpp", "hxx", "h++", "inl", "ipp", "tpp"];

/// A package's files by role. Paths are relative to the package root with `/` separators.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    /// `src/main.*`, the program named after the package.
    pub main: Option<String>,
    pub library: Vec<String>,
    /// The programs of `src/bin/` by name, then those of `[[bin]]` in manifest order.
    pub programs: Vec<Program>,
    /// The sources of the default test program: what no `[[test]]` claims.
    pub tests: Vec<String>,
    /// The test programs of `[[test]]`, in manifest order.
    pub test_programs: Vec<Program>,
    /// Public headers, relative to `include/`.
    pub headers: BTreeSet<String>,
    /// Files of any kind outside `include/`, `src/` and `tests/` that a
    /// `[[bin]]` pattern names, excluded ones included.
    pub elsewhere: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: PackageName,
    pub sources: Vec<String>,
}

impl Sources {
    /// The files that are compiled, in no particular order.
    pub fn compiled(&self) -> impl Iterator<Item = &String> {
        let programs = self.programs.iter().chain(&self.test_programs);
        self.main
            .iter()
            .chain(&self.library)
            .chain(&self.tests)
            .chain(programs.flat_map(|program| &program.sources))
    }

    /// Takes the files that one of `patterns` matches out of what is compiled.
    pub fn exclude<P: AsRef<str>>(&mut self, patterns: &[P]) {
        let kept = |file: &String| !excluded(patterns, file);
        self.main = self.main.take().filter(kept);
        self.library.retain(kept);
        self.tests.retain(kept);
        for program in self.programs.iter_mut().chain(&mut self.test_programs) {
            program.sources.retain(kept);
        }
        self.programs.retain(|program| !program.sources.is_empty());
        self.test_programs.retain(|program| !program.sources.is_empty());
    }
}

fn excluded<P: AsRef<str>>(patterns: &[P], file: &str) -> bool {
    patterns.iter().any(|pattern| fits(pattern.as_ref(), file))
}

/// What the manifest says about a package in the fixed layout.
pub struct Rules<'a> {
    pub package: &'a PackageName,
    /// What is left out on every system.
    pub exclude: &'a [RelativePath],
    /// Every `exclude` list, each with its table. All of them are checked;
    /// which of the conditional ones apply is decided later.
    pub excludes: Vec<(Table, &'a [RelativePath])>,
    pub programs: &'a [ProgramTable],
    pub test_programs: &'a [ProgramTable],
}

/// Where a program or a claim on a file comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Main { name: String, file: String },
    BinFile { name: String, file: String },
    BinDir { name: String, dir: String },
    Bin { name: String },
    Test { name: String },
    DefaultTests { name: String },
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Main { name, file } | Self::BinFile { name, file } => {
                write!(f, "the program `{name}` of {file}")
            }
            Self::BinDir { name, dir } => write!(f, "the program `{name}` of {dir}/"),
            Self::Bin { name } => write!(f, "[[bin]] `{name}`"),
            Self::Test { name } => write!(f, "[[test]] `{name}`"),
            Self::DefaultTests { name } => write!(f, "the default test program `{name}`"),
        }
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// Reported by the caller, which knows where the package lies.
    #[error("the `exclude` pattern `{pattern}` under {table} matches none of the sources")]
    UnmatchedExclude { table: Table, pattern: String },
    #[error(
        "{file} would make the program `{name}`, but that is not a valid name: {reason}\n  \
         program names follow the rules of package names; rename the {kind}"
    )]
    InvalidProgramName { file: String, name: String, reason: &'static str, kind: &'static str },
    #[error(
        "{first} and {second} would both be the macro `{macro_name}` in the tests\n  \
         the tests find a program by a macro made from its name, in which `-` and `_` are the \
         same; rename one of the programs"
    )]
    SameMacro { macro_name: String, first: Origin, second: Origin },
    #[error("two programs are named `{name}`: {first} and {second}\n  rename one of them")]
    SameName { name: String, first: Origin, second: Origin },
    #[error(
        "{first} and {second} both have the output file {BUILD_DIR}/<profile>/{BIN_DIR}/{name}\n  \
         rename the program"
    )]
    SameOutput { name: String, first: Origin, second: Origin },
    #[error(
        "{file} belongs to {first} and to {second}\n  \
         a file can belong to one program only; narrow the patterns of `sources`"
    )]
    ClaimedTwice { file: String, first: Origin, second: Origin },
    #[error(
        "{target} has the pattern `{pattern}`, which matches none of the package's {what}\n  \
         patterns are relative to the package root and match {extensions} files \
         that `exclude` under [build] does not leave out; correct the pattern or remove it",
        extensions = source_extensions()
    )]
    UnmatchedProgram { target: Origin, pattern: String, what: &'static str },
    #[error(
        "{first} and {second} are both the main source of the program `{name}`\n  \
         a program has one main source; rename or remove one of them, or leave one out \
         with `exclude` under [build]"
    )]
    TwoMains { name: String, first: String, second: String },
    #[error(
        "{target} names {file}, but tests/ holds test sources\n  \
         move the file out of tests/, or make it a test program with [[test]]"
    )]
    ProgramInTests { target: Origin, file: String },
}

/// Sorts a package's files into roles, leaves out what `exclude` names and
/// applies `[[bin]]` and `[[test]]`. `files` are those below `include/`,
/// `src/` and `tests/`, and if there are `[[bin]]` tables, any others they may name.
pub fn arrange(files: &[String], rules: &Rules<'_>) -> Result<Sources, LayoutError> {
    let named_by_bin = |file: &str| {
        rules.programs.iter().any(|target| target.sources.iter().any(|p| fits(p.as_str(), file)))
    };
    let mut sources = Sources::default();
    let mut mains = Vec::new();
    let mut in_bin = Vec::new();
    let mut outside = Vec::new();
    for file in files {
        if let Some(header) = file.strip_prefix("include/") {
            sources.headers.insert(header.to_owned());
            continue;
        }
        let in_layout = file.starts_with("src/") || file.starts_with("tests/");
        if !in_layout && named_by_bin(file) {
            sources.elsewhere.push(file.clone());
        }
        if !is_source(file) {
            continue;
        }
        if let Some(in_src) = file.strip_prefix("src/") {
            if is_main_source(in_src) {
                mains.push(file.clone());
            } else if in_src.starts_with("bin/") {
                in_bin.push(file.clone());
            } else {
                sources.library.push(file.clone());
            }
        } else if file.starts_with("tests/") {
            sources.tests.push(file.clone());
        } else if named_by_bin(file) {
            outside.push(file.clone());
        }
    }

    let compiled: Vec<&str> = sources
        .compiled()
        .chain(&mains)
        .chain(&in_bin)
        .chain(&outside)
        .map(String::as_str)
        .collect();
    check_excludes(&rules.excludes, &compiled)?;
    sources.exclude(rules.exclude);
    in_bin.retain(|file| !excluded(rules.exclude, file));
    outside.retain(|file| !excluded(rules.exclude, file));
    mains.retain(|file| !excluded(rules.exclude, file));

    let package = rules.package.to_string();
    if let [first, second, ..] = &mains[..] {
        let (first, second) = (first.clone(), second.clone());
        return Err(LayoutError::TwoMains { name: package, first, second });
    }
    sources.main = mains.pop();
    let mut owners: BTreeMap<String, Origin> = BTreeMap::new();
    let mut names: BTreeMap<PackageName, Origin> = BTreeMap::new();
    if let Some(main) = &sources.main {
        let origin = Origin::Main { name: package.clone(), file: main.clone() };
        owners.insert(main.clone(), origin.clone());
        names.insert(rules.package.clone(), origin);
    }
    let mut conventional: BTreeMap<PackageName, Vec<String>> = BTreeMap::new();
    for file in &in_bin {
        let (origin, kind) = bin_origin(file);
        let name = match &origin {
            Origin::BinFile { name, .. } | Origin::BinDir { name, .. } => name.clone(),
            _ => continue,
        };
        let name: PackageName =
            name.parse().map_err(|error: InvalidName| LayoutError::InvalidProgramName {
                file: file.clone(),
                name: name.clone(),
                reason: error.reason(),
                kind,
            })?;
        if let Some(first) = names.get(&name) {
            if *first != origin {
                return Err(same_name(&name, first, origin));
            }
        } else {
            names.insert(name.clone(), origin.clone());
        }
        owners.insert(file.clone(), origin);
        conventional.entry(name).or_default().push(file.clone());
    }
    sources.programs =
        conventional.into_iter().map(|(name, sources)| Program { name, sources }).collect();

    let claimable: Vec<&String> = sources
        .main
        .iter()
        .chain(&in_bin)
        .chain(&sources.library)
        .chain(&outside)
        .chain(&sources.tests)
        .collect();
    for target in rules.programs {
        let origin = Origin::Bin { name: target.name.to_string() };
        if let Some(first) = names.get(&target.name) {
            return Err(same_name(&target.name, first, origin));
        }
        names.insert(target.name.clone(), origin.clone());
        let files = claim(target, &origin, &claimable, "source files", &mut owners)?;
        if let Some(file) = files.iter().find(|file| file.starts_with("tests/")) {
            return Err(LayoutError::ProgramInTests { target: origin, file: file.clone() });
        }
        sources.programs.push(Program { name: target.name.clone(), sources: files });
    }
    sources.library.retain(|file| !owners.contains_key(file));
    let mut macros: BTreeMap<String, &Origin> = BTreeMap::new();
    for (name, origin) in &names {
        let macro_name = bin_macro(name.as_str());
        if let Some(first) = macros.insert(macro_name.clone(), origin) {
            let (first, second) = (first.clone(), origin.clone());
            return Err(LayoutError::SameMacro { macro_name, first, second });
        }
    }

    let tests: Vec<&String> = sources.tests.iter().collect();
    for target in rules.test_programs {
        let origin = Origin::Test { name: target.name.to_string() };
        let files = claim(target, &origin, &tests, "test sources", &mut owners)?;
        sources.test_programs.push(Program { name: target.name.clone(), sources: files });
    }
    sources.tests.retain(|file| !owners.contains_key(file));

    let default_tests =
        (test_program_file(&package, None), Origin::DefaultTests { name: package.clone() });
    let test_outputs = std::iter::once(default_tests).chain(rules.test_programs.iter().map(|t| {
        let file = test_program_file(&package, Some(t.name.as_str()));
        (file, Origin::Test { name: t.name.to_string() })
    }));
    for (output, test) in test_outputs {
        if let Some((name, program)) = names.iter().find(|(name, _)| name.as_str() == output) {
            return Err(LayoutError::SameOutput {
                name: name.to_string(),
                first: program.clone(),
                second: test,
            });
        }
    }
    Ok(sources)
}

/// The file name of a test program of `package`: of the default one, or of
/// the `[[test]]` named `test`.
pub fn test_program_file(package: &str, test: Option<&str>) -> String {
    match test {
        Some(test) => format!("{package}-{test}-tests"),
        None => format!("{package}-tests"),
    }
}

/// The file name of the static library `name`.
pub fn static_library(name: &str) -> String {
    format!("lib{name}.a")
}

/// The name of the static library in the file `file`, if it is one.
pub fn static_library_name(file: &str) -> Option<&str> {
    file.strip_prefix("lib")?.strip_suffix(".a").filter(|name| !name.is_empty())
}

/// The program a file below `src/bin/` belongs to, and what to rename to fix its name.
fn bin_origin(file: &str) -> (Origin, &'static str) {
    let in_bin = file.strip_prefix("src/bin/").unwrap_or(file);
    match in_bin.split_once('/') {
        Some((dir, _)) => {
            let origin = Origin::BinDir { name: dir.to_owned(), dir: format!("src/bin/{dir}") };
            (origin, "directory")
        }
        None => {
            let stem = in_bin.rsplit_once('.').map_or(in_bin, |(stem, _)| stem);
            (Origin::BinFile { name: stem.to_owned(), file: file.to_owned() }, "file")
        }
    }
}

fn same_name(name: &PackageName, first: &Origin, second: Origin) -> LayoutError {
    LayoutError::SameName { name: name.to_string(), first: first.clone(), second }
}

/// The files among `candidates` that `target` names, each recorded as its own.
fn claim(
    target: &ProgramTable,
    origin: &Origin,
    candidates: &[&String],
    what: &'static str,
    owners: &mut BTreeMap<String, Origin>,
) -> Result<Vec<String>, LayoutError> {
    let mut claimed = BTreeSet::new();
    for pattern in &target.sources {
        let matched: Vec<&String> =
            candidates.iter().copied().filter(|file| fits(pattern.as_str(), file)).collect();
        if matched.is_empty() {
            let pattern = pattern.as_str().to_owned();
            return Err(LayoutError::UnmatchedProgram { target: origin.clone(), pattern, what });
        }
        claimed.extend(matched.into_iter().cloned());
    }
    for file in &claimed {
        match owners.get(file) {
            Some(first) => {
                return Err(LayoutError::ClaimedTwice {
                    file: file.clone(),
                    first: first.clone(),
                    second: origin.clone(),
                });
            }
            None => owners.insert(file.clone(), origin.clone()),
        };
    }
    Ok(claimed.into_iter().collect())
}

/// Refuses an `exclude` pattern that matches none of `compiled`, the files
/// that are compiled on some system: it would be a typo.
pub fn check_excludes(
    excludes: &[(Table, &[RelativePath])],
    compiled: &[&str],
) -> Result<(), LayoutError> {
    for (table, exclude) in excludes {
        if let Some(pattern) = unmatched(exclude, compiled) {
            let (table, pattern) = (table.clone(), pattern.to_owned());
            return Err(LayoutError::UnmatchedExclude { table, pattern });
        }
    }
    Ok(())
}

/// The first of `patterns` that matches none of `files`.
fn unmatched<'a, P: AsRef<str>>(patterns: &'a [P], files: &[&str]) -> Option<&'a str> {
    patterns.iter().map(AsRef::as_ref).find(|pattern| !files.iter().any(|file| fits(pattern, file)))
}

pub fn is_c_source(path: &str) -> bool {
    extension(path) == Some(C_EXTENSION)
}

/// Whether the build compiles `path`, as C or as C++.
pub fn is_source(path: &str) -> bool {
    extension(path).is_some_and(is_source_extension)
}

/// `.c, .cc, … and .CPP`, for messages.
fn source_extensions() -> String {
    let all: Vec<String> = std::iter::once(&C_EXTENSION)
        .chain(&CXX_EXTENSIONS)
        .map(|extension| format!(".{extension}"))
        .collect();
    match all.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

fn is_source_extension(extension: &str) -> bool {
    extension == C_EXTENSION || CXX_EXTENSIONS.contains(&extension)
}

pub fn is_header(path: &str) -> bool {
    extension(path).is_some_and(|ext| HEADER_EXTENSIONS.contains(&ext))
}

/// Sources and headers: the files of C and C++ code.
pub fn is_code(path: &str) -> bool {
    is_source(path) || is_header(path)
}

/// Whether a file, relative to `src/`, is the main source of the program
/// named after the package.
pub fn is_main_source(in_src: &str) -> bool {
    in_src.strip_prefix("main.").is_some_and(is_source_extension)
}

fn extension(path: &str) -> Option<&str> {
    path.rsplit('/').next()?.rsplit_once('.').map(|(_, extension)| extension)
}

/// The directories below which the `sources` of `programs` can match: of
/// each pattern, what comes before its first `*`. Relative to the package
/// root, which is the empty string.
pub fn program_dirs(programs: &[ProgramTable]) -> BTreeSet<String> {
    let sources = programs.iter().flat_map(|program| &program.sources);
    sources
        .map(|pattern| {
            let parts = parts(pattern.as_str());
            let file = parts.len().saturating_sub(1);
            let fixed = parts.iter().position(|part| is_pattern(part)).unwrap_or(file);
            parts[..fixed].join("/")
        })
        .collect()
}

pub fn is_pattern(entry: &str) -> bool {
    entry.contains('*')
}

/// The source files a recipe's `sources` name among `files`. An entry is a
/// path, or a pattern in which `*` stands for any part of one name and `**`
/// for any number of directories.
pub fn select(entries: &[impl AsRef<str>], files: &[String]) -> Vec<String> {
    let mut selected = Vec::new();
    for entry in entries.iter().map(AsRef::as_ref) {
        if is_pattern(entry) {
            let pattern = parts(entry);
            let fits = |file: &&String| {
                is_source(file) && matches(&pattern, &file.split('/').collect::<Vec<_>>())
            };
            selected.extend(files.iter().filter(fits).cloned());
        } else {
            selected.push(entry.to_owned());
        }
    }
    selected.sort();
    selected.dedup();
    selected
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AngleInclude {
    pub line: usize,
    pub header: String,
}

/// Finds `#include <header>` lines that name one of the package's own headers.
/// The compiler would reject them too, but only with "file not found".
/// Lines in comments and in `#if 0` blocks are not compiled and do not count.
pub fn angle_includes_of_own_headers(
    text: &str,
    own_headers: &BTreeSet<String>,
) -> Vec<AngleInclude> {
    let mut found = Vec::new();
    let mut in_comment = false;
    // How many conditionals are open, and at which depth an `#if 0` began.
    let mut depth = 0usize;
    let mut disabled_at = None;
    for (index, line) in text.lines().enumerate() {
        let code = without_comments(line, &mut in_comment);
        let Some(directive) = code.trim_start().strip_prefix('#').map(str::trim_start) else {
            continue;
        };
        let end = directive.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(directive.len());
        let (word, rest) = directive.split_at(end);
        match word {
            "if" | "ifdef" | "ifndef" => {
                depth += 1;
                if disabled_at.is_none() && word == "if" && rest.trim() == "0" {
                    disabled_at = Some(depth);
                }
            }
            "elif" | "else" | "elifdef" | "elifndef" if disabled_at == Some(depth) => {
                disabled_at = None;
            }
            "endif" => {
                if disabled_at == Some(depth) {
                    disabled_at = None;
                }
                depth = depth.saturating_sub(1);
            }
            "include" if disabled_at.is_none() => {
                let header = rest.trim_start().strip_prefix('<').and_then(|t| t.split('>').next());
                if let Some(header) = header.filter(|header| own_headers.contains(*header)) {
                    found.push(AngleInclude { line: index + 1, header: header.to_owned() });
                }
            }
            _ => {}
        }
    }
    found
}

/// The line without its comments. `in_comment` says whether a block comment
/// is open at the start of the line, and is updated for the next one.
fn without_comments(line: &str, in_comment: &mut bool) -> String {
    let mut code = String::new();
    let mut chars = line.chars().peekable();
    let mut quote = None;
    while let Some(c) = chars.next() {
        if *in_comment {
            if c == '*' && chars.next_if_eq(&'/').is_some() {
                *in_comment = false;
                code.push(' ');
            }
            continue;
        }
        if let Some(open) = quote {
            code.push(c);
            if c == '\\' {
                code.extend(chars.next());
            } else if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '/' if chars.next_if_eq(&'/').is_some() => break,
            '/' if chars.next_if_eq(&'*').is_some() => *in_comment = true,
            '"' | '\'' => {
                quote = Some(c);
                code.push(c);
            }
            _ => code.push(c),
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_member_of_a_workspace_builds_into_a_directory_of_its_own() {
        let top = Path::new("/w");
        let core: PackageName = "core".parse().unwrap();
        assert_eq!(
            member_out_dir(top, None, ProfileKind::Dev, &core),
            Path::new("/w/build/dev/core")
        );
        let target: TargetName = "aarch64-linux-gnu".parse().unwrap();
        assert_eq!(
            member_out_dir(top, Some(&target), ProfileKind::Release, &core),
            Path::new("/w/build/target/aarch64-linux-gnu/release/core")
        );
    }

    #[test]
    fn recipe_sources_are_paths_and_patterns() {
        let files: Vec<String> =
            ["src/a.cc", "src/b.cc", "src/os/unix.cc", "src/os/win.cc", "src/a.h", "test/t.cc"]
                .map(str::to_owned)
                .to_vec();
        let select = |entries: &[&str]| select(entries, &files);
        assert_eq!(select(&["src/*.cc"]), ["src/a.cc", "src/b.cc"]);
        assert_eq!(select(&["src/*"]), ["src/a.cc", "src/b.cc"], "headers are not compiled");
        assert_eq!(select(&["src/**/u*.cc", "src/a.cc"]), ["src/a.cc", "src/os/unix.cc"]);
        assert_eq!(select(&["src/**/*.cc"]).len(), 4);
        assert_eq!(select(&["gen/missing.cc"]), ["gen/missing.cc"], "a path is taken as it is");
        assert_eq!(select(&["./src/*.cc"]), ["src/a.cc", "src/b.cc"]);
        assert_eq!(parts("./src/./**/*.cc"), ["src", "**", "*.cc"]);
    }

    #[test]
    fn sources_and_headers_are_code_and_nothing_else_is() {
        let sources = ["src/a.c", "src/a.cc", "src/a.cpp", "src/a.cxx", "src/a.c++", "src/a.C"];
        for file in sources.into_iter().chain(["src/a.CPP"]) {
            assert!(is_source(file) && is_code(file) && !is_header(file), "{file}");
        }
        let headers = ["include/a/a.h", "src/a.hh", "src/a.hpp", "src/a.hxx", "src/a.h++"];
        for file in headers.into_iter().chain(["src/a.ipp", "src/a.inl", "src/a.tpp"]) {
            assert!(is_header(file) && is_code(file) && !is_source(file), "{file}");
        }
        let other = ["src/notes.txt", "src/CMakeLists.txt", "src/cpp", "src/a", "src/a.Cpp"];
        for file in other.into_iter().chain(["src/a.H"]) {
            assert!(!is_code(file), "{file}");
        }
        assert!(is_code("src/v1.2/a.hpp") && !is_code("src/v1.cpp/readme"));
    }

    #[test]
    fn unmatched_program_pattern_names_every_source_extension() {
        let bin = "[[bin]]\nname = \"pack\"\nsources = [\"tools/*.cpp\"]\n";
        let error = error_of(&["src/app.cpp"], bin);
        assert!(error.contains("match .c, .cc, .cpp, .cxx, .c++, .C and .CPP files"), "{error}");
    }

    #[test]
    fn conan_installs_into_a_directory_per_target() {
        let root = Path::new("/p");
        let musl: TargetName = "x86_64-linux-musl".parse().unwrap();
        assert_eq!(conan_dir(root, None), Path::new("/p/build/conan"));
        assert_eq!(
            conan_dir(root, Some(&musl)),
            Path::new("/p/build/target/x86_64-linux-musl/conan")
        );
    }

    #[test]
    fn each_target_has_its_own_profile_directories() {
        let musl: TargetName = "x86_64-linux-musl".parse().unwrap();
        assert_eq!(profile_dir(None, ProfileKind::Dev), PathBuf::from("dev"));
        assert_eq!(
            profile_dir(Some(&musl), ProfileKind::Release),
            PathBuf::from("target/x86_64-linux-musl/release")
        );
        assert!(BUILD_OUTPUTS.contains(&TARGET_DIR));
    }

    #[test]
    fn output_files_are_named_after_their_package_or_library() {
        assert_eq!(test_program_file("app", None), "app-tests");
        assert_eq!(test_program_file("app", Some("long")), "app-long-tests");
        assert_eq!(static_library("z"), "libz.a");
        assert_eq!(static_library_name("libz.a"), Some("z"));
        for other in ["lib.a", "libz.so", "z.a", "cmake"] {
            assert_eq!(static_library_name(other), None, "{other}");
        }
    }

    #[test]
    fn main_source_is_main_with_a_source_extension_directly_in_src() {
        for main in ["main.cpp", "main.cc", "main.cxx", "main.c++", "main.C", "main.CPP", "main.c"]
        {
            assert!(is_main_source(main), "{main}");
        }
        for other in ["bin/main.cpp", "main.hpp", "main.Cpp", "main.x.cpp", "domain.cpp"] {
            assert!(!is_main_source(other), "{other}");
        }
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    /// `manifest` holds the tables after `[package]` of a package called `app`.
    fn arranged(paths: &[&str], manifest: &str) -> Result<Sources, LayoutError> {
        let text =
            format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n{manifest}");
        let manifest = crate::manifest::Manifest::parse(&text).unwrap();
        let rules = Rules {
            package: &manifest.package.name,
            exclude: &manifest.build.exclude,
            excludes: manifest.excludes(),
            programs: &manifest.programs,
            test_programs: &manifest.test_programs,
        };
        arrange(&files(paths), &rules)
    }

    #[test]
    fn programs_are_looked_for_below_the_fixed_part_of_their_patterns() {
        let text = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\
                    [[bin]]\nname = \"a\"\nsources = [\"tools/a/**\", \"./tools/x/*.cpp\"]\n\
                    [[bin]]\nname = \"b\"\nsources = [\"gen/b.cpp\", \"top.cpp\"]\n";
        let manifest = crate::manifest::Manifest::parse(text).unwrap();
        let dirs: Vec<String> = program_dirs(&manifest.programs).into_iter().collect();
        assert_eq!(dirs, ["", "gen", "tools/a", "tools/x"]);
    }

    #[test]
    fn extensions_are_compared_exactly() {
        let sources = classify(&[
            "src/a.cpp",
            "src/b.cc",
            "src/c.cxx",
            "src/d.c++",
            "src/e.C",
            "src/f.CPP",
            "src/g.c",
            "src/h.Cpp",
            "src/i.CC",
            "src/j.h",
        ]);
        let library: Vec<&str> = sources.library.iter().map(String::as_str).collect();
        assert_eq!(
            library,
            ["src/a.cpp", "src/b.cc", "src/c.cxx", "src/d.c++", "src/e.C", "src/f.CPP", "src/g.c"]
        );
        assert!(is_c_source("src/g.c") && !is_c_source("src/e.C"));
        assert_eq!(classify(&["src/main.C"]).main.as_deref(), Some("src/main.C"));
        assert_eq!(classify(&["src/main.c++"]).main.as_deref(), Some("src/main.c++"));
        assert_eq!(classify(&["src/main.Cpp"]).main, None);
    }

    fn classify(paths: &[&str]) -> Sources {
        arranged(paths, "").unwrap()
    }

    fn program(name: &str, sources: &[&str]) -> Program {
        Program { name: name.parse().unwrap(), sources: files(sources) }
    }

    #[test]
    fn files_are_sorted_into_roles() {
        let sources = classify(&[
            "include/app/app.hpp",
            "src/app.cpp",
            "src/detail/util.cc",
            "src/legacy.c",
            "src/main.cpp",
            "src/notes.txt",
            "tests/app_test.cpp",
        ]);
        assert_eq!(sources.main.as_deref(), Some("src/main.cpp"));
        assert_eq!(sources.library, ["src/app.cpp", "src/detail/util.cc", "src/legacy.c"]);
        assert_eq!(sources.tests, ["tests/app_test.cpp"]);
        assert!(sources.headers.contains("app/app.hpp"));
        assert!(sources.programs.is_empty() && sources.test_programs.is_empty());
    }

    #[test]
    fn excluded_files_are_not_compiled() {
        let sources = arranged(
            &[
                "src/app.cpp",
                "src/legacy/old.cpp",
                "src/legacy/older.c",
                "src/main.cpp",
                "src/os_win32.cpp",
                "tests/app_test.cpp",
                "tests/slow_test.cpp",
            ],
            "[build]\nexclude = [\"src/legacy/**\", \"src/*_win32.cpp\", \
             \"tests/slow_test.cpp\", \"./src/main.cpp\"]\n",
        )
        .unwrap();
        assert_eq!(sources.main, None);
        assert_eq!(sources.library, ["src/app.cpp"]);
        assert_eq!(sources.tests, ["tests/app_test.cpp"]);
    }

    #[test]
    fn pattern_that_matches_nothing_is_named() {
        let sources = classify(&["src/app.cpp", "include/app/app.hpp"]);
        let compiled: Vec<&str> = sources.compiled().map(String::as_str).collect();
        let patterns = ["src/*.cpp", "src/legacy/**", "include/app/app.hpp", "src/app.cp"];
        assert_eq!(unmatched(&patterns, &compiled), Some("src/legacy/**"));
        assert_eq!(unmatched(&patterns[2..], &compiled), Some("include/app/app.hpp"));
        assert_eq!(unmatched(&patterns[3..], &compiled), Some("src/app.cp"));

        let error = arranged(&["src/app.cpp"], "[build]\nexclude = [\"src/legasy/**\"]\n");
        assert_eq!(
            error.unwrap_err(),
            LayoutError::UnmatchedExclude {
                table: Table::Build(None),
                pattern: "src/legasy/**".to_owned()
            }
        );
    }

    #[test]
    fn main_written_in_c_is_the_program() {
        let sources = classify(&["src/main.c", "src/util.c", "src/bin/tool.c"]);
        assert_eq!(sources.main.as_deref(), Some("src/main.c"));
        assert_eq!(sources.library, ["src/util.c"]);
        assert_eq!(sources.programs, [program("tool", &["src/bin/tool.c"])]);
    }

    #[test]
    fn two_main_sources_are_named_both() {
        let pairs = [
            ("src/main.c", "src/main.cpp"),
            ("src/main.cc", "src/main.cpp"),
            // Two files on a file system that tells case apart: C++ and C.
            ("src/main.C", "src/main.c"),
        ];
        for (first, second) in pairs {
            let error = error_of(&[first, second], "");
            assert!(
                error.starts_with(&format!(
                    "{first} and {second} are both the main source of the program `app`"
                )),
                "{error}"
            );
        }
        let sources =
            arranged(&["src/main.c", "src/main.cpp"], "[build]\nexclude = [\"src/main.c\"]\n")
                .unwrap();
        assert_eq!(sources.main.as_deref(), Some("src/main.cpp"));
        assert!(sources.library.is_empty());
    }

    #[test]
    fn main_in_a_subdirectory_is_ordinary_library_code() {
        let sources = classify(&["src/tool/main.cpp"]);
        assert_eq!(sources.main, None);
        assert_eq!(sources.library, ["src/tool/main.cpp"]);
    }

    #[test]
    fn programs_of_src_bin_are_named_after_their_file_or_directory() {
        let sources = classify(&[
            "src/app.cpp",
            "src/bin/zip.cpp",
            "src/bin/pack/main.cpp",
            "src/bin/pack/util.cpp",
            "src/bin/pack/util.hpp",
            "src/bin/README.md",
            "src/main.cpp",
            "tests/app_test.cpp",
        ]);
        assert_eq!(sources.main.as_deref(), Some("src/main.cpp"));
        assert_eq!(sources.library, ["src/app.cpp"]);
        assert_eq!(
            sources.programs,
            [
                program("pack", &["src/bin/pack/main.cpp", "src/bin/pack/util.cpp"]),
                program("zip", &["src/bin/zip.cpp"])
            ]
        );
        assert!(sources.elsewhere.is_empty());
    }

    #[test]
    fn package_of_programs_only_has_no_library() {
        let sources = classify(&["src/bin/one.cpp", "src/bin/two.c"]);
        assert_eq!(sources.main, None);
        assert!(sources.library.is_empty());
        assert_eq!(sources.programs.len(), 2);
    }

    #[test]
    fn bin_tables_take_their_files_from_anywhere_and_out_of_the_library() {
        let sources = arranged(
            &[
                "src/app.cpp",
                "src/pe_pack.cpp",
                "src/main.cpp",
                "tools/pack/main.cpp",
                "tools/pack/pack.hpp",
                "tools/pack/old.cpp",
                "tools/other.cpp",
                "tests/app_test.cpp",
            ],
            "[build]\nexclude = [\"tools/pack/old.cpp\"]\n\
             [[bin]]\nname = \"pe_pack\"\nsources = [\"tools/pack/**\", \"src/pe_pack.cpp\"]\n",
        )
        .unwrap();
        assert_eq!(sources.library, ["src/app.cpp"]);
        assert_eq!(
            sources.programs,
            [program("pe_pack", &["src/pe_pack.cpp", "tools/pack/main.cpp"])]
        );
        assert_eq!(
            sources.elsewhere,
            ["tools/pack/main.cpp", "tools/pack/pack.hpp", "tools/pack/old.cpp"],
            "excluded files and headers are still part of the package"
        );
    }

    #[test]
    fn test_tables_take_their_files_from_the_default_test_program() {
        let paths = ["src/app.cpp", "tests/app_test.cpp", "tests/long/a.cpp", "tests/long/b.cpp"];
        let sources =
            arranged(&paths, "[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n").unwrap();
        assert_eq!(sources.tests, ["tests/app_test.cpp"]);
        assert_eq!(
            sources.test_programs,
            [program("long", &["tests/long/a.cpp", "tests/long/b.cpp"])]
        );

        let sources = arranged(
            &paths,
            "[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n\
             [[test]]\nname = \"fast\"\nsources = [\"tests/*.cpp\"]\n",
        )
        .unwrap();
        assert!(sources.tests.is_empty(), "all claimed: no default test program");
        let names: Vec<&str> = sources.test_programs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["long", "fast"], "manifest order");
    }

    fn error_of(paths: &[&str], manifest: &str) -> String {
        arranged(paths, manifest).unwrap_err().to_string()
    }

    #[test]
    fn a_program_has_a_macro_in_upper_case_with_underscores() {
        assert_eq!(bin_macro("app"), "FRACHT_BIN_APP");
        assert_eq!(bin_macro("my-tool"), "FRACHT_BIN_MY_TOOL");
        assert_eq!(bin_macro("tool2.x"), "FRACHT_BIN_TOOL2_X");
    }

    #[test]
    fn programs_whose_names_make_one_macro_are_named_both() {
        let error = error_of(&["src/bin/my-tool.cpp", "src/bin/my_tool.cpp"], "");
        assert!(
            error.starts_with(
                "the program `my-tool` of src/bin/my-tool.cpp and the program `my_tool` \
                 of src/bin/my_tool.cpp would both be the macro `FRACHT_BIN_MY_TOOL`"
            ),
            "{error}"
        );
        assert!(error.ends_with("rename one of the programs"), "{error}");
        let bin = "[[bin]]\nname = \"my_tool\"\nsources = [\"tools/t.cpp\"]\n";
        assert!(
            error_of(&["src/bin/my-tool.cpp", "tools/t.cpp"], bin).contains("FRACHT_BIN_MY_TOOL")
        );
    }

    #[test]
    fn two_programs_with_one_name_are_named_both() {
        let error = error_of(&["src/bin/x.cpp", "src/bin/x/main.cpp"], "");
        assert!(
            error.starts_with(
                "two programs are named `x`: the program `x` of src/bin/x.cpp \
                 and the program `x` of src/bin/x/"
            ),
            "{error}"
        );
        let error = error_of(&["src/bin/x.c", "src/bin/x.cpp"], "");
        assert!(error.contains("of src/bin/x.c and the program `x` of src/bin/x.cpp"), "{error}");

        let bin = "[[bin]]\nname = \"x\"\nsources = [\"tools/x.cpp\"]\n";
        let error = error_of(&["src/bin/x.cpp", "tools/x.cpp"], bin);
        assert!(
            error.starts_with(
                "two programs are named `x`: the program `x` of src/bin/x.cpp and [[bin]] `x`"
            ),
            "{error}"
        );
        let error = error_of(
            &["src/main.cpp", "tools/app.cpp"],
            &bin.replace("\"x\"", "\"app\"").replace("x.cpp", "app.cpp"),
        );
        assert!(
            error.starts_with(
                "two programs are named `app`: the program `app` of src/main.cpp and [[bin]] `app`"
            ),
            "{error}"
        );
        assert!(
            arranged(
                &["tools/app.cpp"],
                &bin.replace("\"x\"", "\"app\"").replace("x.cpp", "app.cpp")
            )
            .is_ok(),
            "without src/main.cpp the name is free"
        );
    }

    #[test]
    fn program_with_the_name_of_a_test_program_is_refused() {
        let error = error_of(&["src/bin/app-tests.cpp", "tests/t.cpp"], "");
        assert!(
            error.starts_with(
                "the program `app-tests` of src/bin/app-tests.cpp and the default test program \
                 `app` both have the output file build/<profile>/bin/app-tests"
            ),
            "{error}"
        );
        let test = "[[test]]\nname = \"long\"\nsources = [\"tests/long.cpp\"]\n";
        let error = error_of(&["src/bin/app-long-tests.cpp", "tests/long.cpp"], test);
        assert!(error.contains("and [[test]] `long` both have"), "{error}");
    }

    #[test]
    fn file_claimed_twice_names_both_claims() {
        let two = "[[bin]]\nname = \"a\"\nsources = [\"tools/**\"]\n\
                   [[bin]]\nname = \"b\"\nsources = [\"tools/b/*.cpp\"]\n";
        let error = error_of(&["tools/a/main.cpp", "tools/b/main.cpp"], two);
        assert!(
            error.starts_with("tools/b/main.cpp belongs to [[bin]] `a` and to [[bin]] `b`"),
            "{error}"
        );
        let main = "[[bin]]\nname = \"a\"\nsources = [\"src/*.cpp\"]\n";
        let error = error_of(&["src/main.cpp", "src/a.cpp"], main);
        assert!(
            error.starts_with(
                "src/main.cpp belongs to the program `app` of src/main.cpp and to [[bin]] `a`"
            ),
            "{error}"
        );
        let in_bin = "[[bin]]\nname = \"a\"\nsources = [\"src/bin/**\"]\n";
        let error = error_of(&["src/bin/z.cpp"], in_bin);
        assert!(
            error.contains("belongs to the program `z` of src/bin/z.cpp and to [[bin]] `a`"),
            "{error}"
        );
        let tests = "[[test]]\nname = \"a\"\nsources = [\"tests/**\"]\n\
                     [[test]]\nname = \"b\"\nsources = [\"tests/b.cpp\"]\n";
        let error = error_of(&["tests/b.cpp"], tests);
        assert!(
            error.starts_with("tests/b.cpp belongs to [[test]] `a` and to [[test]] `b`"),
            "{error}"
        );
    }

    #[test]
    fn target_pattern_that_matches_nothing_is_named() {
        let bin = "[[bin]]\nname = \"pack\"\nsources = [\"tools/pack/**\", \"tools/pak/*.cpp\"]\n";
        let error = error_of(&["tools/pack/main.cpp"], bin);
        assert!(
            error.starts_with(
                "[[bin]] `pack` has the pattern `tools/pak/*.cpp`, which matches none of the package's source files"
            ),
            "{error}"
        );
        let excluded = format!("[build]\nexclude = [\"tools/pak/*.cpp\"]\n{bin}");
        let error = error_of(&["tools/pack/main.cpp", "tools/pak/a.cpp"], &excluded);
        assert!(
            error.contains("pattern `tools/pak/*.cpp`, which matches none"),
            "excluded first: {error}"
        );
        let header = "[[bin]]\nname = \"pack\"\nsources = [\"tools/pack/*.hpp\"]\n";
        assert!(error_of(&["tools/pack/pack.hpp"], header).contains("matches none"));

        let test = "[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n";
        let error = error_of(&["tests/app_test.cpp"], test);
        assert!(
            error.starts_with("[[test]] `long` has the pattern `tests/long/**`, which matches none of the package's test sources"),
            "{error}"
        );
    }

    #[test]
    fn bin_table_cannot_take_test_sources() {
        let bin = "[[bin]]\nname = \"tool\"\nsources = [\"tests/tool.cpp\"]\n";
        let error = error_of(&["tests/tool.cpp"], bin);
        assert!(
            error.starts_with("[[bin]] `tool` names tests/tool.cpp, but tests/ holds test sources"),
            "{error}"
        );
    }

    #[test]
    fn program_file_that_is_no_valid_name_is_named() {
        let error = error_of(&["src/bin/Pack Tool.cpp"], "");
        assert!(
            error.starts_with(
                "src/bin/Pack Tool.cpp would make the program `Pack Tool`, but that is not a valid name: \
                 it must start with a lowercase letter"
            ),
            "{error}"
        );
        assert!(error.ends_with("rename the file"), "{error}");
        let error = error_of(&["src/bin/My/main.cpp"], "");
        assert!(error.ends_with("rename the directory"), "{error}");
    }

    #[test]
    fn own_header_in_angle_brackets_is_found() {
        let own: BTreeSet<String> = ["app/app.hpp".to_owned()].into();
        let text = "#include <vector>\n  #  include <app/app.hpp>\n#include \"app/app.hpp\"\n// #include <app/app.hpp>\n";
        let found = angle_includes_of_own_headers(text, &own);
        assert_eq!(found, [AngleInclude { line: 2, header: "app/app.hpp".to_owned() }]);
    }

    #[test]
    fn includes_in_comments_and_disabled_code_do_not_count() {
        let own: BTreeSet<String> = ["app/app.hpp".to_owned()].into();
        let text = "\
/*
#include <app/app.hpp>
*/ #include <app/app.hpp>
/* one */ #include <app/app.hpp> // two
const char* s = \"/*\"; #include <app/app.hpp>
#if 0
#include <app/app.hpp>
#  ifdef X
#include <app/app.hpp>
#  endif
#include <app/app.hpp>
#else
#include <app/app.hpp>
#endif
#if 1
#if 0 /* off */
#include <app/app.hpp>
#elif defined(Y)
#include <app/app.hpp>
#endif
#endif
#include_next <app/app.hpp>
";
        let lines: Vec<usize> =
            angle_includes_of_own_headers(text, &own).iter().map(|found| found.line).collect();
        assert_eq!(lines, [3, 4, 13, 19]);
    }
}
