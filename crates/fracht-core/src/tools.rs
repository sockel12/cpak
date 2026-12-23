//! The external tools fracht drives besides the compiler: what they are called,
//! how their versions read and which command lines they get.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserialize, Deserializer};

use crate::plan::{BuildPlan, CommandSpec, Step};
use crate::version::{Version, VersionReq};
use crate::{brand, layout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tool {
    /// Also the tool's key in the manifest's `[tools]` table.
    pub program: &'static str,
    /// The environment variable that names the program to use instead of the one on PATH.
    pub variable: Option<&'static str>,
    pub needed_by: Dependent,
}

/// What does not work without a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dependent {
    /// A fracht command, written without the tool's name.
    Command(&'static str),
    Feature(&'static str),
}

impl fmt::Display for Dependent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(command) => write!(f, "`{} {command}` needs it", brand::TOOL_NAME),
            Self::Feature(feature) => write!(f, "{feature} need it"),
        }
    }
}

pub const CLANG_FORMAT: Tool = Tool {
    program: "clang-format",
    variable: Some("CLANG_FORMAT"),
    needed_by: Dependent::Command("fmt"),
};
pub const CLANG_TIDY: Tool = Tool {
    program: "clang-tidy",
    variable: Some("CLANG_TIDY"),
    needed_by: Dependent::Command("tidy"),
};
pub const CLANG_APPLY_REPLACEMENTS: Tool = Tool {
    program: "clang-apply-replacements",
    variable: Some("CLANG_APPLY_REPLACEMENTS"),
    needed_by: Dependent::Command("tidy --fix"),
};
pub const CMAKE: Tool = Tool {
    program: "cmake",
    variable: Some("CMAKE"),
    needed_by: Dependent::Feature("packages built with CMake"),
};
pub const CONAN: Tool = Tool {
    program: crate::conan::PROGRAM,
    variable: Some("CONAN"),
    needed_by: Dependent::Feature("packages with [conan]"),
};
pub const GIT: Tool =
    Tool { program: "git", variable: None, needed_by: Dependent::Feature("git dependencies") };

/// Every tool, in the order `doctor` lists them.
pub const ALL: [Tool; 6] = [CLANG_FORMAT, CLANG_TIDY, CLANG_APPLY_REPLACEMENTS, CMAKE, CONAN, GIT];

const PROGRAMS: [&str; 6] = [
    CLANG_FORMAT.program,
    CLANG_TIDY.program,
    CLANG_APPLY_REPLACEMENTS.program,
    CMAKE.program,
    CONAN.program,
    GIT.program,
];

/// The manifest's `[tools]` table, whose keys must name a tool.
pub fn requirements<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, VersionReq>, D::Error> {
    let table = BTreeMap::<String, VersionReq>::deserialize(deserializer)?;
    match table.keys().find(|key| !PROGRAMS.contains(&key.as_str())) {
        Some(key) => Err(de::Error::unknown_field(key, &PROGRAMS)),
        None => Ok(table),
    }
}

/// Reads the version out of what a tool prints for `--version`. Distributions
/// put their name in front and their package revision behind, so only the
/// numbers after the word "version" count.
pub fn parse_version(banner: &str) -> Option<Version> {
    const MARKER: &str = "version ";
    banner.match_indices(MARKER).find_map(|(at, _)| leading_version(&banner[at + MARKER.len()..]))
}

fn leading_version(text: &str) -> Option<Version> {
    let end = text.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(text.len());
    let mut numbers = text[..end].split('.').map_while(|number| number.parse::<u64>().ok());
    let major = numbers.next()?;
    Some(Version::new(major, numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)))
}

/// Keeps a command line far below what any supported system accepts.
const MAX_BATCH: usize = 50;

/// Splits the work for `jobs` workers, keeping the order.
pub fn batches<T>(items: &[T], jobs: usize) -> std::slice::Chunks<'_, T> {
    let per_job = items.len().div_ceil(jobs.max(1));
    items.chunks(per_job.clamp(1, MAX_BATCH))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatMode {
    Rewrite,
    Check,
}

/// `files` are relative to `cwd`, which keeps the command line short and
/// makes clang-format name them the same way in its diagnostics.
pub fn format_command(
    clang_format: &Path,
    mode: FormatMode,
    files: &[String],
    cwd: &Path,
) -> CommandSpec {
    let mode_args: &[&str] = match mode {
        FormatMode::Rewrite => &["-i"],
        FormatMode::Check => &["--dry-run", "--Werror"],
    };
    let args = mode_args.iter().map(|arg| (*arg).to_owned()).chain(files.iter().cloned());
    CommandSpec { program: clang_format.to_owned(), args: args.collect(), cwd: cwd.to_owned() }
}

/// The files that `clang-format --dry-run` found fault with, taken from its
/// diagnostics: it reports every place, not every file, and its exit code
/// only says that some file of the batch needs formatting.
pub fn files_needing_format(diagnostics: &str) -> BTreeSet<String> {
    const WARNING_FLAG: &str = "[-Wclang-format-violations]";
    diagnostics
        .lines()
        .filter(|line| line.ends_with(WARNING_FLAG))
        .filter_map(|line| {
            let (position, _) =
                line.split_once(": error: ").or_else(|| line.split_once(": warning: "))?;
            // `file:line:column`, split from the right because the file may contain colons.
            let mut parts = position.rsplitn(3, ':');
            let (_column, _line, file) = (parts.next()?, parts.next()?, parts.next()?);
            Some(file.to_owned())
        })
        .collect()
}

/// The source files of the package at `package_root` that the plan compiles,
/// sorted. Sources of dependencies are left out, also of those that live in
/// a directory below the package.
pub fn translation_units(plan: &BuildPlan, package_root: &Path) -> Vec<PathBuf> {
    let units: BTreeSet<&PathBuf> = plan
        .actions
        .iter()
        .filter(|action| action.command.cwd == package_root)
        .filter_map(|action| match &action.step {
            Step::Compile { source } => Some(source),
            _ => None,
        })
        // What `[[generate]]` wrote is no one's to check or fix.
        .filter(|source| !source.starts_with(package_root.join(layout::BUILD_DIR)))
        .collect();
    units.into_iter().cloned().collect()
}

pub struct Tidy<'a> {
    pub clang_tidy: &'a Path,
    /// The directory that holds `compile_commands.json`.
    pub build_dir: &'a Path,
    pub cwd: &'a Path,
    /// The compilation database then holds flags for GCC, and clang-tidy,
    /// being Clang, would report the warning options it does not share.
    pub compiler_is_gcc: bool,
}

impl Tidy<'_> {
    /// With `export_fixes`, clang-tidy writes the changes it suggests to that
    /// file and leaves the sources alone.
    pub fn command(&self, source: &Path, export_fixes: Option<&Path>) -> CommandSpec {
        let mut args = vec!["-p".to_owned(), path_arg(self.build_dir), "--quiet".to_owned()];
        if self.compiler_is_gcc {
            args.push("--extra-arg=-Wno-unknown-warning-option".to_owned());
        }
        if let Some(file) = export_fixes {
            args.push(format!("--export-fixes={}", file.display()));
        }
        args.push(path_arg(source));
        CommandSpec { program: self.clang_tidy.to_owned(), args, cwd: self.cwd.to_owned() }
    }
}

/// The files that a file of fixes that clang-tidy exported names: its main
/// source file and every file that a fix or a note changes.
pub fn files_in_fixes(yaml: &str) -> Vec<String> {
    let mut files: Vec<String> = yaml
        .lines()
        .filter_map(|line| {
            let line = line.trim_start().trim_start_matches("- ");
            let value =
                line.strip_prefix("MainSourceFile:").or_else(|| line.strip_prefix("FilePath:"))?;
            Some(yaml_scalar(value.trim()))
        })
        .filter(|file| !file.is_empty())
        .collect();
    files.sort();
    files.dedup();
    files
}

fn yaml_scalar(text: &str) -> String {
    if let Some(inner) = text.strip_prefix('\'').and_then(|text| text.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    if let Some(inner) = text.strip_prefix('"').and_then(|text| text.strip_suffix('"')) {
        let mut unescaped = String::new();
        let mut characters = inner.chars();
        while let Some(character) = characters.next() {
            match character {
                '\\' => unescaped.extend(characters.next()),
                _ => unescaped.push(character),
            }
        }
        return unescaped;
    }
    text.to_owned()
}

pub fn apply_fixes_command(
    clang_apply_replacements: &Path,
    fixes_dir: &Path,
    cwd: &Path,
) -> CommandSpec {
    CommandSpec {
        program: clang_apply_replacements.to_owned(),
        args: vec![path_arg(fixes_dir)],
        cwd: cwd.to_owned(),
    }
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Why starting `program` failed, with what to do when the file is not executable.
pub fn cannot_run(program: &Path, error: &io::Error) -> String {
    let path = program.display();
    let mut text = format!("cannot run {path}: {error}");
    if error.kind() == io::ErrorKind::PermissionDenied {
        text.push_str(&format!(
            "\n  the file is not executable; run `chmod +x {path}`, and commit the change: \
             git records a file's mode"
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use crate::plan::Action;

    #[test]
    fn fixes_name_the_files_they_change() {
        let yaml = "---\nMainSourceFile:  '/p/src/a.cpp'\nDiagnostics:\n  \
                    - DiagnosticName:  readability-x\n    DiagnosticMessage:\n      \
                    Message: 'it''s'\n      FilePath:        '/p/src/a.cpp'\n      \
                    Replacements:\n        - FilePath:        '/out/it''s.h'\n          \
                    Offset:          1\n        - FilePath: \"/out/q\\\"x.h\"\n        \
                    - FilePath: /plain/b.h\n...\n";
        assert_eq!(
            files_in_fixes(yaml),
            ["/out/it's.h", "/out/q\"x.h", "/p/src/a.cpp", "/plain/b.h"]
        );
        assert!(files_in_fixes("---\n...\n").is_empty());
    }

    #[test]
    fn tools_table_accepts_known_tools_and_lists_them_for_an_unknown_key() {
        let manifest = |tools: &str| {
            Manifest::parse(&format!(
                "[package]\nname = \"a\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n[tools]\n{tools}"
            ))
        };
        let parsed = manifest("clang-format = \"18\"\ngit = \"2\"\n").unwrap();
        assert_eq!(parsed.tools.len(), 2);
        let error = manifest("clang_format = \"18\"\n").unwrap_err().to_string();
        assert!(error.contains("unknown field `clang_format`"), "{error}");
        assert!(
            error.contains("`clang-format`, `clang-tidy`") && error.contains("`git`"),
            "{error}"
        );
        assert!(error.contains("line "), "{error}");
    }

    #[test]
    fn version_is_read_from_banners_of_distributions() {
        let parsed = |banner: &str| parse_version(banner).map(|version| version.to_string());
        assert_eq!(parsed("clang-format version 18.1.8\n").as_deref(), Some("18.1.8"));
        assert_eq!(
            parsed("Ubuntu clang-format version 14.0.0-1ubuntu1\n").as_deref(),
            Some("14.0.0")
        );
        assert_eq!(parsed("Homebrew clang-format version 19.1.0\n").as_deref(), Some("19.1.0"));
        assert_eq!(
            parsed("clang-format version 3.4.2 (tags/RELEASE_34/dot2-final)\n").as_deref(),
            Some("3.4.2")
        );
    }

    #[test]
    fn version_is_read_from_banners_of_other_tools() {
        let parsed = |banner: &str| parse_version(banner).map(|version| version.to_string());
        let clang_tidy = "LLVM (http://llvm.org/):\n  LLVM version 18.1.8\n  Optimized build.\n";
        assert_eq!(parsed(clang_tidy).as_deref(), Some("18.1.8"));
        assert_eq!(parsed("git version 2.42.0.windows.2\n").as_deref(), Some("2.42.0"));
        assert_eq!(parsed("cmake version 3.28\n\nCMake suite maintained by Kitware\n"), {
            Some("3.28.0".to_owned())
        });
    }

    #[test]
    fn text_without_a_version_number_gives_none() {
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("usage: tool [options]\n"), None);
        assert_eq!(parse_version("unknown version string\n"), None);
    }

    #[test]
    fn the_word_version_without_a_number_is_skipped() {
        let banner = "this version is a build of clang-format version 17.0.6\n";
        assert_eq!(parse_version(banner), Some(Version::new(17, 0, 6)));
    }

    #[test]
    fn parsed_version_is_comparable_with_a_requirement() {
        let requirement: crate::version::VersionReq = ">=18, <19".parse().unwrap();
        let ubuntu = parse_version("Ubuntu clang-format version 18.1.3-1ubuntu1").unwrap();
        assert!(requirement.matches(&ubuntu));
        assert!(!requirement.matches(&parse_version("clang-format version 19.1.0").unwrap()));
    }

    #[test]
    fn batches_cover_everything_once_in_order() {
        let items: Vec<usize> = (0..10).collect();
        let sizes = |jobs| batches(&items, jobs).map(<[usize]>::len).collect::<Vec<_>>();
        assert_eq!(sizes(1), [10]);
        assert_eq!(sizes(3), [4, 4, 2]);
        assert_eq!(sizes(4), [3, 3, 3, 1]);
        assert_eq!(sizes(64), [1; 10]);
        assert_eq!(sizes(0), [10], "no jobs count as one");
        assert_eq!(batches(&items, 3).flatten().copied().collect::<Vec<_>>(), items);
        assert_eq!(batches::<usize>(&[], 4).count(), 0);
    }

    #[test]
    fn batch_stays_small_however_few_the_jobs() {
        let items = vec![(); 5 * MAX_BATCH + 1];
        let sizes: Vec<usize> = batches(&items, 2).map(<[()]>::len).collect();
        assert_eq!(sizes, [MAX_BATCH, MAX_BATCH, MAX_BATCH, MAX_BATCH, MAX_BATCH, 1]);
    }

    #[test]
    fn check_mode_leaves_files_alone_and_rewrite_mode_edits_in_place() {
        let files = ["src/a.cpp".to_owned(), "include/a/a.hpp".to_owned()];
        let command =
            |mode| format_command(Path::new("/bin/clang-format"), mode, &files, "/p".as_ref());
        assert_eq!(command(FormatMode::Rewrite).args, ["-i", "src/a.cpp", "include/a/a.hpp"]);
        let check = command(FormatMode::Check);
        assert_eq!(check.args, ["--dry-run", "--Werror", "src/a.cpp", "include/a/a.hpp"]);
        assert_eq!((check.program, check.cwd), ("/bin/clang-format".into(), "/p".into()));
    }

    #[test]
    fn files_are_taken_from_format_diagnostics_once_each() {
        let diagnostics = "\
src/a.cpp:1:11: error: code should be clang-formatted [-Wclang-format-violations]
int main(){return 0;}
          ^
src/a.cpp:1:21: error: code should be clang-formatted [-Wclang-format-violations]
int main(){return 0;}
                    ^
include/odd:name/a.hpp:3:1: warning: code should be clang-formatted [-Wclang-format-violations]
";
        let files: Vec<String> = files_needing_format(diagnostics).into_iter().collect();
        assert_eq!(files, ["include/odd:name/a.hpp", "src/a.cpp"]);
    }

    #[test]
    fn other_format_output_names_no_file() {
        let diagnostics = "\
/p/.clang-format:2:1: error: unknown key 'IndentWidht'
Error reading /p/.clang-format: Invalid argument
";
        assert!(files_needing_format(diagnostics).is_empty());
    }

    fn compile(root: &str, source: &str) -> Action {
        let source = Path::new(root).join(source);
        Action {
            step: Step::Compile { source: source.clone() },
            package: String::new(),
            subject: String::new(),
            command: CommandSpec { program: "g++".into(), args: Vec::new(), cwd: root.into() },
            inputs: vec![source],
            output: PathBuf::new(),
            headers: None,
            fingerprint: PathBuf::new(),
            needs: Vec::new(),
            after: Vec::new(),
        }
    }

    #[test]
    fn translation_units_are_the_root_packages_sources_only() {
        let archive = Action { step: Step::Archive, ..compile("/work/app", "libapp.a") };
        let plan = BuildPlan {
            actions: vec![
                compile("/home/src/googletest", "src/gtest-all.cc"),
                compile("/work/mathlib", "src/mathlib.cpp"),
                compile("/work/app/libs/nested", "src/nested.cpp"),
                compile("/work/app", "tests/app_test.cpp"),
                compile("/work/app", "src/main.cpp"),
                compile("/work/app", "src/app.cpp"),
                archive,
            ],
            ..BuildPlan::default()
        };
        let units = translation_units(&plan, Path::new("/work/app"));
        let expected =
            ["/work/app/src/app.cpp", "/work/app/src/main.cpp", "/work/app/tests/app_test.cpp"];
        assert_eq!(units, expected.map(PathBuf::from));
    }

    #[test]
    fn tidy_reads_the_compilation_database_and_tolerates_gcc_flags() {
        let tidy = |compiler_is_gcc| Tidy {
            clang_tidy: Path::new("/bin/clang-tidy"),
            build_dir: Path::new("/p/build"),
            cwd: Path::new("/p"),
            compiler_is_gcc,
        };
        let for_clang = tidy(false).command(Path::new("/p/src/a.cpp"), None);
        assert_eq!(for_clang.args, ["-p", "/p/build", "--quiet", "/p/src/a.cpp"]);
        assert_eq!((for_clang.program, for_clang.cwd), ("/bin/clang-tidy".into(), "/p".into()));

        let for_gcc = tidy(true).command(Path::new("/p/src/a.cpp"), None);
        assert!(for_gcc.args.contains(&"--extra-arg=-Wno-unknown-warning-option".to_owned()));
    }

    #[test]
    fn fixes_are_exported_instead_of_applied_and_applied_from_their_directory() {
        let tidy = Tidy {
            clang_tidy: Path::new("clang-tidy"),
            build_dir: Path::new("/p/build"),
            cwd: Path::new("/p"),
            compiler_is_gcc: false,
        };
        let command = tidy.command(Path::new("/p/src/a.cpp"), Some(Path::new("/p/build/f/0.yaml")));
        assert!(command.args.contains(&"--export-fixes=/p/build/f/0.yaml".to_owned()));
        assert!(!command.args.iter().any(|arg| arg == "--fix" || arg == "-fix"));
        assert_eq!(command.args.last().map(String::as_str), Some("/p/src/a.cpp"));

        let apply = apply_fixes_command("apply".as_ref(), "/p/build/f".as_ref(), "/p".as_ref());
        assert_eq!(apply.args, ["/p/build/f"]);
    }

    #[test]
    fn dependents_read_as_a_reason() {
        assert_eq!(CLANG_APPLY_REPLACEMENTS.needed_by.to_string(), "`fracht tidy --fix` needs it");
        assert_eq!(GIT.needed_by.to_string(), "git dependencies need it");
    }

    #[test]
    fn a_file_that_is_not_executable_comes_with_advice() {
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(
            cannot_run(Path::new("tools/gen.sh"), &denied),
            "cannot run tools/gen.sh: permission denied\n  \
             the file is not executable; run `chmod +x tools/gen.sh`, and commit the change: \
             git records a file's mode"
        );
        let missing = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(
            cannot_run(Path::new("tools/gen.sh"), &missing),
            "cannot run tools/gen.sh: entity not found"
        );
    }
}
