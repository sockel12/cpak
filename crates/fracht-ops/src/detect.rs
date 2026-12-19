//! Finds the compiler and asks it what it is and which standards it accepts.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fracht_core::cxx_std::CxxStd;
use fracht_core::toolchain::{self, CompilerId, Toolchain, Vendor};

const CXX_NAMES: [&str; 3] = ["c++", "g++", "clang++"];
const CC_NAMES: [&str; 3] = ["cc", "gcc", "clang"];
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
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        Self { cxx: var("CXX"), cc: var("CC"), ar: var("AR"), path: var("PATH") }
    }

    /// A name is searched for in PATH; anything with a directory is taken as it is.
    pub fn find(&self, program: &OsStr) -> Option<PathBuf> {
        let as_path = Path::new(program);
        if as_path.components().count() > 1 {
            return as_path.is_file().then(|| as_path.to_owned());
        }
        std::env::split_paths(self.path.as_ref()?)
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
}

#[derive(Debug, thiserror::Error)]
pub enum DetectError {
    #[error(
        "no C++ compiler found\n  looked for c++, g++ and clang++ in PATH; set CXX to choose one"
    )]
    NoCompiler,
    #[error("{variable} is set to `{value}`, which does not exist")]
    ChosenToolMissing { variable: &'static str, value: String },
    #[error("cannot run {}: {source}", program.display())]
    Spawn { program: PathBuf, source: io::Error },
    #[error("{} does not behave like a C++ compiler\n{output}", program.display())]
    NotACompiler { program: PathBuf, output: String },
    #[error("{}", unsupported(compiler, program, *required, *newest))]
    UnsupportedStandard {
        compiler: CompilerId,
        program: PathBuf,
        required: CxxStd,
        newest: Option<Support>,
    },
}

fn unsupported(
    compiler: &CompilerId,
    program: &Path,
    required: CxxStd,
    newest: Option<Support>,
) -> String {
    let mut text = format!(
        "{compiler} ({}) does not support {required}, which this package requires",
        program.display()
    );
    if let Some(Support { standard, complete }) = newest {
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

pub fn compiler(env: &Env) -> Result<PathBuf, DetectError> {
    match env.chosen("CXX", env.cxx.as_ref())? {
        Some(cxx) => Ok(cxx),
        None => env.find_first(&CXX_NAMES).ok_or(DetectError::NoCompiler),
    }
}

pub fn detect(env: &Env, required: CxxStd) -> Result<Toolchain, DetectError> {
    let cxx = compiler(env)?;
    let id = identify(&cxx)?;
    let Some((std_flag, complete)) = accepted_flag(&cxx, required)? else {
        let newest = newest_standard_below(&cxx, required)?;
        return Err(DetectError::UnsupportedStandard {
            compiler: id,
            program: cxx,
            required,
            newest,
        });
    };

    let Companions { cc: cc_name, ar: ar_name, own_archivers } = companions(&cxx, id.vendor);
    let cc = match env.chosen("CC", env.cc.as_ref())? {
        Some(cc) => cc,
        None => sibling_or_on_path(env, &cxx, &cc_name)
            .or_else(|| env.find_first(&CC_NAMES))
            .unwrap_or_else(|| PathBuf::from(cc_name)),
    };
    let sibling = |name: &String| Some(cxx.with_file_name(name)).filter(|path| path.is_file());
    let ar = match env.chosen("AR", env.ar.as_ref())? {
        Some(ar) => ar,
        None => own_archivers
            .iter()
            .find_map(sibling)
            .or_else(|| sibling_or_on_path(env, &cxx, &ar_name))
            .or_else(|| env.find(OsStr::new("ar")))
            .unwrap_or_else(|| PathBuf::from("ar")),
    };
    let target = run(&cxx, &["-dumpmachine"], "")?.stdout.trim().to_owned();
    Ok(Toolchain { cxx, cc, ar, id, target, std_flag, std_complete: complete })
}

/// The newest standard the compiler knows under its final name, for choosing
/// a new project's default.
pub fn newest_complete_standard(cxx: &Path) -> Result<Option<CxxStd>, DetectError> {
    identify(cxx)?;
    for standard in CxxStd::ALL.into_iter().rev() {
        if accepted_flag(cxx, standard)?.is_some_and(|(_, complete)| complete) {
            return Ok(Some(standard));
        }
    }
    Ok(None)
}

/// Every standard the compiler accepts, oldest first.
pub fn supported_standards(cxx: &Path) -> Result<Vec<Support>, DetectError> {
    let mut supported = Vec::new();
    for standard in CxxStd::ALL {
        if let Some((_, complete)) = accepted_flag(cxx, standard)? {
            supported.push(Support { standard, complete });
        }
    }
    Ok(supported)
}

fn newest_standard_below(cxx: &Path, limit: CxxStd) -> Result<Option<Support>, DetectError> {
    newest_among(cxx, CxxStd::ALL.iter().rev().copied().filter(|standard| *standard < limit))
}

fn newest_among(
    cxx: &Path,
    standards: impl Iterator<Item = CxxStd>,
) -> Result<Option<Support>, DetectError> {
    for standard in standards {
        if let Some((_, complete)) = accepted_flag(cxx, standard)? {
            return Ok(Some(Support { standard, complete }));
        }
    }
    Ok(None)
}

fn identify(cxx: &Path) -> Result<CompilerId, DetectError> {
    let probe = run(cxx, &["-E", "-x", "c++", "-"], toolchain::PROBE)?;
    let id = probe.success.then(|| toolchain::identify(&probe.stdout)).flatten();
    id.ok_or_else(|| DetectError::NotACompiler { program: cxx.to_owned(), output: probe.stderr })
}

fn accepted_flag(cxx: &Path, standard: CxxStd) -> Result<Option<(String, bool)>, DetectError> {
    for (position, name) in standard.flag_names().iter().enumerate() {
        let flag = format!("-std={name}");
        if run(cxx, &[&flag, "-E", "-x", "c++", "-"], "")?.success {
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

fn run(program: &Path, args: &[&str], stdin: &str) -> Result<Output, DetectError> {
    let spawn_error = |source| DetectError::Spawn { program: program.to_owned(), source };
    let mut child = Command::new(program)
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

struct Companions {
    cc: String,
    ar: String,
    /// Archivers of the compiler's own toolchain, looked for next to it before `ar`.
    own_archivers: Vec<String>,
}

/// Names of the C compiler and archiver that belong to a C++ driver, keeping
/// a cross prefix and version suffix: `arm-linux-g++-13` gives
/// `arm-linux-gcc-13` and `arm-linux-ar`. A `clang++` that is not Apple's
/// may sit next to `llvm-ar` without an `ar`, and another `ar` in PATH may
/// not understand its objects. A cross GCC's `<triple>-ar` comes first, and
/// its `<triple>-gcc-ar` next.
fn companions(cxx: &Path, vendor: Vendor) -> Companions {
    let name = cxx.file_name().unwrap_or_default().to_string_lossy();
    for (cxx_driver, cc_driver) in DRIVER_PAIRS {
        if let Some(position) = name.rfind(cxx_driver) {
            let (prefix, suffix) = (&name[..position], &name[position + cxx_driver.len()..]);
            let own_archivers = match vendor {
                Vendor::Clang => {
                    vec![format!("{prefix}llvm-ar{suffix}"), format!("{prefix}llvm-ar")]
                }
                Vendor::Gcc | Vendor::AppleClang => Vec::new(),
            };
            let mut companions = Companions {
                cc: format!("{prefix}{cc_driver}{suffix}"),
                ar: format!("{prefix}ar"),
                own_archivers,
            };
            // A native GCC's `gcc-ar` may hand its plugin to an `ar` that does not take one.
            if vendor == Vendor::Gcc && !prefix.is_empty() {
                companions.own_archivers.push(companions.ar.clone());
                companions.own_archivers.push(format!("{prefix}gcc-ar{suffix}"));
            }
            return companions;
        }
    }
    let own_archivers =
        if vendor == Vendor::Clang { vec!["llvm-ar".to_owned()] } else { Vec::new() };
    Companions { cc: "cc".to_owned(), ar: "ar".to_owned(), own_archivers }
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
        let names = |cxx: &str, vendor| {
            let found = companions(Path::new(cxx), vendor);
            (found.cc, found.ar, found.own_archivers)
        };
        let none: Vec<String> = Vec::new();
        let strings = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        assert_eq!(
            names("/usr/bin/g++", Vendor::Gcc),
            ("gcc".to_owned(), "ar".to_owned(), none.clone())
        );
        assert_eq!(
            names("/usr/bin/c++", Vendor::AppleClang),
            ("cc".to_owned(), "ar".to_owned(), none.clone())
        );
        assert_eq!(
            names("/opt/llvm/bin/clang++-18", Vendor::Clang),
            ("clang-18".to_owned(), "ar".to_owned(), strings(&["llvm-ar-18", "llvm-ar"]))
        );
        assert_eq!(
            names("/x/i686-linux-musl-g++", Vendor::Gcc),
            (
                "i686-linux-musl-gcc".to_owned(),
                "i686-linux-musl-ar".to_owned(),
                strings(&["i686-linux-musl-ar", "i686-linux-musl-gcc-ar"])
            )
        );
        assert_eq!(names("/x/wrapper", Vendor::Clang).2, strings(&["llvm-ar"]));
    }
}
