//! A stand-in for a code generator such as moc, rcc or protoc, under any
//! name. It records each call with the names of the variables of its
//! environment and writes outputs from its arguments:
//!
//! - `-o <path>` writes the file at `path`; the option may come several times.
//! - `--cpp_out=<dir>` writes, as protoc does, `<dir>/<input without its
//!   extension>.pb.cc` and `.pb.h` for each input.
//!
//! The inputs are the other arguments that name a file, relative to the
//! directory it runs in. An output starts with a comment naming the
//! generator and its inputs, followed by the lines of the inputs that start
//! with `// fakegen output: `, without that prefix, so a test can have a
//! generated header declare something or a generated source include
//! something. An input with a line `// fakegen fails: <message>` makes it
//! print the message and fail, and one with `// fakegen shows: <NAME>`
//! adds a line `// NAME=<value>`, or `// NAME=<unset>`, with the value of the
//! variable in the generator's environment. A line `// fakegen prints: <text>`
//! makes it print the text on standard error and succeed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::{Invocation, LOG_FILE, record, write_output};
use crate::bins;

const IDENTITY_FILE: &str = "fakegen.json";
const OUTPUT: &str = "// fakegen output: ";
const FAILS: &str = "// fakegen fails: ";
const PRINTS: &str = "// fakegen prints: ";
const SHOWS: &str = "// fakegen shows: ";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GeneratorIdentity {
    name: String,
}

/// A fake generator that is started as `name`.
pub fn generator(name: &str) -> GeneratorIdentity {
    GeneratorIdentity { name: name.to_owned() }
}

/// A fake generator installed in a sandbox directory.
pub struct Generator {
    dir: PathBuf,
    name: String,
    /// How often it was put in place, so that each copy has another time.
    installs: std::cell::Cell<u64>,
}

impl GeneratorIdentity {
    pub(crate) fn dir_name(&self) -> String {
        format!("gen-{}", self.name)
    }
}

/// Makes the program `name` in `dir` a fake generator.
pub(crate) fn write_identity(dir: &Path, name: &str) {
    let identity_json = serde_json::to_string(&generator(name)).expect("serialize identity");
    fs::write(dir.join(IDENTITY_FILE), identity_json).expect("write identity file");
}

impl Generator {
    /// The fake generator `name` that something else put into `dir`.
    pub(crate) fn at(dir: PathBuf, name: &str) -> Self {
        Self { dir, name: name.to_owned(), installs: 0.into() }
    }

    pub(crate) fn install(dir: PathBuf, identity: &GeneratorIdentity) -> Self {
        fs::create_dir_all(&dir).expect("create generator directory");
        let identity_json = serde_json::to_string(identity).expect("serialize identity");
        fs::write(dir.join(IDENTITY_FILE), identity_json).expect("write identity file");
        let generator = Self { dir, name: identity.name.clone(), installs: 0.into() };
        generator.replace();
        generator
    }

    pub fn program(&self) -> PathBuf {
        self.dir.join(&self.name)
    }

    /// The directory of the program, for `PATH`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Puts a new copy of the program in place, as an update of the tool
    /// would: same size, another modification time.
    pub fn replace(&self) {
        let program = self.program();
        let _ = fs::remove_file(&program);
        // A copy of its own, not a link, whose time can change without changing the built program's.
        let status = Command::new(bins::fakecc()).env(bins::COPY_TO, &program).status();
        assert!(status.is_ok_and(|status| status.success()), "cannot copy the fake generator");
        let installs = self.installs.get() + 1;
        self.installs.set(installs);
        let modified =
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000 + installs * 3600);
        // Opened for reading only: a descriptor open for writing would keep a forked child from running it.
        let file = fs::File::open(&program).expect("open the fake generator");
        file.set_modified(modified).expect("set the time of the fake generator");
    }

    /// Every call so far, oldest first.
    pub fn calls(&self) -> Vec<Invocation> {
        let Ok(log) = fs::read_to_string(self.dir.join(LOG_FILE)) else {
            return Vec::new();
        };
        log.lines().map(|line| serde_json::from_str(line).expect("parse log")).collect()
    }

    pub fn clear_invocations(&self) {
        let _ = fs::remove_file(self.dir.join(LOG_FILE));
    }
}

/// Acts as a generator if this executable is installed as one.
pub(super) fn run(dir: &Path, program: &str, args: &[String]) -> Option<ExitCode> {
    let identity = fs::read_to_string(dir.join(IDENTITY_FILE)).ok()?;
    let _: GeneratorIdentity = serde_json::from_str(&identity).expect("parse identity file");
    let cwd = std::env::current_dir().unwrap_or_default();
    record(dir, &Invocation::new(program.to_owned(), args.to_vec(), cwd));

    let mut outputs = Vec::new();
    let mut proto_out = None;
    let mut inputs = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "-o" {
            outputs.extend(words.next().map(PathBuf::from));
        } else if let Some(dir) = arg.strip_prefix("--cpp_out=") {
            proto_out = Some(PathBuf::from(dir));
        } else if Path::new(arg).is_file() {
            inputs.push(arg.clone());
        }
    }
    let mut lines = Vec::new();
    for input in &inputs {
        let text = fs::read_to_string(input).unwrap_or_default();
        if let Some(message) = text.lines().find_map(|line| line.strip_prefix(FAILS)) {
            eprintln!("{program}: {input}: {message}");
            return Some(ExitCode::FAILURE);
        }
        for message in text.lines().filter_map(|line| line.strip_prefix(PRINTS)) {
            eprintln!("{message}");
        }
        lines.extend(text.lines().filter_map(|line| line.strip_prefix(OUTPUT)).map(str::to_owned));
        for name in text.lines().filter_map(|line| line.strip_prefix(SHOWS)) {
            let value = std::env::var(name).unwrap_or_else(|_| "<unset>".to_owned());
            lines.push(format!("// {name}={value}"));
        }
    }
    if let Some(dir) = proto_out {
        for input in &inputs {
            let stem = Path::new(input).with_extension("");
            for extension in ["pb.cc", "pb.h"] {
                outputs.push(dir.join(format!("{}.{extension}", stem.display())));
            }
        }
    }
    let mut text = format!("// generated by {program} from {}\n", inputs.join(" "));
    for line in lines {
        text.push_str(&line);
        text.push('\n');
    }
    for output in &outputs {
        write_output(output, &text);
    }
    Some(ExitCode::SUCCESS)
}
