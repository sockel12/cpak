//! Finds the compiler and asks it what it is and which standards it accepts.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fracht_core::c_std::{CStd, CYear};
use fracht_core::compiler::{self, CompilerFamily, Language, Standard, gnu};
use fracht_core::cxx_std::{CxxStandard, CxxStd};
use fracht_core::environment;
use fracht_core::macho;
use fracht_core::target::{Mismatch, Os, TargetName, Triple};
use fracht_core::toolchain::{
    self, CompilerId, Driver, DriverNotFound, StdFlag, Toolchain, Vendor,
};

const CXX_NAMES: [&str; 3] = ["c++", "g++", "clang++"];
const CC_NAMES: [&str; 3] = ["cc", "gcc", "clang"];
/// Looked for as `<triple>-g++` and so on for `--target`.
const CROSS_CXX_NAMES: [&str; 3] = ["g++", "c++", "clang++"];
const CROSS_CC_NAMES: [&str; 3] = ["gcc", "cc", "clang"];
/// Driver names in an order where no earlier one is part of a later one's match:
/// `clang++` contains `g++`.
const DRIVER_PAIRS: [(&str, &str); 3] = [("clang++", "clang"), ("g++", "gcc"), ("c++", "cc")];

/// The settings that choose tools, normally read from the environment.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub cxx: Option<OsString>,
    pub cc: Option<OsString>,
    pub ar: Option<OsString>,
    pub path: Option<OsString>,
    /// The target of `--target`, whose cross compiler is looked for instead of the native one.
    pub target: Option<TargetName>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        Self { cxx: var("CXX"), cc: var("CC"), ar: var("AR"), path: var("PATH"), target: None }
    }

    pub fn with_target(self, target: Option<TargetName>) -> Self {
        Self { target, ..self }
    }

    fn cross_names(&self, names: &[&str]) -> Option<Vec<String>> {
        let target = self.target.as_ref()?;
        Some(names.iter().map(|name| format!("{target}-{name}")).collect())
    }

    /// A name is searched for in the absolute directories of PATH; anything
    /// with a directory is taken as it is.
    pub fn find(&self, program: &OsStr) -> Option<PathBuf> {
        let as_path = Path::new(program);
        if as_path.components().count() > 1 {
            return as_path.is_file().then(|| as_path.to_owned());
        }
        environment::program_dirs(self.path.as_ref()?)
            .into_iter()
            .map(|dir| dir.join(program))
            .find(|path| path.is_file())
    }

    fn find_first(&self, names: &[&str]) -> Option<PathBuf> {
        names.iter().find_map(|name| self.find(OsStr::new(name)))
    }

    fn chosen(
        &self,
        variable: &'static str,
        value: Option<&OsString>,
    ) -> Result<Option<PathBuf>, DetectError> {
        let Some(value) = value else { return Ok(None) };
        let not_found = || DetectError::ChosenToolMissing {
            variable,
            value: value.to_string_lossy().into_owned(),
        };
        self.find(value).map(Some).ok_or_else(not_found)
    }

    /// `CXX` and `CC` may hold a program with arguments, as make passes them to a shell.
    fn chosen_driver(
        &self,
        variable: &'static str,
        value: Option<&OsString>,
    ) -> Result<Option<Driver>, DetectError> {
        let Some(value) = value else { return Ok(None) };
        let text = value.to_string_lossy();
        Driver::parse(&text, |name| self.find(OsStr::new(name))).map(Some).map_err(
            |DriverNotFound { word }| {
                if word == text {
                    DetectError::ChosenToolMissing { variable, value: text.into_owned() }
                } else {
                    DetectError::ChosenDriverMissing { variable, value: text.into_owned(), word }
                }
            },
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DetectError {
    #[error(
        "no C++ compiler found\n  looked for c++, g++ and clang++ in PATH; set CXX to choose one"
    )]
    NoCompiler,
    #[error(
        "no C++ compiler for the target `{target}` found\n  \
         looked for {target}-g++, {target}-c++ and {target}-clang++ in PATH; \
         install a cross compiler for it, put its directory into PATH, \
         or set CXX to name the compiler directly"
    )]
    NoCrossCompiler { target: TargetName },
    #[error(
        "{compiler} builds for `{reported}`, not for the target `{target}`\n  \
         it reports `{reported}` for -dumpmachine, {reason}; {advice}",
        reported = reported.as_str().trim(),
        reason = match mismatch {
            Mismatch::System => "whose processor or operating system differs".to_owned(),
            Mismatch::CLibrary { wanted, found: Some(found) } => {
                format!("which builds for {found}, while `{target}` names {wanted}")
            }
            Mismatch::CLibrary { wanted, found: None } => {
                format!("which names no C library, while `{target}` names {wanted}")
            }
        },
        advice = match chosen_by {
            Some(variable) => format!(
                "set {variable} to a compiler for `{target}`, or unset it to look for {target}-{} in PATH",
                if *variable == "CC" { "gcc" } else { "g++" }
            ),
            None => "check that the compiler is installed under the right name".to_owned(),
        }
    )]
    WrongTarget {
        compiler: Driver,
        reported: Triple,
        target: TargetName,
        mismatch: Mismatch,
        /// The variable that named the compiler, if one did.
        chosen_by: Option<&'static str>,
    },
    #[error("{variable} is set to `{value}`, which does not exist")]
    ChosenToolMissing { variable: &'static str, value: String },
    #[error(
        "{variable} is set to `{value}`, but its first word `{word}` names no program\n  \
         a value with spaces is a program followed by its arguments, unless the whole value names a program"
    )]
    ChosenDriverMissing { variable: &'static str, value: String, word: String },
    #[error("cannot run {}: {source}", program.display())]
    Spawn { program: PathBuf, source: io::Error },
    #[error("{} does not behave like a {language} compiler\n{output}", program.display())]
    NotACompiler { program: PathBuf, language: &'static str, output: String },
    #[error("{}", unsupported(compiler, program, *required, *newest))]
    UnsupportedStandard {
        compiler: CompilerId,
        program: PathBuf,
        required: CxxStandard,
        newest: Option<Support>,
    },
    #[error("{}", unsupported_c(compiler, program, *required, package, *newest))]
    UnsupportedCStandard {
        compiler: CompilerId,
        program: PathBuf,
        required: CStd,
        package: String,
        newest: Option<(CStd, bool)>,
    },
}

fn unsupported_c(
    compiler: &CompilerId,
    program: &Path,
    required: CStd,
    package: &str,
    newest: Option<(CStd, bool)>,
) -> String {
    let mut text = format!(
        "{compiler} ({}) does not support {required}, which package `{package}` requires",
        program.display()
    );
    if let Some((standard, complete)) = newest {
        let partially = if complete { "" } else { ", and that only partially" };
        text.push_str(&format!("\n  the newest C standard it accepts is {standard}{partially}"));
    }
    text.push_str(&format!(
        "\n  set CC to a newer compiler or lower `c-std` in the manifest of `{package}`"
    ));
    text
}

fn unsupported(
    compiler: &CompilerId,
    program: &Path,
    required: CxxStandard,
    newest: Option<Support>,
) -> String {
    let mut text = format!(
        "{compiler} ({}) does not support {required}, which this package requires",
        program.display()
    );
    if let Some(Support { standard, complete }) = newest {
        let standard = CxxStandard { level: standard, ..required };
        let partially = if complete { "" } else { ", and that only partially" };
        text.push_str(&format!("\n  the newest standard it accepts is {standard}{partially}"));
    }
    text.push_str("\n  set CXX to a newer compiler or lower `cxx-std` in the manifest");
    text
}

/// How well a compiler knows a standard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Support {
    pub standard: CxxStd,
    /// False if the compiler only knows the standard under its draft name.
    pub complete: bool,
}

pub fn compiler(env: &Env) -> Result<Driver, DetectError> {
    if let Some(cxx) = env.chosen_driver("CXX", env.cxx.as_ref())? {
        return Ok(cxx);
    }
    let found = match (&env.target, env.cross_names(&CROSS_CXX_NAMES)) {
        (Some(target), Some(names)) => {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            env.find_first(&names)
                .ok_or_else(|| DetectError::NoCrossCompiler { target: target.clone() })?
        }
        _ => env.find_first(&CXX_NAMES).ok_or(DetectError::NoCompiler)?,
    };
    Ok(Driver::new(found))
}

/// `required` is the C++ standard of the graph, if it has one.
pub fn detect(env: &Env, required: Option<CxxStd>) -> Result<Toolchain, DetectError> {
    let cxx = compiler(env)?;
    let id = identify(&cxx)?;
    let target = target_of(env, &cxx, env.cxx.is_some().then_some("CXX"))?;
    let cxx_std = match required {
        None => None,
        Some(required) => Some(cxx_flag(&cxx, &id, required.into())?),
    };

    // With a launcher such as `ccache g++`, the driver is the first argument.
    let launched = cxx.args.first().filter(|first| {
        companions(&cxx.program).is_none()
            && !first.starts_with('-')
            && companions(Path::new(first)).is_some()
    });
    let driver = launched.map_or(cxx.program.as_path(), Path::new);
    let (cc_name, ar_name) =
        companions(driver).unwrap_or_else(|| ("cc".to_owned(), "ar".to_owned()));
    let cc = match env.chosen_driver("CC", env.cc.as_ref())? {
        Some(cc) => cc,
        None if launched.is_some() => {
            let mut args = cxx.args.clone();
            args[0] = driver.with_file_name(&cc_name).to_string_lossy().into_owned();
            Driver { program: cxx.program.clone(), args }
        }
        None => {
            // A cross compiler's C compiler is never the native one.
            let others = env.cross_names(&CROSS_CC_NAMES);
            let others = match &others {
                Some(names) => names.iter().map(String::as_str).collect(),
                None => CC_NAMES.to_vec(),
            };
            Driver::new(
                sibling_or_on_path(env, &cxx.program, &cc_name)
                    .or_else(|| env.find_first(&others))
                    .unwrap_or_else(|| PathBuf::from(cc_name)),
            )
        }
    };
    // A launched driver may be named without its directory.
    let driver_path = match launched {
        Some(_) if driver.components().count() == 1 => {
            env.find(driver.as_os_str()).unwrap_or_else(|| driver.to_owned())
        }
        _ => driver.to_owned(),
    };
    let sibling = |name: &String| Some(driver_path.with_file_name(name)).filter(|p| p.is_file());
    let ar = match env.chosen("AR", env.ar.as_ref())? {
        Some(ar) => ar,
        None => own_archivers(&driver_path, id.vendor)
            .iter()
            .find_map(sibling)
            .or_else(|| sibling_or_on_path(env, &driver_path, &ar_name))
            .or_else(|| env.find(OsStr::new("ar")))
            .unwrap_or_else(|| PathBuf::from("ar")),
    };
    Ok(Toolchain {
        cxx,
        cc,
        ar,
        id,
        target,
        cxx_std,
        cxx_std_gnu: None,
        c_stds: Default::default(),
    })
}

/// What the compiler builds for, which must be the target of `--target` if there is one.
fn target_of(
    env: &Env,
    driver: &Driver,
    chosen_by: Option<&'static str>,
) -> Result<Triple, DetectError> {
    let target = Triple::new(run(driver, &gnu::TARGET_ARGS, "")?.stdout.trim().to_owned());
    let Some(wanted) = env.target.as_ref() else { return Ok(target) };
    match wanted.mismatch(&target) {
        Some(mismatch) => Err(DetectError::WrongTarget {
            compiler: driver.clone(),
            reported: target,
            target: wanted.clone(),
            mismatch,
            chosen_by,
        }),
        None => Ok(target),
    }
}

/// The toolchain of a build that compiles no C++, for a machine without a
/// C++ compiler: the C compiler, found as [`detect`] would find the C++
/// compiler, stands in for it. `missing_cxx` is the error that says no C++
/// compiler was found; it is returned if no C compiler is found either.
pub fn detect_c_only(env: &Env, missing_cxx: DetectError) -> Result<Toolchain, DetectError> {
    let cc = match env.chosen_driver("CC", env.cc.as_ref())? {
        Some(cc) => cc,
        None => {
            let cross = env.cross_names(&CROSS_CC_NAMES);
            let names = match &cross {
                Some(names) => names.iter().map(String::as_str).collect(),
                None => CC_NAMES.to_vec(),
            };
            Driver::new(env.find_first(&names).ok_or(missing_cxx)?)
        }
    };
    let id = identify_c(&cc)?;
    let target = target_of(env, &cc, env.cc.is_some().then_some("CC"))?;
    let ar = match env.chosen("AR", env.ar.as_ref())? {
        Some(ar) => ar,
        None => {
            let name = cc.program.file_name().unwrap_or_default().to_string_lossy();
            let prefix = ["clang", "gcc", "cc"]
                .into_iter()
                .find_map(|driver| Some(&name[..name.rfind(driver)?]))
                .unwrap_or_default();
            let mut names = vec![format!("{prefix}ar")];
            if id.vendor == Vendor::Clang {
                names.insert(0, format!("{prefix}llvm-ar"));
            }
            names
                .iter()
                .find_map(|name| sibling_or_on_path(env, &cc.program, name))
                .or_else(|| env.find(OsStr::new("ar")))
                .unwrap_or_else(|| PathBuf::from("ar"))
        }
    };
    Ok(Toolchain {
        cxx: Driver::new(PathBuf::from(CXX_NAMES[0])),
        cc,
        ar,
        id,
        target,
        cxx_std: None,
        cxx_std_gnu: None,
        c_stds: Default::default(),
    })
}

/// The flag for `required`, or the error that names the newest standard in its dialect.
fn cxx_flag(cxx: &Driver, id: &CompilerId, required: CxxStandard) -> Result<StdFlag, DetectError> {
    let family = compiler::family_of(id.vendor);
    if let Some((flag, complete)) = accepted_flag(cxx, family, required)? {
        return Ok(StdFlag { flag, complete });
    }
    let older = CxxStd::ALL.iter().rev().copied().filter(|standard| *standard < required.level);
    let newest = newest_among(cxx, family, older.map(|level| CxxStandard { level, ..required }))?;
    Err(DetectError::UnsupportedStandard {
        compiler: id.clone(),
        program: cxx.program.clone(),
        required,
        newest,
    })
}

/// Adds the flag for the graph's C++ standard in the GNU dialect, for the
/// packages that ask for it.
pub fn add_cxx_gnu(toolchain: &mut Toolchain, level: CxxStd) -> Result<(), DetectError> {
    let gnu = CxxStandard { level, gnu: true };
    toolchain.cxx_std_gnu = Some(cxx_flag(&toolchain.cxx, &toolchain.id, gnu)?);
    Ok(())
}

/// Asks the C compiler for each C standard that a package names, the
/// package given with it, and adds the flags to the toolchain. Each
/// standard costs a run or two of the compiler, and only the first time.
pub fn add_c_standards<'p>(
    toolchain: &mut Toolchain,
    needed: impl IntoIterator<Item = (CStd, &'p str)>,
) -> Result<(), DetectError> {
    for (standard, package) in needed {
        if toolchain.c_stds.contains_key(&standard) {
            continue;
        }
        let family = toolchain.family();
        let Some(flag) = accepted_c_flag(&toolchain.cc, family, standard)? else {
            let cc = &toolchain.cc;
            let older = CYear::ALL.into_iter().rev().filter(|year| *year < standard.year);
            let mut newest = None;
            for year in older {
                let candidate = CStd { year, ..standard };
                if let Some(flag) = accepted_c_flag(cc, family, candidate)? {
                    newest = Some((candidate, flag.complete));
                    break;
                }
            }
            return Err(DetectError::UnsupportedCStandard {
                compiler: identify_c(cc)?,
                program: cc.program.clone(),
                required: standard,
                package: package.to_owned(),
                newest,
            });
        };
        toolchain.c_stds.insert(standard, flag);
    }
    Ok(())
}

/// Every edition of C the C compiler accepts, oldest first.
pub fn supported_c_standards(
    cc: &Driver,
    family: &dyn CompilerFamily,
) -> Result<Vec<(CYear, bool)>, DetectError> {
    let mut supported = Vec::new();
    for year in CYear::ALL {
        if let Some(flag) = accepted_c_flag(cc, family, CStd::strict(year))? {
            supported.push((year, flag.complete));
        }
    }
    Ok(supported)
}

pub fn identify_c(cc: &Driver) -> Result<CompilerId, DetectError> {
    identify_as(cc, Language::C, "C")
}

fn accepted_c_flag(
    cc: &Driver,
    family: &dyn CompilerFamily,
    standard: CStd,
) -> Result<Option<StdFlag>, DetectError> {
    Ok(accepted(cc, family, Standard::C(standard))?
        .map(|(flag, complete)| StdFlag { flag, complete }))
}

/// The newest standard the compiler knows under its final name, for choosing
/// a new project's default.
pub fn newest_complete_standard(cxx: &Driver) -> Result<Option<CxxStd>, DetectError> {
    let family = compiler::family_of(identify(cxx)?.vendor);
    for standard in CxxStd::ALL.into_iter().rev() {
        if accepted_flag(cxx, family, standard.into())?.is_some_and(|(_, complete)| complete) {
            return Ok(Some(standard));
        }
    }
    Ok(None)
}

/// Every standard the compiler accepts, oldest first.
pub fn supported_standards(
    cxx: &Driver,
    family: &dyn CompilerFamily,
) -> Result<Vec<Support>, DetectError> {
    let mut supported = Vec::new();
    for standard in CxxStd::ALL {
        if let Some((_, complete)) = accepted_flag(cxx, family, standard.into())? {
            supported.push(Support { standard, complete });
        }
    }
    Ok(supported)
}

fn newest_among(
    cxx: &Driver,
    family: &dyn CompilerFamily,
    standards: impl Iterator<Item = CxxStandard>,
) -> Result<Option<Support>, DetectError> {
    for standard in standards {
        if let Some((_, complete)) = accepted_flag(cxx, family, standard)? {
            return Ok(Some(Support { standard: standard.level, complete }));
        }
    }
    Ok(None)
}

fn identify(cxx: &Driver) -> Result<CompilerId, DetectError> {
    identify_as(cxx, Language::Cxx, "C++")
}

/// Identifies a GCC-like driver, the only kind fracht knows to find.
fn identify_as(
    cxx: &Driver,
    language: Language,
    language_name: &'static str,
) -> Result<CompilerId, DetectError> {
    let probe = run(cxx, &gnu::preprocess_args(language), toolchain::PROBE)?;
    let id = probe.success.then(|| toolchain::identify(&probe.stdout)).flatten();
    id.ok_or_else(|| DetectError::NotACompiler {
        program: cxx.program.clone(),
        language: language_name,
        output: probe.stderr,
    })
}

fn accepted_flag(
    cxx: &Driver,
    family: &dyn CompilerFamily,
    standard: CxxStandard,
) -> Result<Option<(String, bool)>, DetectError> {
    accepted(cxx, family, Standard::Cxx(standard))
}

/// The first flag of `standard` the compiler accepts, and whether it is
/// the final name, which means its support is complete.
fn accepted(
    driver: &Driver,
    family: &dyn CompilerFamily,
    standard: Standard,
) -> Result<Option<(String, bool)>, DetectError> {
    let language = match standard {
        Standard::C(_) => Language::C,
        Standard::Cxx(_) => Language::Cxx,
    };
    for (position, flag) in family.standard_flags(standard).into_iter().enumerate() {
        if run(driver, &gnu::probe_args(&flag, language), "")?.success {
            return Ok(Some((flag, position == 0)));
        }
    }
    Ok(None)
}

struct Output {
    success: bool,
    stdout: String,
    stderr: String,
}

fn run(driver: &Driver, args: &[impl AsRef<OsStr>], stdin: &str) -> Result<Output, DetectError> {
    let spawn_error = |source| DetectError::Spawn { program: driver.program.clone(), source };
    // As the build steps run it, so that what is found holds for them.
    let mut child = Command::new(&driver.program)
        .env_clear()
        .envs(environment::for_build_steps(std::env::vars_os()))
        .args(&driver.args)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(spawn_error)?;
    if let Some(mut pipe) = child.stdin.take() {
        // A compiler that rejects its arguments exits without reading; that is an answer, not an error.
        let _ = pipe.write_all(stdin.as_bytes());
    }
    let output = child.wait_with_output().map_err(spawn_error)?;
    Ok(Output {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Names of the C compiler and archiver that belong to a C++ driver, keeping
/// a cross prefix and version suffix: `arm-linux-g++-13` gives
/// `arm-linux-gcc-13` and `arm-linux-ar`. None for a program that is no driver.
fn companions(cxx: &Path) -> Option<(String, String)> {
    let name = cxx.file_name().unwrap_or_default().to_string_lossy();
    DRIVER_PAIRS.into_iter().find_map(|(cxx_driver, cc_driver)| {
        let position = name.rfind(cxx_driver)?;
        let (prefix, suffix) = (&name[..position], &name[position + cxx_driver.len()..]);
        Some((format!("{prefix}{cc_driver}{suffix}"), format!("{prefix}ar")))
    })
}

/// Archivers of the compiler's own toolchain, looked for next to it before
/// `ar`. A `clang++` that is not Apple's may sit next to `llvm-ar` without an
/// `ar`, and another `ar` in PATH may not understand its objects. A cross
/// GCC's `<triple>-ar` comes first, and its `<triple>-gcc-ar` next; a native
/// GCC's `gcc-ar` may hand its plugin to an `ar` that does not take one.
fn own_archivers(driver: &Path, vendor: Vendor) -> Vec<String> {
    let name = driver.file_name().unwrap_or_default().to_string_lossy();
    let parts = DRIVER_PAIRS.into_iter().find_map(|(cxx_driver, _)| {
        let position = name.rfind(cxx_driver)?;
        Some((&name[..position], &name[position + cxx_driver.len()..]))
    });
    let (prefix, suffix) = parts.unwrap_or_default();
    let mut names = match vendor {
        Vendor::Clang => vec![format!("{prefix}llvm-ar{suffix}"), format!("{prefix}llvm-ar")],
        Vendor::Gcc if !prefix.is_empty() => {
            vec![format!("{prefix}ar"), format!("{prefix}gcc-ar{suffix}")]
        }
        Vendor::Gcc | Vendor::AppleClang => Vec::new(),
    };
    names.dedup();
    names
}

/// The tools that `fracht bundle` changes the files of a bundle for the
/// target with, each next to the compiler or else in PATH, as the
/// archiver is; none for a target that needs none.
pub fn bundle_tools(env: &Env, toolchain: &Toolchain) -> Vec<(&'static str, Option<PathBuf>)> {
    if toolchain.target.target().os != Some(Os::Macos) {
        return Vec::new();
    }
    macho::TOOLS
        .into_iter()
        .map(|name| (name, sibling_or_on_path(env, &toolchain.cxx.program, name)))
        .collect()
}

fn sibling_or_on_path(env: &Env, cxx: &Path, name: &str) -> Option<PathBuf> {
    let sibling = cxx.with_file_name(name);
    if sibling.is_file() { Some(sibling) } else { env.find(OsStr::new(name)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companion_tools_keep_prefix_and_suffix() {
        let names = |cxx: &str| companions(Path::new(cxx)).unwrap();
        assert_eq!(names("/usr/bin/g++"), ("gcc".to_owned(), "ar".to_owned()));
        assert_eq!(names("/usr/bin/c++"), ("cc".to_owned(), "ar".to_owned()));
        assert_eq!(names("/opt/llvm/bin/clang++-18"), ("clang-18".to_owned(), "ar".to_owned()));
        assert_eq!(
            names("/x/i686-linux-musl-g++"),
            ("i686-linux-musl-gcc".to_owned(), "i686-linux-musl-ar".to_owned())
        );
    }

    #[test]
    fn archivers_of_the_compilers_own_toolchain() {
        let names = |cxx: &str, vendor| own_archivers(Path::new(cxx), vendor);
        assert!(names("/usr/bin/g++", Vendor::Gcc).is_empty());
        assert!(names("/usr/bin/c++", Vendor::AppleClang).is_empty());
        assert_eq!(names("/opt/llvm/bin/clang++-18", Vendor::Clang), ["llvm-ar-18", "llvm-ar"]);
        assert_eq!(
            names("/x/i686-linux-musl-g++", Vendor::Gcc),
            ["i686-linux-musl-ar", "i686-linux-musl-gcc-ar"]
        );
        assert_eq!(names("/x/wrapper", Vendor::Clang), ["llvm-ar"]);
    }
}
