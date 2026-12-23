//! A stand-in for Conan 1.x or 2.x. `conan install` reads the conanfile's
//! `[requires]` (`name/version` lines) and comment lines that say what else
//! to do, and writes what the generators fracht asks for would write:
//!
//! - `# fails: <message>` makes the install fail with that message.
//! - `# runenv: NAME=value` is a variable a recipe sets for running
//!   (`runenv_info`), written by `VirtualRunEnv`.
//! - `# env: NAME=value` is one set the Conan 1 way (`env_info`), written
//!   by Conan 1's `virtualenv`.
//! - `# buildenv: NAME=value` is one set for building (`buildenv_info`),
//!   written by `VirtualBuildEnv`.
//! - `# import: <path>` is a file that Conan 1 copies into the output
//!   directory for an `[imports]` line of a `conanfile.txt`, such as a plugin
//!   of a package; Conan 2 has no `[imports]` and ignores it.
//! - `# layout: <dir>` puts the generated files into that directory, as a
//!   conanfile's `layout()` does: below the output directory of Conan 2,
//!   below `-of` of Conan 1, and without `-of` into the source tree, the
//!   directory Conan 1 runs in, whatever `-if` says.
//!
//! A package `name` lives in `p/<name>` next to the program, and its
//! `.pc` file links `-l<name>`. A package under `[tool_requires]` is a fake
//! generator, `p/<name>/bin/<name>`, whose directory `VirtualBuildEnv` puts
//! in front of `PATH`. Every sourcing of a generated script is counted.
//! Options of the other major version are refused, as Conan refuses them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

use super::generator::{self, Generator};
use super::{Invocation, LOG_FILE, Reply, record, write_output};
use crate::bins;

const IDENTITY_FILE: &str = "conan.json";
const PROGRAM: &str = "conan";
const PACKAGES_DIR: &str = "p";
/// A line for each time a generated script was sourced.
const SOURCINGS_FILE: &str = "sourcings.log";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConanIdentity {
    version: String,
}

pub fn conan(version: &str) -> ConanIdentity {
    ConanIdentity { version: version.to_owned() }
}

/// A fake Conan installed in a sandbox directory.
pub struct Conan {
    dir: PathBuf,
}

impl Conan {
    pub(crate) fn install(dir: PathBuf, identity: &ConanIdentity) -> Self {
        fs::create_dir_all(&dir).expect("create conan directory");
        bins::install_fakecc(&dir.join(PROGRAM));
        let identity_json = serde_json::to_string(identity).expect("serialize identity");
        fs::write(dir.join(IDENTITY_FILE), identity_json).expect("write identity file");
        Self { dir }
    }

    pub fn program(&self) -> PathBuf {
        self.dir.join(PROGRAM)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the package `name` is installed.
    pub fn package_dir(&self, name: &str) -> PathBuf {
        self.dir.join(PACKAGES_DIR).join(name)
    }

    /// The calls to `conan install`, oldest first.
    pub fn installs(&self) -> Vec<Invocation> {
        let Ok(log) = fs::read_to_string(self.dir.join(LOG_FILE)) else {
            return Vec::new();
        };
        let calls = log.lines().map(|line| serde_json::from_str(line).expect("parse log"));
        calls.filter(|call: &Invocation| call.has("install")).collect()
    }

    /// The fake generator that the package `name` of `[tool_requires]` installs.
    pub fn tool(&self, name: &str) -> Generator {
        Generator::at(self.package_dir(name).join("bin"), name)
    }

    /// How often a shell sourced the scripts Conan generated, each run
    /// script counting once.
    pub fn sourcings(&self) -> usize {
        fs::read_to_string(self.dir.join(SOURCINGS_FILE))
            .map(|log| log.lines().count())
            .unwrap_or(0)
    }

    pub fn clear_sourcings(&self) {
        let _ = fs::remove_file(self.dir.join(SOURCINGS_FILE));
    }

    /// Every call, `--version` included.
    pub fn calls(&self) -> usize {
        fs::read_to_string(self.dir.join(LOG_FILE)).map(|log| log.lines().count()).unwrap_or(0)
    }

    pub fn clear_invocations(&self) {
        let _ = fs::remove_file(self.dir.join(LOG_FILE));
    }
}

impl ConanIdentity {
    pub(crate) fn dir_name(&self) -> String {
        format!("conan-{}", self.version)
    }

    fn major(&self) -> u32 {
        self.version.split('.').next().and_then(|major| major.parse().ok()).unwrap_or(0)
    }

    fn reply(&self, dir: &Path, args: &[String]) -> Reply {
        if args.iter().any(|arg| arg == "--version") {
            return Reply::printing(format!("Conan version {}\n", self.version));
        }
        if args.first().map(String::as_str) != Some("install") {
            return Reply::failing("ERROR: the fake conan knows only `install`\n".to_owned());
        }
        let output_option = if self.major() == 1 { "-if" } else { "-of" };
        if self.major() != 1 && args.iter().any(|arg| arg == "-if") {
            return Reply::failing(
                "conan install: error: unrecognized arguments: -if\nERROR: Exiting with code: 2\n"
                    .to_owned(),
            );
        }
        let value = |flag: &str| {
            let at = args.iter().position(|arg| arg == flag)?;
            args.get(at + 1).cloned()
        };
        let Some(output) = value(output_option) else {
            return Reply::failing(format!("ERROR: the fake conan needs {output_option}\n"));
        };
        let generators: Vec<&str> =
            args.windows(2).filter(|pair| pair[0] == "-g").map(|pair| pair[1].as_str()).collect();
        let conanfile = args.get(1).cloned().unwrap_or_default();
        let Ok(text) = fs::read_to_string(&conanfile) else {
            return Reply::failing(format!("ERROR: Conanfile not found at {conanfile}\n"));
        };
        if let Some(message) = directives(&text, "fails").first() {
            return Reply::failing(format!("ERROR: {message}\n"));
        }
        let mut out = PathBuf::from(output);
        if let Some(layout) = directives(&text, "layout").first() {
            if self.major() == 1 {
                out = value("-of")
                    .map_or_else(|| std::env::current_dir().unwrap_or_default(), PathBuf::from);
            }
            out = out.join(layout);
        }
        self.generate(dir, &text, &out, &generators);
        Reply::printing(format!(
            "conanfile: fake Conan {} installs into {}\nInstall finished successfully\n",
            self.version,
            out.display()
        ))
    }

    fn generate(&self, dir: &Path, conanfile: &str, out: &Path, generators: &[&str]) {
        let requires = requires(conanfile);
        let package_dir = |name: &str| dir.join(PACKAGES_DIR).join(name);
        let pc_generator = if self.major() == 1 { "pkg_config" } else { "PkgConfigDeps" };
        if generators.contains(&pc_generator) {
            for (name, version) in &requires {
                let prefix = package_dir(name);
                write_output(&prefix.join("lib").join(format!("lib{name}.so")), "fake library\n");
                fs::create_dir_all(prefix.join("include")).expect("create include directory");
                let rpath = if self.major() == 1 { " -Wl,-rpath,\"${libdir}\"" } else { "" };
                write_output(
                    &out.join(format!("{name}.pc")),
                    format!(
                        "prefix={}\nlibdir=${{prefix}}/lib\nincludedir=${{prefix}}/include\n\n\
                         Name: {name}\nDescription: Conan package: {name}\nVersion: {version}\n\
                         Libs: -L\"${{libdir}}\" -l{name}{rpath}\nCflags: -I\"${{includedir}}\"\n",
                        prefix.display()
                    ),
                );
            }
        }
        if self.major() == 1 {
            for path in directives(conanfile, "import") {
                write_output(&out.join(path), "fake imported file\n");
            }
        }
        let lib_dirs: Vec<String> = requires
            .iter()
            .map(|(name, _)| package_dir(name).join("lib").display().to_string())
            .collect();
        // Conan 1 appends the old value unguarded and leaves an empty entry.
        let old = |name: &str| {
            if self.major() == 1 { format!(":${name}") } else { format!("${{{name}:+:${name}}}") }
        };
        let counted = format!("echo sourced >> \"{}\"", dir.join(SOURCINGS_FILE).display());
        let mut exports = vec![
            counted.clone(),
            format!("export LD_LIBRARY_PATH=\"{}{}\"", lib_dirs.join(":"), old("LD_LIBRARY_PATH")),
        ];
        for (name, value) in assignments(conanfile, "runenv") {
            exports.push(format!("export {name}=\"{value}\""));
        }
        let exports = format!("{}\n", exports.join("\n"));
        if generators.contains(&"VirtualRunEnv") {
            let script = out.join("conanrunenv-release-x86_64.sh");
            write_output(&script, exports);
            write_output(&out.join("conanrun.sh"), format!(". \"{}\"\n", script.display()));
        }
        if generators.contains(&"VirtualBuildEnv") {
            let tools = section(conanfile, "tool_requires");
            let mut bin_dirs = Vec::new();
            for (name, _) in &tools {
                let bin = package_dir(name).join("bin");
                install_tool(&bin, name);
                bin_dirs.push(bin.display().to_string());
            }
            let mut exports = Vec::new();
            if !bin_dirs.is_empty() {
                exports.push(format!("export PATH=\"{}{}\"", bin_dirs.join(":"), old("PATH")));
            }
            for (name, value) in assignments(conanfile, "buildenv") {
                exports.push(format!("export {name}=\"{value}\""));
            }
            let script = out.join("conanbuildenv-release-x86_64.sh");
            write_output(&script, format!("{}\n", exports.join("\n")));
            write_output(&out.join("conanbuild.sh"), format!(". \"{}\"\n", script.display()));
        }
        if self.major() == 1 && generators.contains(&"virtualenv") {
            let lines: Vec<String> = assignments(conanfile, "env")
                .into_iter()
                .map(|(name, value)| format!("{name}=\"{value}\""))
                .collect();
            write_output(&out.join("environment.sh.env"), format!("{}\n", lines.join("\n")));
        }
    }
}

/// Puts a fake generator named `name` into `bin`, as the package of a tool installs it.
fn install_tool(bin: &Path, name: &str) {
    fs::create_dir_all(bin).expect("create the tool's directory");
    let program = bin.join(name);
    if !program.exists() {
        let own = std::env::current_exe().expect("find the fake conan's own program");
        if fs::hard_link(&own, &program).is_err() {
            fs::copy(&own, &program).expect("copy the fake tool");
        }
    }
    generator::write_identity(bin, name);
}

fn directives(text: &str, key: &str) -> Vec<String> {
    let prefix = format!("# {key}: ");
    text.lines().filter_map(|line| line.strip_prefix(&prefix)).map(str::to_owned).collect()
}

fn assignments(text: &str, key: &str) -> Vec<(String, String)> {
    directives(text, key)
        .into_iter()
        .filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

fn requires(text: &str) -> Vec<(String, String)> {
    section(text, "requires")
}

/// The `name/version` lines of the section `[name]`.
fn section(text: &str, name: &str) -> Vec<(String, String)> {
    let header = format!("[{name}]");
    let mut inside = false;
    let mut found = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == header;
        } else if inside
            && !line.starts_with('#')
            && let Some((name, version)) = line.split_once('/')
        {
            found.push((name.to_owned(), version.to_owned()));
        }
    }
    found
}

/// Acts as Conan if this executable is installed as one.
pub(super) fn run(dir: &Path, program: &str, args: &[String]) -> Option<ExitCode> {
    let identity = fs::read_to_string(dir.join(IDENTITY_FILE)).ok()?;
    let identity: ConanIdentity = serde_json::from_str(&identity).expect("parse identity file");
    let reply = identity.reply(dir, args);
    let cwd = std::env::current_dir().unwrap_or_default();
    record(dir, &Invocation::new(program.to_owned(), args.to_vec(), cwd));
    print!("{}", reply.stdout);
    eprint!("{}", reply.stderr);
    Some(if reply.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}
