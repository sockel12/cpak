//! A stand-in for gcc or clang and their `ar`. It answers the queries fracht
//! uses to identify a compiler, accepts the standards the impersonated
//! version would, records every invocation and writes plausible outputs, so
//! tests can check what fracht asks a compiler to do without having one.
//!
//! A source file is "compiled" by looking at its preprocessor lines only:
//! `#error` fails, `#warning` warns, and quoted includes that resolve end up
//! in the dependency file. A line `// fakecc stderr: <text>` has the
//! compiler print the text, with `$SOURCE` replaced by the source's path, so
//! that a test can give it the words of a real compiler. A line
//! `// fakecc link error: <text>` goes into the object, and linking it fails
//! with the text. A line `// fakecc generator` goes into the object too, and
//! a program linked from it is a fake generator, see [`Generator`], as is
//! every other program in its directory. A "linked" program is a copy of this executable,
//! which prints its name, arguments and directory when run, and fails if its name is
//! in the comma-separated list of [`FAILING_PROGRAMS`] and aborts if it is
//! in [`ABORTING_PROGRAMS`]. A compiler made with [`Identity::foreign`]
//! "links" a program that no system can execute instead. After
//! [`Toolchain::link_elf`], a linked program is an ELF file that needs the
//! shared libraries named on the link line, as a real linker writes it, and
//! cannot run; with `-shared` and `-Wl,-soname,<name>` it is a shared library.
//! After [`Toolchain::link_macho`] it is a Mach-O file in the same way, and
//! a compiler for an Apple target comes with an `install_name_tool` that
//! changes such files and a `codesign` that only records its call.
//!
//! A line `// fakecc meet: <here> <there>` has the compilation create the
//! file `here` and wait until `there` exists, so two compilations that wait
//! for each other succeed only if they run at the same time; after
//! [`MEETING_SECONDS`] it fails. A line `// fakecc alone: <dir>` has it fail
//! if another compilation with such a line for `dir` runs while it does.
//! Both paths are relative to the source's directory, and both come before
//! an `#error` fails the compilation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

use crate::bins;

mod clang_tools;
mod cmake;
mod conan;
mod generator;

pub use clang_tools::{ClangTools, ToolsIdentity, clang_tools};
pub use cmake::{CMake, CMakeIdentity, cmake};
pub use conan::{Conan, ConanIdentity, conan};
pub use generator::{Generator, GeneratorIdentity, generator};

/// The environment variable that names the "linked" programs that fail.
pub const FAILING_PROGRAMS: &str = "FAKECC_FAILING_PROGRAMS";
/// The environment variable that names the "linked" programs that abort, ending by a signal.
pub const ABORTING_PROGRAMS: &str = "FAKECC_ABORTING_PROGRAMS";
/// The environment variable that names the "linked" programs that wait: one
/// writes its process id to `<name>.pid` in its directory and sleeps, so that
/// only a signal ends it, or a minute passes.
pub const WAITING_PROGRAMS: &str = "FAKECC_WAITING_PROGRAMS";
/// The environment variable that names, separated by commas, the variables
/// whose values a "linked" program prints as `fake program sees NAME=value`.
pub const SHOWN_VARIABLES: &str = "FAKECC_SHOWN_VARIABLES";

const IDENTITY_FILE: &str = "fakecc.json";
const LOG_FILE: &str = "invocations.jsonl";
/// Holds the path of the file that every compilation edits. A file and no
/// environment variable, because fracht passes few of those to a compiler.
const EDITED_FILE: &str = "edit-while-compiling";
/// Present while linked programs are ELF files with a dynamic section.
const LINK_ELF_FILE: &str = "link-elf";
/// Present while linked programs are Mach-O files with load commands.
const LINK_MACHO_FILE: &str = "link-macho";
const INSTALL_NAME_TOOL: &str = "install_name_tool";
const CODESIGN: &str = "codesign";
const ARCHIVER: &str = "ar";
const STDERR: &str = "// fakecc stderr:";
const MEET: &str = "// fakecc meet:";
const ALONE: &str = "// fakecc alone:";
/// How long a compilation of `// fakecc meet:` waits for the other one.
pub const MEETING_SECONDS: u64 = 30;
const LINK_ERROR: &str = "// fakecc link error:";
const GENERATOR_MARK: &str = "// fakecc generator";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Vendor {
    Gcc,
    Clang,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identity {
    vendor: Vendor,
    version: String,
    target: String,
    /// Installed as `<prefix>-g++`, `<prefix>-gcc` and `<prefix>-ar`.
    prefix: Option<String>,
    /// Installed as `c++` and `cc` instead of the vendor's names.
    generic: bool,
    foreign: bool,
}

pub fn gcc(version: &str) -> Identity {
    Identity {
        vendor: Vendor::Gcc,
        version: version.to_owned(),
        target: "x86_64-pc-linux-gnu".to_owned(),
        prefix: None,
        generic: false,
        foreign: false,
    }
}

pub fn clang(version: &str) -> Identity {
    Identity {
        vendor: Vendor::Clang,
        version: version.to_owned(),
        target: "x86_64-unknown-linux-gnu".to_owned(),
        prefix: None,
        generic: false,
        foreign: false,
    }
}

impl Identity {
    /// The triple the compiler prints for `-dumpmachine`, such as `x86_64-w64-mingw32`.
    pub fn target(mut self, triple: &str) -> Self {
        triple.clone_into(&mut self.target);
        self
    }

    /// A cross compiler: reports `triple` and is installed with it as prefix,
    /// as `x86_64-linux-musl-g++`.
    pub fn cross(self, triple: &str) -> Self {
        Self { prefix: Some(triple.to_owned()), ..self.target(triple) }
    }

    /// Installed as `c++` and `cc`, or `<prefix>-c++` and `<prefix>-cc`.
    pub fn generic(self) -> Self {
        Self { generic: true, ..self }
    }

    /// The programs it links are ELF files for a processor that does not
    /// exist, which every system refuses to execute.
    pub fn foreign(self) -> Self {
        Self { foreign: true, ..self }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invocation {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The variables of the environment that choose a language: `LANG`, `LANGUAGE` and `LC_*`.
    pub locale: BTreeMap<String, String>,
    /// The names of all variables of the environment.
    #[serde(default)]
    pub env: BTreeSet<String>,
}

impl Invocation {
    pub(crate) fn new(program: String, args: Vec<String>, cwd: PathBuf) -> Self {
        let locale = std::env::vars()
            .filter(|(name, _)| name.starts_with("LC_") || name.starts_with("LANG"))
            .collect();
        let env =
            std::env::vars_os().map(|(name, _)| name.to_string_lossy().into_owned()).collect();
        Self { program, args, cwd, locale, env }
    }

    /// The value following `flag`, e.g. the output path for `-o`.
    pub fn value_of(&self, flag: &str) -> Option<&str> {
        let position = self.args.iter().position(|arg| arg == flag)?;
        self.args.get(position + 1).map(String::as_str)
    }

    pub fn has(&self, arg: &str) -> bool {
        self.args.iter().any(|candidate| candidate == arg)
    }
}

/// A fake compiler installed in a sandbox directory.
pub struct Toolchain {
    dir: PathBuf,
    identity: Identity,
}

impl Toolchain {
    pub(crate) fn install(dir: PathBuf, identity: Identity) -> Self {
        fs::create_dir_all(&dir).expect("create toolchain directory");
        let (cxx, cc) = identity.driver_names();
        // The program finds its identity file next to the path it is started by.
        for tool in [cxx, cc, identity.archiver_name()] {
            bins::install_fakecc(&dir.join(tool));
        }
        if identity.target.contains("-apple-") {
            for tool in [INSTALL_NAME_TOOL, CODESIGN] {
                bins::install_fakecc(&dir.join(tool));
            }
        }
        let identity_json = serde_json::to_string(&identity).expect("serialize identity");
        fs::write(dir.join(IDENTITY_FILE), identity_json).expect("write identity file");
        Self { dir, identity }
    }

    pub fn cxx(&self) -> PathBuf {
        self.dir.join(self.identity.driver_names().0)
    }

    pub fn cc(&self) -> PathBuf {
        self.dir.join(self.identity.driver_names().1)
    }

    pub fn ar(&self) -> PathBuf {
        self.dir.join(self.identity.archiver_name())
    }

    /// The directory of the tools, for `PATH`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every call made to these tools so far, oldest first.
    pub fn invocations(&self) -> Vec<Invocation> {
        let Ok(log) = fs::read_to_string(self.dir.join(LOG_FILE)) else {
            return Vec::new();
        };
        log.lines().map(|line| serde_json::from_str(line).expect("parse invocation log")).collect()
    }

    /// The calls that compiled a source file, oldest first.
    pub fn compilations(&self) -> Vec<Invocation> {
        self.invocations().into_iter().filter(|call| call.has("-c")).collect()
    }

    /// The call that compiled the source file whose path ends with `source`.
    #[track_caller]
    pub fn compilation_of(&self, source: &str) -> Invocation {
        let compiles =
            |call: &Invocation| call.value_of("-c").is_some_and(|file| file.ends_with(source));
        let found = self.compilations().into_iter().find(compiles);
        found.unwrap_or_else(|| panic!("{source} was not compiled"))
    }

    /// File names of the sources compiled so far, sorted.
    pub fn compiled_sources(&self) -> Vec<String> {
        let name = |call: Invocation| {
            let source = call.value_of("-c").unwrap_or_default();
            source.rsplit('/').next().unwrap_or_default().to_owned()
        };
        let mut sources: Vec<String> = self.compilations().into_iter().map(name).collect();
        sources.sort();
        sources
    }

    /// The call that linked the program whose path ends with `output`.
    #[track_caller]
    pub fn link_of(&self, output: &str) -> Invocation {
        let links = |call: &Invocation| {
            !call.has("-c") && call.value_of("-o").is_some_and(|path| path.ends_with(output))
        };
        let found = self.invocations().into_iter().find(links);
        found.unwrap_or_else(|| panic!("{output} was not linked"))
    }

    /// From now on every compilation appends a line to `file` after it has
    /// read its source, as an editor saving during the build would.
    pub fn edit_while_compiling(&self, file: &Path) {
        fs::write(self.dir.join(EDITED_FILE), file.to_string_lossy().as_bytes())
            .expect("name the file to edit");
    }

    /// From now on a linked program is an ELF file that needs the shared
    /// libraries of its link line: each `-l<name>` that a `-L` directory has
    /// as `lib<name>.so`, and each shared library named by path, by their
    /// `DT_SONAME`; with the run paths of `-Wl,-rpath,<dir>` as `DT_RUNPATH`.
    pub fn link_elf(&self) {
        fs::write(self.dir.join(LINK_ELF_FILE), "").expect("switch to ELF programs");
    }

    /// From now on a linked program is a Mach-O file for Apple silicon
    /// that loads, besides the C++ library and `libSystem` of macOS, the
    /// shared libraries of its link line by their install names: each
    /// `-l<name>` that a `-L` directory has as `lib<name>.dylib`, and each
    /// `.dylib` named by path, and each `-framework <Name>` that an `-F`
    /// directory has as `<Name>.framework/<Name>`; with the run paths of
    /// `-Wl,-rpath,<dir>`.
    /// With `-shared` and `-Wl,-install_name,<name>` it is a library.
    pub fn link_macho(&self) {
        fs::write(self.dir.join(LINK_MACHO_FILE), "").expect("switch to Mach-O programs");
    }

    /// The calls of `install_name_tool`, by the file each changed.
    pub fn name_changes(&self) -> Vec<Invocation> {
        let calls = self.invocations().into_iter();
        calls.filter(|call| call.program == INSTALL_NAME_TOOL).collect()
    }

    /// Takes `install_name_tool` away, as on a Mac without the command line tools.
    pub fn remove_install_name_tool(&self) {
        let _ = fs::remove_file(self.dir.join(INSTALL_NAME_TOOL));
    }

    pub fn stop_editing(&self) {
        let _ = fs::remove_file(self.dir.join(EDITED_FILE));
    }

    /// Forgets the calls so far, to look only at what a later command does.
    pub fn clear_invocations(&self) {
        let _ = fs::remove_file(self.dir.join(LOG_FILE));
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Reply {
    stdout: String,
    stderr: String,
    failed: bool,
}

impl Reply {
    fn printing(stdout: String) -> Self {
        Self { stdout, ..Self::default() }
    }

    fn failing(stderr: String) -> Self {
        Self { stderr, failed: true, ..Self::default() }
    }
}

impl Identity {
    pub(crate) fn dir_name(&self) -> String {
        let vendor = match self.vendor {
            Vendor::Gcc => "gcc",
            Vendor::Clang => "clang",
        };
        let default = match self.vendor {
            Vendor::Gcc => gcc(&self.version),
            Vendor::Clang => clang(&self.version),
        };
        let mut name = format!("{vendor}-{}", self.version);
        if self.target != default.target {
            name = format!("{name}-{}", self.target);
        }
        if let Some(prefix) = &self.prefix {
            name = format!("{prefix}-{name}");
        }
        if self.generic {
            name.push_str("-generic");
        }
        if self.foreign {
            name.push_str("-foreign");
        }
        name
    }

    fn driver_names(&self) -> (String, String) {
        let (cxx, cc) = match self.vendor {
            _ if self.generic => ("c++", "cc"),
            Vendor::Gcc => ("g++", "gcc"),
            Vendor::Clang => ("clang++", "clang"),
        };
        (self.prefixed(cxx), self.prefixed(cc))
    }

    fn archiver_name(&self) -> String {
        self.prefixed(ARCHIVER)
    }

    fn prefixed(&self, name: &str) -> String {
        match &self.prefix {
            Some(prefix) => format!("{prefix}-{name}"),
            None => name.to_owned(),
        }
    }

    fn version_numbers(&self) -> [u32; 3] {
        let mut parts = self.version.split('.').map(|part| part.parse().unwrap_or(0));
        [0; 3].map(|_| parts.next().unwrap_or(0))
    }

    fn query(&self, program: &str, args: &[String]) -> Option<String> {
        args.iter().find_map(|arg| match arg.as_str() {
            "--version" => Some(self.version_banner(program)),
            "-dumpversion" => Some(format!("{}\n", self.dumped_version())),
            "-dumpfullversion" => Some(format!("{}\n", self.version)),
            "-dumpmachine" => Some(format!("{}\n", self.target)),
            _ => None,
        })
    }

    fn version_banner(&self, program: &str) -> String {
        match self.vendor {
            Vendor::Gcc => format!("{program} (GCC) {}\n", self.version),
            Vendor::Clang => format!("clang version {}\nTarget: {}\n", self.version, self.target),
        }
    }

    /// GCC 7 and newer print only the major version for `-dumpversion`.
    fn dumped_version(&self) -> &str {
        let major = self.version.split('.').next().unwrap_or(&self.version);
        let short =
            self.vendor == Vendor::Gcc && major.parse::<u32>().is_ok_and(|major| major >= 7);
        if short { major } else { &self.version }
    }

    /// The release in which each `-std=` name appeared, as GCC's `c.opt` and
    /// Clang's `LangStandards.def` of each release list them.
    fn accepts_standard(&self, name: &str) -> bool {
        let [major, minor, _] = self.version_numbers();
        // Every C++ name has its GNU twin since the same release.
        let strict = name.strip_prefix("gnu++").map(|year| format!("c++{year}"));
        let name = strict.as_deref().unwrap_or(name);
        let since = match (self.vendor, name) {
            (_, "c89" | "gnu89" | "c99" | "gnu99" | "c9x" | "gnu9x") => (0, 0),
            (Vendor::Gcc, "c90" | "gnu90") => (4, 5),
            (Vendor::Gcc, "c1x" | "gnu1x") => (4, 6),
            (Vendor::Gcc, "c11" | "gnu11") => (4, 7),
            (Vendor::Gcc, "c17" | "gnu17" | "c18" | "gnu18") => (8, 0),
            (Vendor::Gcc, "c2x" | "gnu2x") => (9, 0),
            (Vendor::Gcc, "c23" | "gnu23") => (14, 0),
            (Vendor::Clang, "c90" | "gnu90" | "c1x" | "gnu1x") => (3, 0),
            (Vendor::Clang, "c11" | "gnu11") => (3, 1),
            (Vendor::Clang, "c17" | "gnu17") => (6, 0),
            (Vendor::Clang, "c18" | "gnu18") => (8, 0),
            (Vendor::Clang, "c2x" | "gnu2x") => (9, 0),
            (Vendor::Clang, "c23" | "gnu23") => (18, 0),
            (_, "c++98" | "c++03") => (0, 0),
            (Vendor::Gcc, "c++0x") => (4, 3),
            (Vendor::Gcc, "c++11") => (4, 7),
            (Vendor::Gcc, "c++1y") => (4, 8),
            (Vendor::Gcc, "c++14") => (4, 9),
            (Vendor::Gcc, "c++1z" | "c++17") => (5, 0),
            (Vendor::Gcc, "c++2a") => (8, 0),
            (Vendor::Gcc, "c++20") => (10, 0),
            (Vendor::Gcc, "c++2b" | "c++23") => (11, 0),
            (Vendor::Gcc, "c++2c" | "c++26") => (14, 0),
            (Vendor::Clang, "c++0x" | "c++11") => (3, 0),
            (Vendor::Clang, "c++1y") => (3, 2),
            (Vendor::Clang, "c++14" | "c++1z") => (3, 5),
            (Vendor::Clang, "c++17" | "c++2a") => (5, 0),
            (Vendor::Clang, "c++20") => (10, 0),
            (Vendor::Clang, "c++2b") => (12, 0),
            (Vendor::Clang, "c++23" | "c++2c" | "c++26") => (17, 0),
            _ => return false,
        };
        (major, minor) >= since
    }

    fn rejected_standard(&self, program: &str, args: &[String]) -> Option<Reply> {
        let flag = args
            .iter()
            .find(|arg| arg.strip_prefix("-std=").is_some_and(|name| !self.accepts_standard(name)));
        // GCC only warns about a standard of the other language; Clang refuses it.
        let other_language = || {
            let flag = args.iter().find(|arg| arg.starts_with("-std="))?;
            let cxx_flag = flag.contains("++");
            let c_input = match value_of(args, "-x") {
                Some(language) => language == "c",
                None => args.iter().any(|arg| arg.ends_with(".c")),
            };
            (self.vendor == Vendor::Clang && cxx_flag == c_input).then_some(flag)
        };
        let flag = flag.or_else(other_language)?;
        Some(Reply::failing(match self.vendor {
            Vendor::Gcc => format!("{program}: error: unrecognized command line option '{flag}'\n"),
            Vendor::Clang => format!("error: invalid value '{}' in '{flag}'\n", &flag[5..]),
        }))
    }

    /// Replaces the version macros a real preprocessor would define.
    fn preprocess(&self, input: &str) -> String {
        let [major, minor, patch] = self.version_numbers().map(|number| number.to_string());
        let macros: [(&str, &str); 6] = match self.vendor {
            Vendor::Gcc => [
                ("__GNUC_PATCHLEVEL__", &patch),
                ("__GNUC_MINOR__", &minor),
                ("__GNUC__", &major),
                ("", ""),
                ("", ""),
                ("", ""),
            ],
            // Clang claims to be GCC 4.2.1 for compatibility.
            Vendor::Clang => [
                ("__clang_major__", &major),
                ("__clang_minor__", &minor),
                ("__clang_patchlevel__", &patch),
                ("__GNUC_PATCHLEVEL__", "1"),
                ("__GNUC_MINOR__", "2"),
                ("__GNUC__", "4"),
            ],
        };
        let mut output = input.to_owned();
        for (name, value) in macros.into_iter().filter(|(name, _)| !name.is_empty()) {
            output = output.replace(name, value);
        }
        format!("# 1 \"<stdin>\"\n{output}")
    }

    fn reply(&self, program: &str, args: &[String], stdin: impl FnOnce() -> String) -> Reply {
        if program == self.archiver_name() {
            return archive(args);
        }
        if program == INSTALL_NAME_TOOL {
            return change_names(args);
        }
        if program == CODESIGN {
            return Reply::default();
        }
        if let Some(answer) = self.query(program, args) {
            return Reply::printing(answer);
        }
        if let Some(rejection) = self.rejected_standard(program, args) {
            return rejection;
        }
        if args.iter().any(|arg| arg == "-E") {
            return Reply::printing(self.preprocess(&stdin()));
        }
        match (args.iter().any(|arg| arg == "-c"), value_of(args, "-o")) {
            (true, Some(output)) => compile(args, Path::new(output)),
            (false, Some(output)) if self.foreign => link_foreign(Path::new(output)),
            (false, Some(output)) => link(args, Path::new(output)),
            _ => Reply::default(),
        }
    }
}

fn value_of<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let position = args.iter().position(|arg| arg.starts_with(flag))?;
    match &args[position][flag.len()..] {
        "" => args.get(position + 1).map(String::as_str),
        joined => Some(joined),
    }
}

fn write_output(path: &Path, contents: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create output directory");
    }
    fs::write(path, contents).expect("write output file");
}

fn archive(args: &[String]) -> Reply {
    if let Some(output) = args.get(1) {
        // Like a real archive, it changes when its members do.
        let members: String = args[2..].iter().map(|member| format!("{member}\n")).collect();
        write_output(Path::new(output), format!("fakecc archive\n{members}"));
    }
    Reply::default()
}

fn link(args: &[String], output: &Path) -> Reply {
    let errors: String = args
        .iter()
        .filter(|arg| arg.ends_with(".o"))
        .filter_map(|object| fs::read_to_string(object).ok())
        .flat_map(|text| {
            let lines = text.lines().filter_map(|line| line.strip_prefix(LINK_ERROR));
            lines.map(|line| format!("{}\n", line.trim())).collect::<Vec<_>>()
        })
        .collect();
    if !errors.is_empty() {
        return Reply::failing(errors + "collect2: error: ld returned 1 exit status\n");
    }
    let _ = fs::remove_file(output);
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).expect("create output directory");
    }
    let myself = std::env::current_exe().expect("locate fake compiler");
    if myself.parent().is_some_and(|dir| dir.join(LINK_ELF_FILE).is_file()) {
        write_output(output, linked_elf(args));
        make_executable(output);
        return Reply::default();
    }
    if myself.parent().is_some_and(|dir| dir.join(LINK_MACHO_FILE).is_file()) {
        write_output(output, linked_macho(args));
        make_executable(output);
        return Reply::default();
    }
    bins::link_fakecc(&myself, output);
    let objects = args.iter().filter(|arg| arg.ends_with(".o"));
    let texts = objects.filter_map(|object| fs::read_to_string(object).ok());
    if texts.into_iter().any(|text| text.lines().any(|line| line == GENERATOR_MARK))
        && let (Some(dir), Some(name)) = (output.parent(), output.file_name())
    {
        generator::write_identity(dir, &name.to_string_lossy());
    }
    Reply::default()
}

/// The ELF program a linker would write for `args`; see [`Toolchain::link_elf`].
fn linked_elf(args: &[String]) -> Vec<u8> {
    let dirs: Vec<&str> = args.iter().filter_map(|arg| arg.strip_prefix("-L")).collect();
    let soname = |path: &Path| {
        let bytes = fs::read(path).ok()?;
        fracht_core::elf::read(&bytes).ok()?.soname
    };
    let mut needed: Vec<String> = Vec::new();
    let mut run_paths = Vec::new();
    for arg in args {
        let found = if let Some(name) = arg.strip_prefix("-l") {
            dirs.iter().find_map(|dir| soname(&Path::new(dir).join(format!("lib{name}.so"))))
        } else if let Some(dir) = arg.strip_prefix("-Wl,-rpath,") {
            run_paths.push(dir.to_owned());
            None
        } else if !arg.starts_with('-') && (arg.ends_with(".so") || arg.contains(".so.")) {
            soname(Path::new(arg))
        } else {
            None
        };
        if let Some(name) = found.filter(|name| !needed.contains(name)) {
            needed.push(name);
        }
    }
    if args.iter().any(|arg| arg == "-static") {
        return crate::elf::program(&[], None);
    }
    let needed: Vec<&str> = needed.iter().map(String::as_str).collect();
    let run_path = run_paths.join(":");
    let run_path = (!run_path.is_empty()).then_some(run_path.as_str());
    let soname = args.iter().find_map(|arg| arg.strip_prefix("-Wl,-soname,"));
    match soname {
        Some(soname) if args.iter().any(|arg| arg == "-shared") => {
            crate::elf::shared_library(soname, &needed, run_path)
        }
        _ => crate::elf::program(&needed, run_path),
    }
}

/// The Mach-O file a linker would write for `args`; see [`Toolchain::link_macho`].
fn linked_macho(args: &[String]) -> Vec<u8> {
    let dirs: Vec<&str> = args.iter().filter_map(|arg| arg.strip_prefix("-L")).collect();
    let id = |path: &Path| {
        let bytes = fs::read(path).ok()?;
        let file = fracht_core::macho::read(&bytes).ok()?;
        file.images.into_iter().next()?.id
    };
    let framework_dirs: Vec<&str> = args.iter().filter_map(|arg| arg.strip_prefix("-F")).collect();
    let mut loads: Vec<String> = Vec::new();
    let mut rpaths: Vec<String> = Vec::new();
    for (at, arg) in args.iter().enumerate() {
        let framework = (arg == "-framework").then(|| args.get(at + 1)).flatten();
        let found = if let Some(name) = framework {
            framework_dirs
                .iter()
                .find_map(|dir| id(&Path::new(dir).join(format!("{name}.framework/{name}"))))
        } else if let Some(name) = arg.strip_prefix("-l") {
            dirs.iter().find_map(|dir| id(&Path::new(dir).join(format!("lib{name}.dylib"))))
        } else if let Some(dir) = arg.strip_prefix("-Wl,-rpath,") {
            rpaths.push(dir.to_owned());
            None
        } else if !arg.starts_with('-') && arg.ends_with(".dylib") {
            id(Path::new(arg))
        } else {
            None
        };
        if let Some(name) = found.filter(|name| !loads.contains(name)) {
            loads.push(name);
        }
    }
    loads.extend(["/usr/lib/libc++.1.dylib", "/usr/lib/libSystem.B.dylib"].map(str::to_owned));
    let loads: Vec<&str> = loads.iter().map(String::as_str).collect();
    let rpaths: Vec<&str> = rpaths.iter().map(String::as_str).collect();
    let install_name = args.iter().find_map(|arg| arg.strip_prefix("-Wl,-install_name,"));
    match install_name {
        Some(id) if args.iter().any(|arg| arg == "-shared") => {
            crate::macho::library(id, &loads, &rpaths)
        }
        _ => crate::macho::program(&loads, &rpaths),
    }
}

/// Changes the Mach-O file that ends `args` as `install_name_tool` would.
fn change_names(args: &[String]) -> Reply {
    let Some((file, options)) = args.split_last() else {
        return Reply::failing("error: install_name_tool: no input file specified\n".to_owned());
    };
    let changed = fs::read(file)
        .map_err(|error| format!("can't open file: {file} ({error})"))
        .and_then(|bytes| crate::macho::install_name_tool(&bytes, options));
    match changed {
        Ok(bytes) => {
            write_output(Path::new(file), bytes);
            Reply::default()
        }
        Err(message) => Reply::failing(format!("error: install_name_tool: {message} in: {file}\n")),
    }
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make executable");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// The ELF header of an executable for machine 0xbeef, which is no processor.
fn link_foreign(output: &Path) -> Reply {
    let mut header = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    header.extend(2u16.to_le_bytes());
    header.extend(0xbeefu16.to_le_bytes());
    header.extend(1u32.to_le_bytes());
    header.resize(52, 0);
    header.extend(64u16.to_le_bytes());
    header.resize(64, 0);
    write_output(output, header);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(output, fs::Permissions::from_mode(0o755)).expect("make executable");
    }
    Reply::default()
}

/// The `e_machine` field of an ELF file, which names its processor: 62 for
/// x86_64, 183 for AArch64. `None` for a file that is no ELF file.
pub fn elf_machine(path: &Path) -> Option<u16> {
    let bytes = fs::read(path).ok()?;
    if bytes.get(..4) != Some(b"\x7fELF".as_slice()) {
        return None;
    }
    let field = [*bytes.get(18)?, *bytes.get(19)?];
    // Byte 5 says the byte order: 1 for little endian, 2 for big endian.
    Some(if bytes.get(5) == Some(&2) {
        u16::from_be_bytes(field)
    } else {
        u16::from_le_bytes(field)
    })
}

fn compile(args: &[String], output: &Path) -> Reply {
    let Some(source) = args.iter().position(|arg| arg == "-c").and_then(|at| args.get(at + 1))
    else {
        return Reply::failing("fatal error: no input files\n".to_owned());
    };
    let Ok(text) = fs::read_to_string(source) else {
        return Reply::failing(format!("{source}: fatal error: No such file or directory\n"));
    };

    let mut reply = Reply::default();
    let mut object = String::from("fakecc object\n");
    for (index, line) in text.lines().enumerate() {
        if let Some(printed) = line.trim_start().strip_prefix(STDERR) {
            reply
                .stderr
                .push_str(&format!("{}\n", printed.trim_start().replace("$SOURCE", source)));
        }
        if let Some(error) = line.trim_start().strip_prefix(LINK_ERROR) {
            object.push_str(&format!("{LINK_ERROR} {}\n", error.trim()));
        }
        if line.trim() == GENERATOR_MARK {
            object.push_str(&format!("{GENERATOR_MARK}\n"));
        }
        let directive = line.trim_start().strip_prefix('#').map(str::trim_start);
        let line = index + 1;
        if let Some(message) = directive.and_then(|rest| rest.strip_prefix("error")) {
            reply.stderr.push_str(&format!("{source}:{line}:2: error:{message}\n"));
            reply.failed = true;
        } else if let Some(message) = directive.and_then(|rest| rest.strip_prefix("warning")) {
            reply.stderr.push_str(&format!("{source}:{line}:2: warning:{message}\n"));
        }
    }
    let source_dir = Path::new(source).parent().map(Path::to_owned).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim_start();
        let met = match (line.strip_prefix(MEET), line.strip_prefix(ALONE)) {
            (Some(places), _) => meet(&source_dir, places),
            (_, Some(dir)) => alone(&source_dir.join(dir.trim())),
            _ => Ok(()),
        };
        if let Err(error) = met {
            return Reply::failing(format!("{source}: fakecc: {error}\n"));
        }
    }
    if reply.failed {
        return reply;
    }

    write_output(output, object);
    if let Some(depfile) = value_of(args, "-MF") {
        let mut headers = BTreeSet::new();
        collect_headers(Path::new(source), &search_dirs(args), &mut headers);
        // Escaped as GCC does it, so that a path with a space stays one path.
        let escaped = |path: &str| path.replace(' ', "\\ ").replace('$', "$$");
        let mut rule = format!("{}: {}", output.display(), escaped(source));
        for header in headers {
            rule.push_str(&format!(" \\\n  {}", escaped(&header.to_string_lossy())));
        }
        write_output(Path::new(depfile), rule + "\n");
    }
    let beside =
        std::env::current_exe().ok().and_then(|myself| Some(myself.parent()?.join(EDITED_FILE)));
    if let Some(edited) = beside.and_then(|named| fs::read_to_string(named).ok()) {
        OpenOptions::new()
            .append(true)
            .open(edited)
            .and_then(|mut file| file.write_all(b"// edited while compiling\n"))
            .expect("edit the file named to be edited");
    }
    reply
}

/// Announces this compilation at `here` and waits for the one at `there`.
fn meet(dir: &Path, places: &str) -> Result<(), String> {
    let mut places = places.split_whitespace().map(|place| dir.join(place));
    let (Some(here), Some(there)) = (places.next(), places.next()) else {
        return Err(format!("{MEET} needs two paths"));
    };
    if let Some(parent) = here.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&here, "").map_err(|error| error.to_string())?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(MEETING_SECONDS);
    while !there.exists() {
        if std::time::Instant::now() > until {
            return Err(format!(
                "nothing compiled at the same time: {} did not appear in {MEETING_SECONDS}s",
                there.display()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(())
}

/// Fails if another compilation for `dir` runs during a while of this one.
fn alone(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let mine = dir.join(std::process::id().to_string());
    fs::write(&mine, "").map_err(|error| error.to_string())?;
    let others = || -> Vec<String> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
        let names =
            names.filter(|name| Some(name.as_str()) != mine.file_name().and_then(|n| n.to_str()));
        names.collect()
    };
    let mut seen = others();
    std::thread::sleep(std::time::Duration::from_millis(100));
    seen.extend(others());
    let _ = fs::remove_file(&mine);
    match seen.is_empty() {
        true => Ok(()),
        false => Err(format!("another compilation ran at the same time: {}", seen.join(", "))),
    }
}

fn search_dirs(args: &[String]) -> Vec<PathBuf> {
    let flags = ["-iquote", "-I", "-isystem"];
    args.windows(2)
        .filter(|pair| flags.contains(&pair[0].as_str()))
        .map(|pair| PathBuf::from(&pair[1]))
        .collect()
}

fn collect_headers(file: &Path, search_dirs: &[PathBuf], found: &mut BTreeSet<PathBuf>) {
    let Ok(text) = fs::read_to_string(file) else { return };
    let own_dir = file.parent().map(Path::to_owned).unwrap_or_default();
    for line in text.lines() {
        let Some(target) = line.trim_start().strip_prefix("#include") else { continue };
        let target = target.trim_start();
        let quoted = target.strip_prefix('"').and_then(|t| t.split('"').next());
        let angled = target.strip_prefix('<').and_then(|t| t.split('>').next());
        let Some(name) = quoted.or(angled) else { continue };
        let own_dir = quoted.is_some().then_some(&own_dir);
        let dirs = own_dir.into_iter().chain(search_dirs);
        let Some(header) = dirs.map(|dir| dir.join(name)).find(|path| path.is_file()) else {
            continue;
        };
        if found.insert(header.clone()) {
            collect_headers(&header, search_dirs, found);
        }
    }
}

/// Entry point of the fake compiler executable.
pub fn main() -> ExitCode {
    if let Some(destination) = std::env::var_os(bins::COPY_TO) {
        let copied = std::env::current_exe().and_then(|myself| fs::copy(myself, destination));
        return match copied {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("fakecc: cannot copy itself: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let executable = std::env::current_exe().expect("locate fake compiler");
    let dir = executable.parent().expect("fake compiler has a parent directory");
    let program = executable.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let args: Vec<String> = std::env::args().skip(1).collect();

    let other_tool = clang_tools::run(dir, &program, &args)
        .or_else(|| cmake::run(dir, &program, &args))
        .or_else(|| conan::run(dir, &program, &args))
        .or_else(|| generator::run(dir, &program, &args));
    if let Some(exit_code) = other_tool {
        return exit_code;
    }
    // Without an identity this is a program that the fake compiler "linked".
    let Ok(identity) = fs::read_to_string(dir.join(IDENTITY_FILE)) else {
        println!("fake program {program} {}", args.join(" "));
        let cwd = std::env::current_dir().unwrap_or_default();
        println!("fake program runs in {}", cwd.display());
        #[cfg(unix)]
        println!("fake program was started by {}", std::os::unix::process::parent_id());
        let shown = std::env::var(SHOWN_VARIABLES).unwrap_or_default();
        for name in shown.split(',').filter(|name| !name.is_empty()) {
            let value = std::env::var(name).unwrap_or_else(|_| "<unset>".to_owned());
            println!("fake program sees {name}={value}");
        }
        let listed = |variable| {
            let names = std::env::var(variable).unwrap_or_default();
            names.split(',').any(|name| name == program)
        };
        if listed(WAITING_PROGRAMS) {
            let _ = std::io::stdout().flush();
            let partial = format!("{program}.pid.partial");
            let written = fs::write(&partial, std::process::id().to_string())
                .and_then(|()| fs::rename(&partial, format!("{program}.pid")));
            if written.is_err() {
                return ExitCode::FAILURE;
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        if listed(ABORTING_PROGRAMS) {
            std::process::abort();
        }
        let fails = listed(FAILING_PROGRAMS);
        return if fails { ExitCode::from(3) } else { ExitCode::SUCCESS };
    };
    let identity: Identity = serde_json::from_str(&identity).expect("parse identity file");

    let stdin = || {
        let mut text = String::new();
        let _ = std::io::stdin().read_to_string(&mut text);
        text
    };
    let reply = identity.reply(&program, &args, stdin);
    record(dir, &Invocation::new(program, args, std::env::current_dir().unwrap_or_default()));

    print!("{}", reply.stdout);
    eprint!("{}", reply.stderr);
    if reply.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn record(dir: &Path, invocation: &Invocation) {
    let mut line = serde_json::to_string(invocation).expect("serialize invocation");
    line.push('\n');
    // One append per call keeps lines whole when compilers run in parallel.
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_FILE))
        .and_then(|mut log| log.write_all(line.as_bytes()))
        .expect("record invocation");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command_line: &str) -> Vec<String> {
        command_line.split_whitespace().map(str::to_owned).collect()
    }

    fn reply(identity: &Identity, program: &str, command_line: &str) -> Reply {
        identity.reply(program, &args(command_line), String::new)
    }

    #[test]
    fn gcc_banner_names_the_invoked_driver() {
        assert_eq!(reply(&gcc("4.4.7"), "g++", "--version").stdout, "g++ (GCC) 4.4.7\n");
    }

    #[test]
    fn clang_banner_includes_the_target() {
        let banner = reply(&clang("18.1.0"), "clang++", "--version").stdout;
        assert_eq!(banner, "clang version 18.1.0\nTarget: x86_64-unknown-linux-gnu\n");
    }

    #[test]
    fn target_can_be_chosen() {
        let mingw = gcc("13.2.0").target("x86_64-w64-mingw32");
        assert_eq!(reply(&mingw, "g++", "-dumpmachine").stdout, "x86_64-w64-mingw32\n");
        assert_ne!(mingw.dir_name(), gcc("13.2.0").dir_name());
    }

    #[test]
    fn cross_compiler_is_named_after_its_target() {
        let cross = gcc("13.2.0").cross("aarch64-linux-gnu");
        assert_eq!(
            cross.driver_names(),
            ("aarch64-linux-gnu-g++".to_owned(), "aarch64-linux-gnu-gcc".to_owned())
        );
        assert_eq!(cross.archiver_name(), "aarch64-linux-gnu-ar");
        assert_eq!(
            reply(&cross, "aarch64-linux-gnu-g++", "-dumpmachine").stdout,
            "aarch64-linux-gnu\n"
        );
        let generic = cross.clone().generic();
        assert_eq!(generic.driver_names().0, "aarch64-linux-gnu-c++");
        assert_ne!(generic.dir_name(), cross.dir_name());
    }

    #[test]
    fn dumpversion_is_major_only_from_gcc_7() {
        assert_eq!(reply(&gcc("13.2.0"), "gcc", "-dumpversion").stdout, "13\n");
        assert_eq!(reply(&gcc("4.4.7"), "gcc", "-dumpversion").stdout, "4.4.7\n");
        assert_eq!(reply(&clang("18.1.0"), "clang", "-dumpversion").stdout, "18.1.0\n");
    }

    #[test]
    fn output_path_may_be_joined_to_its_flag() {
        assert_eq!(value_of(&args("-c a.cpp -o build/a.o"), "-o"), Some("build/a.o"));
        assert_eq!(value_of(&args("-c a.cpp -obuild/a.o"), "-o"), Some("build/a.o"));
        assert_eq!(value_of(&args("-c a.cpp"), "-o"), None);
    }

    #[test]
    fn old_gcc_knows_cxx11_only_by_its_draft_name() {
        let old = gcc("4.4.7");
        assert!(old.accepts_standard("c++0x") && !old.accepts_standard("c++11"));
        let rejection = reply(&old, "g++", "-std=c++11 -E -x c++ -");
        assert!(rejection.failed);
        assert_eq!(rejection.stderr, "g++: error: unrecognized command line option '-std=c++11'\n");
        assert!(
            gcc("13.2.0").accepts_standard("c++23") && !gcc("13.2.0").accepts_standard("c++26")
        );
    }

    #[test]
    fn preprocessing_expands_the_version_macros_of_the_vendor() {
        let probe = "a __clang_major__\nb __GNUC__ __GNUC_MINOR__ __GNUC_PATCHLEVEL__\n";
        let as_gcc = gcc("4.4.7").reply("g++", &args("-E -x c++ -"), || probe.to_owned()).stdout;
        assert!(as_gcc.ends_with("a __clang_major__\nb 4 4 7\n"), "{as_gcc}");
        let as_clang = clang("18.1.0").preprocess(probe);
        assert!(as_clang.ends_with("a 18\nb 4 2 1\n"), "{as_clang}");
    }
}
