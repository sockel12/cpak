//! Stand-ins for clang-format, clang-tidy and clang-apply-replacements. They
//! do not parse C++ but react to marker words in the files they are given:
//!
//! - clang-format finds fault with `UNFORMATTED` and rewrites it to `FORMATTED`.
//! - clang-tidy warns about `TIDY_WARNING` and fails for `TIDY_ERROR`. Asked
//!   to export fixes, it writes the file if it found either. It refuses a
//!   source that the compilation database it is pointed to does not list.
//! - clang-apply-replacements turns `TIDY_WARNING` into `TIDY_FIXED` in the
//!   sources named by the exported fixes.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

use super::{Invocation, LOG_FILE, Reply, record, value_of};
use crate::bins;

const IDENTITY_FILE: &str = "clang-tools.json";
const CLANG_FORMAT: &str = "clang-format";
const CLANG_TIDY: &str = "clang-tidy";
const CLANG_APPLY_REPLACEMENTS: &str = "clang-apply-replacements";
const TOOLS: [&str; 3] = [CLANG_FORMAT, CLANG_TIDY, CLANG_APPLY_REPLACEMENTS];

const UNFORMATTED: &str = "UNFORMATTED";
const FORMATTED: &str = "FORMATTED";
const TIDY_WARNING: &str = "TIDY_WARNING";
const TIDY_ERROR: &str = "TIDY_ERROR";
const TIDY_FIXED: &str = "TIDY_FIXED";
const FIXES_KEY: &str = "MainSourceFile: ";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolsIdentity {
    version: String,
}

/// The clang tools of one LLVM release.
pub fn clang_tools(version: &str) -> ToolsIdentity {
    ToolsIdentity { version: version.to_owned() }
}

/// Fake clang tools installed in a sandbox directory.
pub struct ClangTools {
    dir: PathBuf,
}

impl ClangTools {
    pub(crate) fn install(dir: PathBuf, identity: &ToolsIdentity) -> Self {
        fs::create_dir_all(&dir).expect("create tools directory");
        for tool in TOOLS {
            fs::copy(bins::fakecc(), dir.join(tool)).expect("copy fake tool");
        }
        let identity_json = serde_json::to_string(identity).expect("serialize identity");
        fs::write(dir.join(IDENTITY_FILE), identity_json).expect("write identity file");
        Self { dir }
    }

    /// The directory to put on `PATH` to have the tools found by name.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn clang_format(&self) -> PathBuf {
        self.dir.join(CLANG_FORMAT)
    }

    pub fn clang_tidy(&self) -> PathBuf {
        self.dir.join(CLANG_TIDY)
    }

    pub fn clang_apply_replacements(&self) -> PathBuf {
        self.dir.join(CLANG_APPLY_REPLACEMENTS)
    }

    /// Every call made to these tools so far, oldest first.
    pub fn invocations(&self) -> Vec<Invocation> {
        let Ok(log) = fs::read_to_string(self.dir.join(LOG_FILE)) else {
            return Vec::new();
        };
        log.lines().map(|line| serde_json::from_str(line).expect("parse invocation log")).collect()
    }

    /// The calls that did work, oldest first: version queries are left out.
    pub fn runs(&self) -> Vec<Invocation> {
        self.invocations().into_iter().filter(|call| !call.has("--version")).collect()
    }

    /// The file names of the sources clang-tidy was run on, sorted.
    pub fn tidied_sources(&self) -> Vec<String> {
        let name = |call: Invocation| {
            let source = call.args.last().map(String::as_str).unwrap_or_default();
            source.rsplit('/').next().unwrap_or_default().to_owned()
        };
        let tidy = self.runs().into_iter().filter(|call| call.program == CLANG_TIDY);
        let mut sources: Vec<String> = tidy.map(name).collect();
        sources.sort();
        sources
    }
}

impl ToolsIdentity {
    pub(crate) fn dir_name(&self) -> String {
        format!("clang-tools-{}", self.version)
    }

    fn version_banner(&self, program: &str) -> String {
        match program {
            CLANG_FORMAT => format!("clang-format version {}\n", self.version),
            _ => format!(
                "LLVM (http://llvm.org/):\n  LLVM version {}\n  Optimized build.\n",
                self.version
            ),
        }
    }

    fn reply(&self, program: &str, args: &[String]) -> Reply {
        if args.iter().any(|arg| arg == "--version") {
            return Reply::printing(self.version_banner(program));
        }
        match program {
            CLANG_FORMAT => format(args),
            CLANG_TIDY => tidy(args),
            _ => apply_replacements(args),
        }
    }
}

fn files(args: &[String]) -> impl Iterator<Item = &String> {
    args.iter().filter(|arg| !arg.starts_with('-'))
}

/// One line per place of `marker`, the way clang tools report a finding.
fn findings(file: &str, text: &str, marker: &str, message: &str) -> String {
    let mut report = String::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(column) = line.find(marker) {
            report.push_str(&format!("{file}:{}:{}: {message}\n", index + 1, column + 1));
            report.push_str(&format!("{line}\n{}^\n", " ".repeat(column)));
        }
    }
    report
}

fn format(args: &[String]) -> Reply {
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let (dry_run, in_place, werror) = (has("--dry-run"), has("-i"), has("--Werror"));
    let severity = if werror { "error" } else { "warning" };
    let message = format!("{severity}: code should be clang-formatted [-Wclang-format-violations]");

    let mut reply = Reply::default();
    for file in files(args) {
        let Ok(text) = fs::read_to_string(file) else {
            reply.stderr.push_str(&format!("No such file or directory: {file}\n"));
            reply.failed = true;
            continue;
        };
        if dry_run {
            let found = findings(file, &text, UNFORMATTED, &message);
            reply.failed |= werror && !found.is_empty();
            reply.stderr.push_str(&found);
        } else if in_place && text.contains(UNFORMATTED) {
            fs::write(file, text.replace(UNFORMATTED, FORMATTED)).expect("rewrite source file");
        }
    }
    reply
}

fn tidy(args: &[String]) -> Reply {
    let Some(source) = args.last().filter(|arg| !arg.starts_with('-')) else {
        return Reply::failing("Error: no input files specified.\n".to_owned());
    };
    let database = value_of(args, "-p").map(|dir| Path::new(dir).join("compile_commands.json"));
    let listed = database
        .and_then(|path| fs::read_to_string(path).ok())
        .is_some_and(|database| database.contains(&format!("\"{source}\"")));
    if !listed {
        return Reply::failing(format!("error: no compile command for {source}\n"));
    }
    let Ok(text) = fs::read_to_string(source) else {
        return Reply::failing(format!("error: cannot read {source}\n"));
    };

    let warnings = findings(source, &text, TIDY_WARNING, "warning: marker found [fake-warning]");
    let errors = findings(source, &text, TIDY_ERROR, "error: marker found [fake-error]");
    let found_any = !(warnings.is_empty() && errors.is_empty());
    if let (true, Some(fixes)) = (found_any, value_of(args, "--export-fixes=")) {
        fs::write(fixes, format!("---\n{FIXES_KEY}'{source}'\n...\n")).expect("write fixes file");
    }
    Reply { failed: !errors.is_empty(), stdout: warnings + &errors, ..Reply::default() }
}

fn apply_replacements(args: &[String]) -> Reply {
    let Some(dir) = files(args).next() else {
        return Reply::failing("error: no directory with fixes given\n".to_owned());
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Reply::failing(format!("error: cannot read {dir}\n"));
    };
    for entry in entries {
        let path = entry.expect("list fixes directory").path();
        if path.extension().is_none_or(|extension| extension != "yaml") {
            continue;
        }
        let fixes = fs::read_to_string(&path).expect("read fixes file");
        let sources = fixes.lines().filter_map(|line| line.strip_prefix(FIXES_KEY));
        for source in sources.map(|quoted| quoted.trim_matches('\'')) {
            let text = fs::read_to_string(source).expect("read source file");
            fs::write(source, text.replace(TIDY_WARNING, TIDY_FIXED)).expect("fix source file");
        }
    }
    Reply::default()
}

/// Answers as one of the clang tools if the executable was installed as one.
pub(super) fn run(dir: &Path, program: &str, args: &[String]) -> Option<ExitCode> {
    if !TOOLS.contains(&program) {
        return None;
    }
    let identity = fs::read_to_string(dir.join(IDENTITY_FILE)).ok()?;
    let identity: ToolsIdentity = serde_json::from_str(&identity).expect("parse identity file");

    let reply = identity.reply(program, args);
    let cwd = std::env::current_dir().unwrap_or_default();
    record(dir, &Invocation { program: program.to_owned(), args: args.to_vec(), cwd });

    print!("{}", reply.stdout);
    eprint!("{}", reply.stderr);
    Some(if reply.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

#[cfg(test)]
mod tests {
    use fracht_core::tools::{files_needing_format, parse_version};

    use super::*;

    #[test]
    fn banners_carry_the_configured_version_the_way_the_real_tools_print_it() {
        let tools = clang_tools("18.1.8");
        for program in TOOLS {
            let banner = tools.reply(program, &["--version".to_owned()]).stdout;
            assert_eq!(parse_version(&banner).unwrap().to_string(), "18.1.8", "{banner}");
        }
        assert_eq!(tools.version_banner(CLANG_FORMAT), "clang-format version 18.1.8\n");
    }

    #[test]
    fn format_findings_read_like_those_of_clang_format() {
        let message = "error: code should be clang-formatted [-Wclang-format-violations]";
        let found = findings("src/a.cpp", "int a;\nint UNFORMATTED;\n", UNFORMATTED, message);
        assert_eq!(
            found,
            "src/a.cpp:2:5: error: code should be clang-formatted [-Wclang-format-violations]\n\
             int UNFORMATTED;\n    ^\n"
        );
        assert_eq!(files_needing_format(&found).into_iter().collect::<Vec<_>>(), ["src/a.cpp"]);
    }
}
