//! What `doctor` reports: the findings as data, the problems and hints that
//! follow from them, and the text shown to the user.

use std::path::{Path, PathBuf};

use crate::brand;
use crate::c_std::{CStd, CYear};
use crate::compiler::{self, CompilerFamily};
use crate::cxx_std::{CxxStandard, CxxStd};
use crate::generate::StepTool;
use crate::pkg_config::{Found, ModuleName};
use crate::target::{CompilerKind, Os};
use crate::toolchain::{CompilerId, Toolchain, Vendor};
use crate::tools::Tool;
use crate::version::{Version, VersionReq};

/// Errors are kept as the message that explains them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub tool_version: String,
    pub platform: String,
    pub home: Result<PathBuf, String>,
    pub compiler: Result<Compiler, String>,
    pub tools: Vec<(Tool, Lookup)>,
    /// `None` outside a workspace.
    pub workspace: Option<Result<Workspace, String>>,
    /// `None` outside a package, and at the top of a workspace that is no package.
    pub package: Option<Result<Package, String>>,
    pub hints: Vec<String>,
    /// Build settings of the environment that build steps do not get, by name.
    pub withheld: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compiler {
    pub toolchain: Toolchain,
    /// The standards the compiler accepts, oldest first.
    pub standards: Vec<Standard>,
    /// What the C compiler is, if it answered.
    pub c_id: Option<CompilerId>,
    /// The C standards the C compiler accepts, oldest first.
    pub c_standards: Vec<CStandard>,
    /// For a target that needs them, the tools that `fracht bundle` changes
    /// libraries with, and where they are.
    pub bundle_tools: Vec<(&'static str, Option<PathBuf>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CStandard {
    pub year: CYear,
    /// False if the compiler only knows the standard under its draft name.
    pub complete: bool,
}

impl CStandard {
    fn draft_flag(self, gnu: bool, family: &dyn CompilerFamily) -> String {
        draft_flag(family, compiler::Standard::C(CStd { year: self.year, gnu }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standard {
    pub standard: CxxStd,
    /// False if the compiler only knows the standard under its draft name.
    pub complete: bool,
}

impl Standard {
    fn draft_flag(self, family: &dyn CompilerFamily) -> String {
        draft_flag(family, compiler::Standard::Cxx(self.standard.into()))
    }
}

/// How the compiler is asked for a standard that it knows only as a draft.
fn draft_flag(family: &dyn CompilerFamily, standard: compiler::Standard) -> String {
    family.standard_flags(standard).pop().unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// The version is `None` if the tool's answer to `--version` has none.
    Found {
        path: PathBuf,
        version: Option<Version>,
    },
    NotFound,
    /// Chosen by the user but not usable; the message says why.
    Unusable(String),
}

/// The workspace the command runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub manifest: PathBuf,
    /// The directories of the members, relative to the top, sorted.
    pub members: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub cxx_std: Option<CxxStandard>,
    pub c_std: Option<CStd>,
    /// The manifest's `[tools]` table with what was found for each entry.
    pub requirements: Vec<Requirement>,
    /// `[system-dependencies]` as they apply to the compiler's target, with
    /// what was found for each, or the message that says why not.
    pub system_dependencies: Vec<(ModuleName, VersionReq, Result<Found, String>)>,
    /// `[conan]` as written, with what Conan installed for it, if the package has the table.
    pub conan: Option<(String, Result<Installed, String>)>,
    /// The name of each `[[generate]]` step with the program found for its tool,
    /// or the message that says why none was.
    pub generate: Vec<(String, Result<StepTool, String>)>,
}

/// What Conan installed for `[conan]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    Nothing,
    /// It was installed from what is there now, into this directory.
    Current(PathBuf),
    OutOfDate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    pub program: String,
    pub versions: VersionReq,
    pub lookup: Lookup,
}

impl Requirement {
    fn problem(&self) -> Option<String> {
        let Self { program, versions, lookup } = self;
        match lookup {
            Lookup::Found { version: Some(version), .. } if versions.matches(version) => None,
            Lookup::Found { path, version: Some(version) } => Some(format!(
                "{program} {version} ({}) does not satisfy the requirement `{versions}` in {}",
                path.display(),
                brand::MANIFEST_FILE
            )),
            Lookup::Found { path, version: None } => Some(format!(
                "{program} ({}) does not tell its version, \
                 so the requirement `{versions}` in {} cannot be checked",
                path.display(),
                brand::MANIFEST_FILE
            )),
            Lookup::NotFound => Some(format!(
                "{program}, which {} requires as `{versions}`, was not found",
                brand::MANIFEST_FILE
            )),
            Lookup::Unusable(reason) => Some(reason.clone()),
        }
    }

    fn summary(&self) -> String {
        let finding = match &self.lookup {
            Lookup::Found { version: Some(version), .. } if self.versions.matches(version) => {
                format!("found {version}")
            }
            Lookup::Found { path, version: Some(version) } => {
                format!("not satisfied by {version} at {}", path.display())
            }
            Lookup::Found { path, version: None } => {
                format!("unknown version at {}", path.display())
            }
            Lookup::NotFound => "not found".to_owned(),
            Lookup::Unusable(reason) => reason.clone(),
        };
        format!("{} {}: {finding}", self.program, self.versions)
    }
}

impl Compiler {
    fn support(&self, standard: CxxStd) -> Option<Standard> {
        self.standards.iter().copied().find(|known| known.standard == standard)
    }

    fn c_support(&self, standard: CStd) -> Option<CStandard> {
        self.c_standards.iter().copied().find(|known| known.year == standard.year)
    }

    /// The C compiler as it is named in findings.
    fn c_name(&self) -> String {
        match &self.c_id {
            Some(id) => id.to_string(),
            None => self.toolchain.cc.to_string(),
        }
    }
}

impl Report {
    /// What keeps fracht from working here. `doctor` fails if there is any.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        problems.extend(self.home.as_ref().err().cloned());
        problems.extend(self.compiler.as_ref().err().cloned());
        if let Some(Err(reason)) = &self.workspace {
            problems.push(reason.clone());
        }
        match &self.package {
            None => {}
            Some(Err(reason)) => problems.push(reason.clone()),
            Some(Ok(package)) => {
                if let Ok(compiler) = &self.compiler
                    && let Some(cxx_std) = package.cxx_std
                    && compiler.support(cxx_std.level).is_none()
                {
                    problems.push(format!(
                        "{} ({}) does not support {cxx_std}, which package `{}` requires",
                        compiler.toolchain.id, compiler.toolchain.cxx, package.name
                    ));
                }
                if let Ok(compiler) = &self.compiler
                    && let Some(c_std) = package.c_std
                    && compiler.c_support(c_std).is_none()
                {
                    problems.push(format!(
                        "{} ({}) does not support {c_std}, which package `{}` requires",
                        compiler.c_name(),
                        compiler.toolchain.cc,
                        package.name
                    ));
                }
                problems.extend(package.requirements.iter().filter_map(Requirement::problem));
                if let Some((_, Err(problem))) = &package.conan {
                    problems.push(problem.clone());
                }
                let system = package.system_dependencies.iter();
                problems.extend(system.filter_map(|(_, _, found)| found.as_ref().err().cloned()));
                let generate = package.generate.iter();
                problems.extend(generate.filter_map(|(_, found)| found.as_ref().err().cloned()));
            }
        }
        problems
    }
}

pub struct Facts<'a> {
    /// As in `std::env::consts::OS`.
    pub os: &'a str,
    pub kernel_release: Option<&'a str>,
    /// The kernel's estimate of the entropy in its pool.
    pub entropy_bits: Option<u32>,
    pub compiler: Option<&'a Compiler>,
}

/// The kernel release that introduced the `getrandom` system call.
const GETRANDOM_SINCE: (u32, u32) = (3, 17);
const LOW_ENTROPY_BITS: u32 = 200;
const SYSTEM_COMPILER_DIR: &str = "/usr/bin";

/// Advice for situations that are not errors but are known to cost time.
pub fn hints(facts: &Facts<'_>) -> Vec<String> {
    let mut hints = Vec::new();

    let lacks_getrandom =
        |release: &&str| kernel_version(release).is_some_and(|kernel| kernel < GETRANDOM_SINCE);
    if facts.os == "linux"
        && let Some(release) = facts.kernel_release.filter(lacks_getrandom)
        && let Some(bits) = facts.entropy_bits.filter(|bits| *bits < LOW_ENTROPY_BITS)
    {
        hints.push(format!(
            "HTTPS downloads can block until the kernel has gathered entropy; \
             its pool holds {bits} bits\n  \
             kernel {release} has no getrandom(), so TLS reads /dev/random, \
             which waits while the pool is low\n  \
             wait for it to fill, or run an entropy daemon such as rngd or haveged"
        ));
    }

    if let Some(compiler) = facts.compiler.map(|compiler| &compiler.toolchain)
        && compiler.id.vendor == Vendor::Gcc
        && let Some(dir) = compiler.cxx.program.parent()
        && dir != Path::new(SYSTEM_COMPILER_DIR)
    {
        hints.push(format!(
            "clangd needs `--query-driver={}/*` to find the system headers of {}\n  \
             add it to the arguments your editor starts clangd with",
            dir.display(),
            compiler.id
        ));
    }

    if let Some(compiler) = facts.compiler.map(|compiler| &compiler.toolchain) {
        let target = compiler.target.target();
        let unknown: Vec<&str> = [("os", target.os.is_none()), ("arch", target.arch.is_none())]
            .into_iter()
            .filter_map(|(fact, unknown)| unknown.then_some(fact))
            .collect();
        if !unknown.is_empty() {
            hints.push(format!(
                "the target `{}` of {} was not recognized: fracht does not know its {}\n  \
                 in [target.'cfg(…)'] tables, a condition on it never holds and only `not(…)` of it does",
                compiler.target,
                compiler.id,
                unknown.join(" or ")
            ));
        }
    }
    hints
}

/// Major and minor number of a release such as `2.6.32-754.el6.x86_64`.
fn kernel_version(release: &str) -> Option<(u32, u32)> {
    let mut numbers = release.split('.').map(|part| {
        let end = part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len());
        part[..end].parse::<u32>().ok()
    });
    Some((numbers.next()??, numbers.next()??))
}

const INDENT: &str = "  ";
const ENVIRONMENT_DOCS: &str =
    "https://sockel12.github.io/fracht/reference/environment-variables.html#passed-to-a-build";
const COLUMN_GAP: &str = "  ";

pub fn render(report: &Report) -> String {
    let mut out = format!("{} {}\n", brand::TOOL_NAME, report.tool_version);
    let home = match &report.home {
        Ok(home) => home.display().to_string(),
        Err(reason) => reason.clone(),
    };
    table(&mut out, &[row(["platform", &report.platform]), row(["home", &home])]);

    out.push_str("\nCompiler\n");
    match &report.compiler {
        Ok(compiler) => table(&mut out, &compiler_rows(compiler)),
        Err(reason) => paragraphs(&mut out, std::slice::from_ref(reason)),
    }

    out.push_str("\nTools\n");
    let tools: Vec<Vec<String>> =
        report.tools.iter().map(|(tool, lookup)| tool_row(tool, lookup)).collect();
    table(&mut out, &tools);

    if !report.withheld.is_empty() {
        out.push_str("\nEnvironment\n");
        let names = report.withheld.join(", ");
        paragraphs(
            &mut out,
            &[format!(
                "{names}: set, but builds do not get them\n  \
                 flags belong in the profile or the manifest; see {ENVIRONMENT_DOCS}"
            )],
        );
    }

    match &report.workspace {
        None => {}
        Some(Err(reason)) => {
            out.push_str("\nWorkspace\n");
            paragraphs(&mut out, std::slice::from_ref(reason));
        }
        Some(Ok(workspace)) => {
            out.push_str("\nWorkspace\n");
            let members = if workspace.members.is_empty() {
                "none".to_owned()
            } else {
                workspace.members.join(", ")
            };
            table(
                &mut out,
                &[
                    row(["manifest", &workspace.manifest.display().to_string()]),
                    row(["members", &members]),
                ],
            );
        }
    }

    match &report.package {
        None => {}
        Some(Err(reason)) => {
            out.push_str("\nPackage\n");
            paragraphs(&mut out, std::slice::from_ref(reason));
        }
        Some(Ok(package)) => {
            out.push_str("\nPackage\n");
            table(&mut out, &package_rows(package, report.compiler.as_ref().ok()));
        }
    }

    for (title, items) in [("Hints", &report.hints), ("Problems", &report.problems())] {
        if !items.is_empty() {
            out.push_str(&format!("\n{title}\n"));
            paragraphs(&mut out, items);
        }
    }
    out
}

fn row<const N: usize>(cells: [&str; N]) -> Vec<String> {
    cells.iter().map(|cell| (*cell).to_owned()).collect()
}

fn compiler_rows(compiler: &Compiler) -> Vec<Vec<String>> {
    let family = compiler.toolchain.family();
    let standards: Vec<String> = compiler
        .standards
        .iter()
        .map(|known| {
            if known.complete {
                known.standard.to_string()
            } else {
                format!("{} (draft only, {})", known.standard, known.draft_flag(family))
            }
        })
        .collect();
    let standards = if standards.is_empty() { "none".to_owned() } else { standards.join(", ") };
    let toolchain = &compiler.toolchain;
    // The compilers as they are run, arguments included.
    let mut rows = vec![
        row(["c++", &toolchain.cxx.to_string()]),
        row(["identity", &toolchain.id.to_string()]),
        row(["target", toolchain.target.as_str()]),
        row(["cfg", &cfg_facts(toolchain)]),
        row(["standards", &format!("{standards}\n{}", c_standards(compiler))]),
        row(["cc", &toolchain.cc.to_string()]),
        row(["ar", &toolchain.ar.display().to_string()]),
    ];
    for (name, path) in &compiler.bundle_tools {
        let shown = match path {
            Some(path) => path.display().to_string(),
            None => "not found; `fracht bundle` needs it, from the Xcode command line tools \
                     (xcode-select --install)"
                .to_owned(),
        };
        rows.push(row([name, &shown]));
    }
    rows
}

fn c_standards(compiler: &Compiler) -> String {
    let family = compiler.toolchain.family();
    let standards: Vec<String> = compiler
        .c_standards
        .iter()
        .map(|known| {
            if known.complete {
                known.year.to_string()
            } else {
                format!("{} (draft only, {})", known.year, known.draft_flag(false, family))
            }
        })
        .collect();
    let named = |id: &CompilerId| format!("{id}: ");
    let prefix = compiler.c_id.as_ref().filter(|id| **id != compiler.toolchain.id).map(named);
    let standards = if standards.is_empty() { "none".to_owned() } else { standards.join(", ") };
    format!("{}{standards}", prefix.unwrap_or_default())
}

/// What the conditions of `[target.'cfg(…)']` tables are evaluated against.
fn cfg_facts(compiler: &Toolchain) -> String {
    let target = compiler.target.target();
    let mut facts = vec![
        target.os.map_or("os unknown".to_owned(), |os| format!("os = \"{os}\"")),
        target.arch.map_or("arch unknown".to_owned(), |arch| format!("arch = \"{arch}\"")),
        format!("compiler = \"{}\"", CompilerKind::from(compiler.id.vendor)),
    ];
    match target.os {
        Some(Os::Windows) => facts.push("windows".to_owned()),
        Some(os) if os.is_unix() => facts.push("unix".to_owned()),
        _ => {}
    }
    facts.join(", ")
}

fn tool_row(tool: &Tool, lookup: &Lookup) -> Vec<String> {
    match lookup {
        Lookup::Found { path, version } => {
            let version = version.as_ref().map_or("unknown".to_owned(), Version::to_string);
            row([tool.program, &version, &path.display().to_string()])
        }
        Lookup::NotFound => row([tool.program, &format!("not found; {}", tool.needed_by)]),
        Lookup::Unusable(reason) => row([tool.program, reason]),
    }
}

fn package_rows(package: &Package, compiler: Option<&Compiler>) -> Vec<Vec<String>> {
    let verdict = |name: String, known: Option<(bool, String)>| match known {
        Some((true, _)) => format!(", supported by {name}"),
        Some((false, draft)) => format!(", supported by {name} only as a draft ({draft})"),
        None => format!(", not supported by {name}"),
    };
    let mut rows = vec![row(["name", &package.name]), row(["version", &package.version])];
    if let Some(cxx_std) = package.cxx_std {
        let support = compiler.map(|compiler| {
            let draft =
                || draft_flag(compiler.toolchain.family(), compiler::Standard::Cxx(cxx_std));
            let known = compiler.support(cxx_std.level).map(|known| (known.complete, draft()));
            verdict(compiler.toolchain.id.to_string(), known)
        });
        rows.push(row(["cxx-std", &format!("{cxx_std}{}", support.unwrap_or_default())]));
    }
    if let Some(c_std) = package.c_std {
        let support = compiler.map(|compiler| {
            let known = compiler.c_support(c_std);
            let family = compiler.toolchain.family();
            let known = known.map(|known| (known.complete, known.draft_flag(c_std.gnu, family)));
            verdict(compiler.c_name(), known)
        });
        rows.push(row(["c-std", &format!("{c_std}{}", support.unwrap_or_default())]));
    }
    rows.extend(
        package.requirements.iter().map(|requirement| row(["requires", &requirement.summary()])),
    );
    if let Some((table, installed)) = &package.conan {
        let finding = match installed {
            Ok(Installed::Current(dir)) => format!("installed and current in {}", dir.display()),
            Ok(Installed::Nothing) => {
                format!("not installed yet; `{} build` runs conan install", brand::TOOL_NAME)
            }
            Ok(Installed::OutOfDate) => {
                format!("out of date; `{} build` runs conan install again", brand::TOOL_NAME)
            }
            Err(_) => "not usable; see Problems".to_owned(),
        };
        rows.push(row(["conan", &format!("{table}: {finding}")]));
    }
    for (key, versions, found) in &package.system_dependencies {
        let finding = match found {
            Ok(Found { module, version, path, .. }) => {
                let module =
                    if module == key.as_str() { String::new() } else { format!("{module} ") };
                let version = version.as_deref().unwrap_or("without a version");
                format!("found {module}{version} at {}", path.display())
            }
            Err(_) => "not usable; see Problems".to_owned(),
        };
        rows.push(row(["system", &format!("{key} {versions}: {finding}")]));
    }
    for (name, found) in &package.generate {
        let finding = match found {
            Ok(StepTool::Found(program)) => program.display().to_string(),
            Ok(StepTool::Built { package }) => format!("built from package `{package}`"),
            Err(_) => "not found; see Problems".to_owned(),
        };
        rows.push(row(["generate", &format!("{name}: {finding}")]));
    }
    rows
}

/// Appends the rows with their columns lined up. The last cell of a row may
/// be of any length and have several lines.
fn table(out: &mut String, rows: &[Vec<String>]) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|column| {
            let padded = rows.iter().filter(|row| row.len() > column + 1);
            padded.map(|row| row[column].chars().count()).max().unwrap_or(0)
        })
        .collect();
    for row in rows {
        let Some((last, padded)) = row.split_last() else { continue };
        let mut line = INDENT.to_owned();
        for (cell, width) in padded.iter().zip(&widths) {
            line.push_str(&format!("{cell:<width$}{COLUMN_GAP}"));
        }
        let below = format!("\n{}", " ".repeat(line.chars().count()));
        out.push_str(&line);
        out.push_str(&last.replace('\n', &below));
        out.push('\n');
    }
}

fn paragraphs(out: &mut String, paragraphs: &[String]) {
    for paragraph in paragraphs {
        out.push_str(INDENT);
        out.push_str(&paragraph.trim_end().replace('\n', &format!("\n{INDENT}")));
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::Triple;
    use crate::toolchain::{CompilerId, Driver};
    use crate::tools;

    fn old_gcc(dir: &str) -> Compiler {
        Compiler {
            toolchain: Toolchain {
                cxx: Driver::new(Path::new(dir).join("g++")),
                cc: Driver::new(Path::new(dir).join("gcc")),
                ar: "/usr/bin/ar".into(),
                id: CompilerId { vendor: Vendor::Gcc, version: [4, 4, 7] },
                target: Triple::new("x86_64-redhat-linux".to_owned()),
                cxx_std: None,
                cxx_std_gnu: None,
                c_stds: Default::default(),
            },
            standards: vec![
                Standard { standard: CxxStd::Cxx98, complete: true },
                Standard { standard: CxxStd::Cxx11, complete: false },
            ],
            c_id: Some(CompilerId { vendor: Vendor::Gcc, version: [4, 4, 7] }),
            c_standards: vec![
                CStandard { year: CYear::C90, complete: true },
                CStandard { year: CYear::C99, complete: true },
            ],
            bundle_tools: Vec::new(),
        }
    }

    fn found(path: &str, version: &str) -> Lookup {
        Lookup::Found { path: path.into(), version: Some(version.parse().unwrap()) }
    }

    fn requirement(versions: &str, lookup: Lookup) -> Requirement {
        Requirement {
            program: "clang-format".to_owned(),
            versions: versions.parse().unwrap(),
            lookup,
        }
    }

    fn package(cxx_std: CxxStd, requirements: Vec<Requirement>) -> Package {
        Package {
            name: "app".to_owned(),
            version: "0.1.0".to_owned(),
            cxx_std: Some(cxx_std.into()),
            c_std: None,
            requirements,
            system_dependencies: Vec::new(),
            conan: None,
            generate: Vec::new(),
        }
    }

    fn report() -> Report {
        Report {
            tool_version: "0.1.0".to_owned(),
            platform: "x86_64 linux, kernel 2.6.32-754.el6.x86_64".to_owned(),
            home: Ok("/home/dev/.fracht".into()),
            compiler: Ok(old_gcc("/usr/bin")),
            tools: vec![
                (tools::CLANG_FORMAT, found("/usr/bin/clang-format", "18.1.8")),
                (tools::CLANG_TIDY, Lookup::NotFound),
                (tools::GIT, Lookup::Found { path: "/usr/bin/git".into(), version: None }),
            ],
            workspace: None,
            package: None,
            hints: Vec::new(),
            withheld: Vec::new(),
        }
    }

    #[test]
    fn a_workspace_gets_a_section_with_its_members() {
        let workspace = Workspace {
            manifest: "/src/shop/Fracht.toml".into(),
            members: vec![".".to_owned(), "libs/core".to_owned()],
        };
        let text = render(&Report { workspace: Some(Ok(workspace)), ..report() });
        assert!(
            text.contains(
                "\n\nWorkspace\n  manifest  /src/shop/Fracht.toml\n  members   ., libs/core\n"
            ),
            "{text}"
        );
        let broken = Report { workspace: Some(Err("not a member".to_owned())), ..report() };
        assert_eq!(broken.problems(), ["not a member"]);
    }

    #[test]
    fn withheld_build_settings_get_a_section_of_their_own() {
        let report = Report { withheld: vec!["CFLAGS".to_owned(), "CPATH".to_owned()], ..report() };
        let text = render(&report);
        let section = format!(
            "\n\nEnvironment\n  CFLAGS, CPATH: set, but builds do not get them\n    \
             flags belong in the profile or the manifest; see {ENVIRONMENT_DOCS}\n"
        );
        assert!(text.ends_with(&section), "{text}");
        assert!(report.problems().is_empty());
        assert!(!render(&Report { withheld: Vec::new(), ..report }).contains("Environment"));
    }

    #[test]
    fn report_outside_a_package_lines_up_its_columns() {
        let expected = "\
fracht 0.1.0
  platform  x86_64 linux, kernel 2.6.32-754.el6.x86_64
  home      /home/dev/.fracht

Compiler
  c++        /usr/bin/g++
  identity   GCC 4.4.7
  target     x86_64-redhat-linux
  cfg        os = \"linux\", arch = \"x86_64\", compiler = \"gcc\", unix
  standards  C++98, C++11 (draft only, -std=c++0x)
             C90, C99
  cc         /usr/bin/gcc
  ar         /usr/bin/ar

Tools
  clang-format  18.1.8   /usr/bin/clang-format
  clang-tidy    not found; `fracht tidy` needs it
  git           unknown  /usr/bin/git
";
        assert_eq!(render(&report()), expected);
        assert!(report().problems().is_empty());
    }

    #[test]
    fn the_tools_that_bundle_for_macos_are_shown_found_or_not() {
        let mut report = report();
        if let Ok(compiler) = report.compiler.as_mut() {
            compiler.bundle_tools = vec![
                ("install_name_tool", Some("/usr/bin/install_name_tool".into())),
                ("codesign", None),
            ];
        }
        let text = render(&report);
        assert!(
            text.contains(
                "  ar                 /usr/bin/ar\n  install_name_tool  /usr/bin/install_name_tool\n  \
                 codesign           not found; `fracht bundle` needs it, from the Xcode command \
                 line tools (xcode-select --install)\n"
            ),
            "{text}"
        );
        assert!(report.problems().is_empty(), "only bundling needs them");
    }

    #[test]
    fn package_section_shows_draft_support_and_met_requirements() {
        let met = requirement(">=18, <19", found("/usr/bin/clang-format", "18.1.8"));
        let report = Report { package: Some(Ok(package(CxxStd::Cxx11, vec![met]))), ..report() };
        let expected = "
Package
  name      app
  version   0.1.0
  cxx-std   C++11, supported by GCC 4.4.7 only as a draft (-std=c++0x)
  requires  clang-format >=18, <19: found 18.1.8
";
        let text = render(&report);
        assert!(text.ends_with(expected), "{text}");
        assert!(report.problems().is_empty());
    }

    #[test]
    fn unsupported_standard_and_unmet_requirements_are_problems() {
        let requirements = vec![
            requirement(">=18, <19", found("/opt/bin/clang-format", "17.0.6")),
            requirement(">=18", Lookup::NotFound),
            requirement("*", Lookup::Found { path: "/opt/bin/clang-format".into(), version: None }),
        ];
        let report = Report { package: Some(Ok(package(CxxStd::Cxx17, requirements))), ..report() };
        let expected = "
Package
  name      app
  version   0.1.0
  cxx-std   C++17, not supported by GCC 4.4.7
  requires  clang-format >=18, <19: not satisfied by 17.0.6 at /opt/bin/clang-format
  requires  clang-format >=18: not found
  requires  clang-format *: unknown version at /opt/bin/clang-format

Problems
  GCC 4.4.7 (/usr/bin/g++) does not support C++17, which package `app` requires
  clang-format 17.0.6 (/opt/bin/clang-format) does not satisfy the requirement `>=18, <19` in Fracht.toml
  clang-format, which Fracht.toml requires as `>=18`, was not found
  clang-format (/opt/bin/clang-format) does not tell its version, so the requirement `*` in Fracht.toml cannot be checked
";
        let text = render(&report);
        assert!(text.ends_with(expected), "{text}");
        assert_eq!(report.problems().len(), 4);
    }

    #[test]
    fn system_dependencies_show_what_was_found_and_what_was_not() {
        let found = |key: &str, module: &str, version: Option<&str>| Found {
            key: key.parse().unwrap(),
            module: module.to_owned(),
            version: version.map(str::to_owned),
            path: format!("/usr/lib/pkgconfig/{module}.pc").into(),
        };
        let missing = "system dependency `png` of package `app` was not found\n  looked for png.pc in:\n    /usr/lib/pkgconfig\n  install …";
        let mut package = package(CxxStd::Cxx98, Vec::new());
        package.system_dependencies = vec![
            (
                "boost-filesystem".parse().unwrap(),
                ">=1.80".parse().unwrap(),
                Ok(found("boost-filesystem", "boost_filesystem", Some("1.86.0"))),
            ),
            ("png".parse().unwrap(), "*".parse().unwrap(), Err(missing.to_owned())),
            (
                "zlib".parse().unwrap(),
                "^1.2".parse().unwrap(),
                Ok(found("zlib", "zlib", Some("1.3.1"))),
            ),
        ];
        let report = Report { package: Some(Ok(package)), ..report() };
        let expected = "
  system   boost-filesystem >=1.80: found boost_filesystem 1.86.0 at /usr/lib/pkgconfig/boost_filesystem.pc
  system   png *: not usable; see Problems
  system   zlib ^1.2: found 1.3.1 at /usr/lib/pkgconfig/zlib.pc

Problems
  system dependency `png` of package `app` was not found
    looked for png.pc in:
      /usr/lib/pkgconfig
    install …
";
        let text = render(&report);
        assert!(text.ends_with(expected), "{text}");
        assert_eq!(report.problems().len(), 1);
    }

    #[test]
    fn generate_steps_show_their_tools_found_or_not() {
        let missing = "tool `rcc` of [[generate]] `resources` in package `app` was not found\n  looked for it …";
        let mut package = package(CxxStd::Cxx98, Vec::new());
        package.generate = vec![
            ("moc".to_owned(), Ok(StepTool::Found("/opt/qt/libexec/moc".into()))),
            ("resources".to_owned(), Err(missing.to_owned())),
            ("schema".to_owned(), Ok(StepTool::Built { package: "schemac".to_owned() })),
        ];
        let report = Report { package: Some(Ok(package)), ..report() };
        let expected = "
  generate  moc: /opt/qt/libexec/moc
  generate  resources: not found; see Problems
  generate  schema: built from package `schemac`

Problems
  tool `rcc` of [[generate]] `resources` in package `app` was not found
    looked for it …
";
        let text = render(&report);
        assert!(text.ends_with(expected), "{text}");
        assert_eq!(report.problems().len(), 1);
    }

    #[test]
    fn conan_shows_whether_its_install_is_current() {
        let with = |installed| {
            let mut package = package(CxxStd::Cxx98, Vec::new());
            package.conan = Some(("conanfile.txt with profile gcc11".to_owned(), installed));
            Report { package: Some(Ok(package)), ..report() }
        };
        let current = render(&with(Ok(Installed::Current("/p/build/conan".into()))));
        assert!(
            current.ends_with(
                "  conan    conanfile.txt with profile gcc11: installed and current in /p/build/conan\n"
            ),
            "{current}"
        );
        let nothing = render(&with(Ok(Installed::Nothing)));
        assert!(nothing.contains(": not installed yet; `fracht build` runs conan install\n"));
        let stale = render(&with(Ok(Installed::OutOfDate)));
        assert!(stale.contains(": out of date; `fracht build` runs conan install again\n"));
        let broken = with(Err("package `app` has [conan], but conan not found".to_owned()));
        assert!(render(&broken).ends_with(
            ": not usable; see Problems\n\nProblems\n  package `app` has [conan], but conan not found\n"
        ));
        assert_eq!(broken.problems().len(), 1);
    }

    #[test]
    fn missing_compiler_home_and_broken_manifest_are_problems_shown_with_their_advice() {
        let no_compiler = "no C++ compiler found\n  looked for c++ in PATH; set CXX to choose one";
        let report = Report {
            home: Err("cannot find a home directory".to_owned()),
            compiler: Err(no_compiler.to_owned()),
            tools: vec![(
                tools::CLANG_FORMAT,
                Lookup::Unusable("CLANG_FORMAT is wrong".to_owned()),
            )],
            package: Some(Err("/p/Fracht.toml: bad".to_owned())),
            ..report()
        };
        let expected = "\
fracht 0.1.0
  platform  x86_64 linux, kernel 2.6.32-754.el6.x86_64
  home      cannot find a home directory

Compiler
  no C++ compiler found
    looked for c++ in PATH; set CXX to choose one

Tools
  clang-format  CLANG_FORMAT is wrong

Package
  /p/Fracht.toml: bad

Problems
  cannot find a home directory
  no C++ compiler found
    looked for c++ in PATH; set CXX to choose one
  /p/Fracht.toml: bad
";
        assert_eq!(render(&report), expected);
    }

    #[test]
    fn package_without_a_compiler_shows_its_standard_without_a_verdict() {
        let report = Report {
            compiler: Err("no C++ compiler found".to_owned()),
            package: Some(Ok(package(CxxStd::Cxx17, Vec::new()))),
            ..report()
        };
        assert!(render(&report).contains("  cxx-std  C++17\n"));
        assert_eq!(report.problems(), ["no C++ compiler found"]);
    }

    #[test]
    fn gnu_dialect_of_the_package_is_shown_with_its_draft_flag() {
        let gnu11 = CxxStandard { level: CxxStd::Cxx11, gnu: true };
        let package = Package { cxx_std: Some(gnu11), ..package(CxxStd::Cxx11, Vec::new()) };
        let report = Report { package: Some(Ok(package)), ..report() };
        let text = render(&report);
        assert!(
            text.contains(
                "  cxx-std  GNU C++11, supported by GCC 4.4.7 only as a draft (-std=gnu++0x)\n"
            ),
            "{text}"
        );
        assert!(report.problems().is_empty());
    }

    #[test]
    fn c_standard_of_a_c_package_is_checked_against_the_c_compiler() {
        let c_package = |c_std: &str| Package {
            cxx_std: None,
            c_std: Some(c_std.parse().unwrap()),
            ..package(CxxStd::Cxx98, Vec::new())
        };
        let mut compiler = old_gcc("/usr/bin");
        compiler.c_standards.push(CStandard { year: CYear::C11, complete: false });
        let with_compiler = Report { compiler: Ok(compiler), ..report() };
        let report = Report { package: Some(Ok(c_package("gnu11"))), ..with_compiler.clone() };
        let text = render(&report);
        assert!(text.contains("\n             C90, C99, C11 (draft only, -std=c1x)\n"), "{text}");
        assert!(
            text.contains(
                "  c-std    GNU C11, supported by GCC 4.4.7 only as a draft (-std=gnu1x)\n"
            ),
            "{text}"
        );
        assert!(!text.contains("cxx-std"), "{text}");
        assert!(report.problems().is_empty());

        let report = Report { package: Some(Ok(c_package("17"))), ..with_compiler };
        assert!(render(&report).contains("  c-std    C17, not supported by GCC 4.4.7\n"));
        assert_eq!(
            report.problems(),
            ["GCC 4.4.7 (/usr/bin/gcc) does not support C17, which package `app` requires"]
        );
    }

    #[test]
    fn hints_are_listed_with_their_details_indented() {
        let report = Report { hints: vec!["first\n  detail".to_owned()], ..report() };
        assert!(render(&report).ends_with("\nHints\n  first\n    detail\n"));
    }

    fn facts<'a>(
        os: &'a str,
        kernel_release: &'a str,
        entropy_bits: u32,
        compiler: Option<&'a Compiler>,
    ) -> Facts<'a> {
        Facts {
            os,
            kernel_release: Some(kernel_release),
            entropy_bits: Some(entropy_bits),
            compiler,
        }
    }

    #[test]
    fn low_entropy_matters_only_on_kernels_without_getrandom() {
        let hints = hints(&facts("linux", "2.6.32-754.el6.x86_64", 52, None));
        assert_eq!(hints.len(), 1);
        assert!(hints[0].starts_with(
            "HTTPS downloads can block until the kernel has gathered entropy; its pool holds 52 bits\n"
        ));
        assert!(hints[0].contains("kernel 2.6.32-754.el6.x86_64 has no getrandom()"));

        for (os, release, bits) in [
            ("linux", "2.6.32-754.el6.x86_64", 3000),
            ("linux", "3.17.0", 10),
            ("linux", "6.8.0-45-generic", 10),
            ("linux", "3.16.7-ckt20", 200),
            ("macos", "2.6.32", 10),
            ("linux", "unreadable", 10),
        ] {
            assert!(hints_for(os, release, bits).is_empty(), "{os} {release} {bits}");
        }
        assert_eq!(hints_for("linux", "3.16.7-ckt20", 199).len(), 1);
        assert_eq!(hints_for("linux", "3.2-rc1", 0).len(), 1);
    }

    fn hints_for(os: &str, release: &str, bits: u32) -> Vec<String> {
        hints(&facts(os, release, bits, None))
    }

    #[test]
    fn unknown_kernel_or_entropy_gives_no_hint() {
        let unknown =
            Facts { os: "linux", kernel_release: None, entropy_bits: None, compiler: None };
        assert!(hints(&unknown).is_empty());
        let no_entropy = Facts { kernel_release: Some("2.6.32"), ..unknown };
        assert!(hints(&no_entropy).is_empty());
    }

    #[test]
    fn gcc_outside_the_system_directory_needs_a_query_driver_for_clangd() {
        let elsewhere = old_gcc("/opt/rh/devtoolset-9/root/usr/bin");
        let hints_elsewhere = hints(&facts("linux", "6.8.0", 256, Some(&elsewhere)));
        assert_eq!(
            hints_elsewhere,
            [
                "clangd needs `--query-driver=/opt/rh/devtoolset-9/root/usr/bin/*` to find the system headers of GCC 4.4.7\n  \
              add it to the arguments your editor starts clangd with"
            ]
        );

        let system = old_gcc("/usr/bin");
        assert!(hints(&facts("linux", "6.8.0", 256, Some(&system))).is_empty());

        let mut clang = old_gcc("/opt/llvm/bin");
        clang.toolchain.id = CompilerId { vendor: Vendor::Clang, version: [18, 1, 0] };
        assert!(hints(&facts("linux", "6.8.0", 256, Some(&clang))).is_empty());
    }

    #[test]
    fn cfg_facts_follow_the_target_and_the_compiler() {
        let compiler = |vendor, target: &str| {
            let mut compiler = old_gcc("/usr/bin");
            compiler.toolchain.id = CompilerId { vendor, version: [17, 0, 0] };
            compiler.toolchain.target = Triple::new(target.to_owned());
            compiler
        };
        for (vendor, target, facts) in [
            (
                Vendor::AppleClang,
                "arm64-apple-darwin25.1.0",
                "os = \"macos\", arch = \"aarch64\", compiler = \"clang\", unix",
            ),
            (
                Vendor::Gcc,
                "x86_64-w64-mingw32",
                "os = \"windows\", arch = \"x86_64\", compiler = \"gcc\", windows",
            ),
            (
                Vendor::Clang,
                "riscv64-unknown-netbsd",
                "os unknown, arch unknown, compiler = \"clang\"",
            ),
        ] {
            let report = Report { compiler: Ok(compiler(vendor, target)), ..report() };
            assert!(
                render(&report).contains(&format!("\n  cfg        {facts}\n")),
                "{}",
                render(&report)
            );
        }

        let unknown = compiler(Vendor::Gcc, "riscv64-linux-gnu");
        let found = hints(&facts("linux", "6.8.0", 256, Some(&unknown)));
        assert_eq!(
            found,
            [
                "the target `riscv64-linux-gnu` of GCC 17.0.0 was not recognized: fracht does not know its arch\n  \
                 in [target.'cfg(…)'] tables, a condition on it never holds and only `not(…)` of it does"
            ]
        );
        let empty = compiler(Vendor::Gcc, "");
        assert!(hints(&facts("linux", "6.8.0", 256, Some(&empty)))[0].contains("its os or arch"));
    }

    #[test]
    fn kernel_release_is_read_up_to_its_minor_number() {
        assert_eq!(kernel_version("2.6.32-754.el6.x86_64"), Some((2, 6)));
        assert_eq!(kernel_version("6.8.0-45-generic"), Some((6, 8)));
        assert_eq!(kernel_version("4.4-custom"), Some((4, 4)));
        assert_eq!(kernel_version("5"), None);
        assert_eq!(kernel_version(""), None);
    }
}
