//! A stand-in for CMake. It does not read the language; a test says what a
//! project does through comment lines in its `CMakeLists.txt`:
//!
//! - `# requires: <name>` makes configuring fail unless a prefix of the
//!   toolchain file's `CMAKE_PREFIX_PATH` holds `lib/cmake/<name>/`.
//! - `# fails: <message>` makes configuring fail with that message.
//! - `# installs: <path>` makes building write that file below the install
//!   prefix: a copy of the file with the same path in the source directory,
//!   if there is one. A copy that is up to date is not written again.
//! - `# links: <path> -> <target>` makes building leave a symbolic link at
//!   `<path>` below the install prefix, pointing to `<target>`, as
//!   `libpng.a -> libpng16.a`. Unix only.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

use super::{Invocation, LOG_FILE, Reply, record, value_of, write_output};
use crate::bins;

const IDENTITY_FILE: &str = "cmake.json";
const PROGRAM: &str = "cmake";
const LISTS_FILE: &str = "CMakeLists.txt";
const CACHE_FILE: &str = "CMakeCache.txt";
const SOURCE_ENTRY: &str = "CMAKE_HOME_DIRECTORY:INTERNAL=";
const PREFIX_ENTRY: &str = "CMAKE_INSTALL_PREFIX:PATH=";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CMakeIdentity {
    version: String,
}

pub fn cmake(version: &str) -> CMakeIdentity {
    CMakeIdentity { version: version.to_owned() }
}

/// A fake CMake installed in a sandbox directory.
pub struct CMake {
    dir: PathBuf,
}

impl CMake {
    pub(crate) fn install(dir: PathBuf, identity: &CMakeIdentity) -> Self {
        fs::create_dir_all(&dir).expect("create cmake directory");
        bins::install_fakecc(&dir.join(PROGRAM));
        let identity_json = serde_json::to_string(identity).expect("serialize identity");
        fs::write(dir.join(IDENTITY_FILE), identity_json).expect("write identity file");
        Self { dir }
    }

    pub fn program(&self) -> PathBuf {
        self.dir.join(PROGRAM)
    }

    fn calls(&self) -> Vec<Invocation> {
        let Ok(log) = fs::read_to_string(self.dir.join(LOG_FILE)) else {
            return Vec::new();
        };
        let calls = log.lines().map(|line| serde_json::from_str(line).expect("parse log"));
        calls.filter(|call: &Invocation| !call.has("--version")).collect()
    }

    /// The calls that configured a project, oldest first.
    pub fn configurations(&self) -> Vec<Invocation> {
        self.calls().into_iter().filter(|call| !call.has("--build")).collect()
    }

    /// The calls that built and installed a project, oldest first.
    pub fn builds(&self) -> Vec<Invocation> {
        self.calls().into_iter().filter(|call| call.has("--build")).collect()
    }

    pub fn clear_invocations(&self) {
        let _ = fs::remove_file(self.dir.join(LOG_FILE));
    }
}

impl CMakeIdentity {
    pub(crate) fn dir_name(&self) -> String {
        format!("cmake-{}", self.version)
    }

    fn reply(&self, args: &[String]) -> Reply {
        if args.iter().any(|arg| arg == "--version") {
            return Reply::printing(format!("cmake version {}\n", self.version));
        }
        match value_of(args, "--build") {
            Some(build_dir) => build(Path::new(build_dir)),
            None => configure(args),
        }
    }
}

/// The values of the comment lines that start with `# <key>: `.
fn directives(lists: &str, key: &str) -> Vec<String> {
    let prefix = format!("# {key}: ");
    lists.lines().filter_map(|line| line.strip_prefix(&prefix)).map(str::to_owned).collect()
}

fn prefix_path(args: &[String]) -> Vec<PathBuf> {
    let toolchain_file = value_of(args, "-DCMAKE_TOOLCHAIN_FILE=").unwrap_or_default();
    let text = fs::read_to_string(toolchain_file).unwrap_or_default();
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("set(CMAKE_PREFIX_PATH \""))
        .and_then(|rest| rest.strip_suffix("\")"));
    value.unwrap_or_default().split(';').map(PathBuf::from).collect()
}

fn configure(args: &[String]) -> Reply {
    let Some(source) = args.iter().find(|arg| !arg.starts_with('-')) else {
        return Reply::failing("CMake Error: No source or binary directory provided\n".to_owned());
    };
    let Ok(lists) = fs::read_to_string(Path::new(source).join(LISTS_FILE)) else {
        return Reply::failing(format!(
            "CMake Error: The source directory \"{source}\" does not appear to contain {LISTS_FILE}.\n"
        ));
    };
    if let Some(message) = directives(&lists, "fails").first() {
        return Reply::failing(format!("CMake Error at {LISTS_FILE}:1 (message):\n  {message}\n"));
    }
    let prefixes = prefix_path(args);
    for package in directives(&lists, "requires") {
        let found = prefixes.iter().any(|prefix| prefix.join("lib/cmake").join(&package).is_dir());
        if !found {
            return Reply::failing(format!(
                "CMake Error at {LISTS_FILE}:1 (find_package):\n  \
                 Could not find a package configuration file provided by \"{package}\"\n"
            ));
        }
    }

    let install_prefix = value_of(args, "-DCMAKE_INSTALL_PREFIX=").unwrap_or("/usr/local");
    let cache = format!("{SOURCE_ENTRY}{source}\n{PREFIX_ENTRY}{install_prefix}\n");
    write_output(Path::new(CACHE_FILE), cache);
    Reply::printing("-- Configuring done\n-- Generating done\n".to_owned())
}

fn build(build_dir: &Path) -> Reply {
    let Ok(cache) = fs::read_to_string(build_dir.join(CACHE_FILE)) else {
        return Reply::failing(format!(
            "Error: could not load cache from {}\n",
            build_dir.display()
        ));
    };
    let entry = |name: &str| {
        let value = cache.lines().find_map(|line| line.strip_prefix(name)).unwrap_or_default();
        PathBuf::from(value)
    };
    let (source, prefix) = (entry(SOURCE_ENTRY), entry(PREFIX_ENTRY));
    let lists = fs::read_to_string(source.join(LISTS_FILE)).unwrap_or_default();

    let mut manifest = String::new();
    for file in directives(&lists, "installs") {
        let contents = fs::read(source.join(&file)).unwrap_or_else(|_| b"fake cmake\n".to_vec());
        let target = prefix.join(&file);
        // As CMake's install, which leaves a file that is up to date untouched.
        if fs::read(&target).ok() != Some(contents.clone()) {
            write_output(&target, contents);
        }
        manifest.push_str(&format!("{}\n", target.display()));
    }
    #[cfg(unix)]
    for line in directives(&lists, "links") {
        let Some((path, target)) = line.split_once(" -> ") else { continue };
        let link = prefix.join(path);
        let _ = fs::remove_file(&link);
        if let Some(parent) = link.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = std::os::unix::fs::symlink(target, &link);
        manifest.push_str(&format!("{}\n", link.display()));
    }
    write_output(&build_dir.join("install_manifest.txt"), manifest);
    Reply::printing("[100%] Built target all\nInstall the project...\n".to_owned())
}

/// Acts as CMake if this executable is installed as one.
pub(super) fn run(dir: &Path, program: &str, args: &[String]) -> Option<ExitCode> {
    let identity = fs::read_to_string(dir.join(IDENTITY_FILE)).ok()?;
    let identity: CMakeIdentity = serde_json::from_str(&identity).expect("parse identity file");
    let reply = identity.reply(args);
    let cwd = std::env::current_dir().unwrap_or_default();
    record(dir, &Invocation::new(program.to_owned(), args.to_vec(), cwd));
    print!("{}", reply.stdout);
    eprint!("{}", reply.stderr);
    Some(if reply.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}
