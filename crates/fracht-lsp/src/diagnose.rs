//! The problems of a file's text: what fracht reports when it reads the
//! file, from the same parser, with the place it belongs to.

use std::ops::Range;
use std::path::Path;

use fracht_core::manifest::{Manifest, ManifestError};
use fracht_core::settings::{self, Credentials, Settings};
use fracht_core::workspace::{self, WorkspaceError, WorkspaceTable};
use fracht_ops::package::PackageError;
use toml::de::DeTable;

use crate::kind::FileKind;
use crate::place::{self, Place};
use crate::text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    pub span: Range<usize>,
    /// False if the problem has no place of its own and was put on the first line.
    pub placed: bool,
}

/// A problem whose place is looked up in whatever text the document has
/// when it is shown, because it was found in the file on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub message: String,
    pub places: Vec<Place>,
}

/// fracht stops at the first mistake in a file, so there is at most one.
pub fn check(kind: FileKind, text: &str) -> Option<Problem> {
    match kind {
        FileKind::Manifest => {
            Manifest::parse(text).err().map(|error| manifest_problem(text, &error))
        }
        FileKind::Settings => Settings::parse(text)
            .err()
            .map(|error| syntax_problem(text, &error, error.message().to_owned())),
        FileKind::Credentials => Credentials::parse(text)
            .err()
            .map(|error| syntax_problem(text, &error, settings::credentials_message(&error))),
    }
}

/// As [`check`], for the file at `path`: a manifest at the top of a
/// workspace may lack `[package]`, and a member's takes from that top.
pub fn check_file(kind: FileKind, text: &str, path: &Path) -> Option<Problem> {
    if kind != FileKind::Manifest {
        return check(kind, text);
    }
    let is_top = matches!(WorkspaceTable::parse(text), Ok(Some(_)));
    if is_top && !workspace::has_package(text) {
        return virtual_top(text);
    }
    check_package_file(text, path).or_else(|| member_replacements(text, path))
}

/// `[patch]` and `[override]` in a member, which only the top may have.
fn member_replacements(text: &str, path: &Path) -> Option<Problem> {
    let table = text.parse::<toml::Table>().ok()?;
    let found = ["patch", "override"].into_iter().find(|key| table.contains_key(*key))?;
    let dir = path.parent()?;
    let standing = fracht_ops::workspace::standing(dir).ok()??;
    if standing.membership != workspace::Membership::Member {
        return None;
    }
    let name = table.get("package")?.get("name")?.as_str()?.to_owned();
    let error = fracht_ops::workspace::WorkspaceError::MemberReplacement {
        table: found,
        member: name,
        top: standing.top.join(fracht_core::brand::MANIFEST_FILE),
    };
    Some(placed(text, error.to_string(), &place::of_member_table(found)))
}

fn check_package_file(text: &str, path: &Path) -> Option<Problem> {
    let kind = FileKind::Manifest;
    if workspace::inherited(text).is_empty() {
        return check(kind, text);
    }
    let full = match fracht_ops::workspace::inherited_text(path.parent()?, text) {
        Ok(full) => full,
        Err(error) => {
            // The editor shows the file and line that the command line names.
            let message = match &error {
                PackageError::Inherit(failure) => failure.source.to_string(),
                other => other.to_string(),
            };
            return Some(placed(text, message, &place::of_package_error(&error)));
        }
    };
    let error = Manifest::parse(&full).err()?;
    match &error {
        // Writing out what a member takes keeps every line where it was.
        ManifestError::Syntax(syntax) => {
            let before = syntax.span().and_then(|span| full.get(..span.start));
            let line = before.map(|before| before.matches('\n').count());
            let span = line.and_then(|line| line_span(text, line));
            Some(finish(text, manifest_message(&error), span))
        }
        _ => Some(manifest_problem(text, &error)),
    }
}

/// The bytes of line `line`, counted from 0, without its line break.
fn line_span(text: &str, line: usize) -> Option<Range<usize>> {
    let start =
        if line == 0 { 0 } else { text.match_indices('\n').nth(line - 1).map(|(at, _)| at + 1)? };
    let end = text[start..].find('\n').map_or(text.len(), |length| start + length);
    Some(start..end)
}

fn virtual_top(text: &str) -> Option<Problem> {
    if let Err(error) = workspace::virtual_root_tables(text) {
        return Some(manifest_problem(text, &ManifestError::Syntax(error)));
    }
    let error = match WorkspaceTable::parse(text).err()? {
        WorkspaceError::Syntax(error) => ManifestError::Syntax(error),
        other => ManifestError::Workspace(other.to_string()),
    };
    Some(manifest_problem(text, &error))
}

/// What the command line prints for the error after the file's path. A
/// syntax error there also quotes the line, which the editor shows itself.
pub fn manifest_message(error: &ManifestError) -> String {
    match error {
        ManifestError::Syntax(error) => error.message().to_owned(),
        error => error.to_string(),
    }
}

pub fn manifest_problem(text: &str, error: &ManifestError) -> Problem {
    let message = manifest_message(error);
    match error {
        ManifestError::Syntax(error) => syntax_problem(text, error, message),
        error => placed(text, message, &place::of_manifest_error(error)),
    }
}

pub fn placed(text: &str, message: String, places: &[Place]) -> Problem {
    let span = DeTable::parse(text).ok().and_then(|root| place::locate(root.get_ref(), places));
    finish(text, message, span)
}

fn syntax_problem(text: &str, error: &toml::de::Error, message: String) -> Problem {
    let span = error.span().filter(|span| !(span.is_empty() && span.start == 0));
    let span = span.map(|span| refine_unknown_key(text, error.message(), span));
    finish(text, message, span)
}

fn refine_unknown_key(text: &str, message: &str, span: Range<usize>) -> Range<usize> {
    let key = message.strip_prefix("unknown field `").and_then(|rest| rest.split('`').next());
    let at_table = text.get(span.clone()).is_some_and(|spanned| spanned.starts_with('['));
    let (Some(key), true) = (key, at_table) else { return span };
    let root = DeTable::parse(text).ok();
    let found = root.and_then(|root| place::unknown_key_in_table(root.get_ref(), &span, key));
    found.unwrap_or(span)
}

fn finish(text: &str, message: String, span: Option<Range<usize>>) -> Problem {
    let span = span.filter(|span| span.end <= text.len());
    match span {
        Some(span) => Problem { message, span: visible(text, span), placed: true },
        None => Problem { message, span: text::first_line(text), placed: false },
    }
}

/// An empty span, as toml gives for a string left open at the end of a
/// line, widened to the character after it, or before it at the end of the
/// line, so that an editor marks something.
fn visible(text: &str, span: Range<usize>) -> Range<usize> {
    let on_line = |c: &char| !matches!(c, '\n' | '\r');
    if !span.is_empty() {
        return span;
    }
    let next = text.get(span.end..).and_then(|rest| rest.chars().next()).filter(on_line);
    if let Some(next) = next {
        return span.start..span.end + next.len_utf8();
    }
    let previous = text.get(..span.start).and_then(|before| before.chars().next_back());
    match previous.filter(on_line) {
        Some(previous) => span.start - previous.len_utf8()..span.end,
        None => span,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fracht_core::language::StandardError;
    use fracht_core::layout::{LayoutError, Origin};
    use fracht_core::manifest::Table;
    use fracht_ops::package::PackageError;

    use super::*;

    const MINIMAL: &str = "[package]\nname = \"hello\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
    const RECIPE: &str = "[source]\nurl = \"https://example.com/a.tar.gz\"\nsha256 = \"\
                          0000000000000000000000000000000000000000000000000000000000000000\"\n";

    /// Each manifest and the text the problem is expected at. The message
    /// is checked against the error the parser returns, as the command line
    /// prints it.
    const MANIFESTS: &[(&str, &str)] = &[
        ("[pakage]\n", "pakage"),
        ("[build]\nflag = [\"x\"]\n", "flag"),
        ("[build]\nsystem = \"cmak\"\n", "\"cmak\""),
        ("[profile.release]\nopt-level = 7\n", "7"),
        ("[dependencies]\nfmt = { path = \"x\", url = \"y\" }\n", "{ path = \"x\", url = \"y\" }"),
        ("[dependencies]\nfmt = { pth = \"x\" }\n", "pth"),
        ("[dependencies]\nfmt = \"^^1\"\n", "\"^^1\""),
        ("[dependencies.fmt]\ngit = \"https://example.com/fmt.git\"\n", "[dependencies.fmt]"),
        ("[target.'cfg(unix)'.build]\ndefine = [\"X\"]\n", "define"),
        ("[target.'cfg(os = \"mac\")'.build]\n", "'cfg(os = \"mac\")'"),
        ("[target.'cfg(unix)'.dependencies]\n", "dependencies"),
        ("[[bin]]\nname = \"tool\"\n", "[[bin]]"),
        ("[[bin]]\nname = \"Tool\"\nsources = [\"a\"]\n", "\"Tool\""),
        ("[exports]\nsystem-libs = [\"m\", \"-ldl\"]\n", "[\"m\", \"-ldl\"]"),
        ("[build]\ndefines = [\"${nme}\"]\n", "[\"${nme}\"]"),
        ("[tools]\nclang-fmt = \"1\"\n", "clang-fmt"),
        ("[package.x]\n", "x"),
        ("x = = 1\n", "="),
        ("[build]\ninclude-dirs = [\"x\"]\n", "include-dirs"),
        ("[build]\nsystem = \"cmake\"\nflags = [\"-O3\"]\n", "flags"),
        ("[target.'cfg(unix)'.exports]\nlibs = [\"z\"]\n", "libs"),
        ("[exports]\npkg-config = [\"z\"]\n", "pkg-config"),
        ("[build]\nsystem = \"cmake\"\n[exports]\npkg-config = [\"z.pc\"]\n", "[\"z.pc\"]"),
        ("[build.cmake]\nminimum = \"3.5\"\n", "minimum"),
        ("[profile.dev]\nflags = [\"-g\", \"\"]\n", "\"\""),
        ("[target.'cfg(unix)'.build.test]\ndefines = [\"\"]\n", "\"\""),
        ("[build]\nsystem = \"cmake\"\nexclude = [\"a.c\"]\n", "exclude"),
        (
            "[build]\nsystem = \"cmake\"\n[target.'cfg(unix)'.build]\nexclude = [\"a.c\"]\n",
            "exclude",
        ),
        ("[build.cmake]\nsource-dir = \"build/cmake\"\n", "source-dir"),
        (
            "[build]\nsystem = \"cmake\"\n[build.cmake]\nsource-dir = \"build/dev/cm\"\n",
            "\"build/dev/cm\"",
        ),
        ("[build]\nsystem = \"cmake\"\n[build.test]\ndefines = [\"T\"]\n", "[build.test]"),
        (
            "[build]\nsources = [\"a.cc\"]\n[target.'cfg(unix)'.build.test]\nflags = [\"-x\"]\n",
            "[target.'cfg(unix)'.build.test]",
        ),
        ("[build]\nsources = [\"a.cc\"]\n[[bin]]\nname = \"t\"\nsources = [\"t.cc\"]\n", "[[bin]]"),
        ("[[bin]]\nname = \"tool\"\nsources = []\n", "[]"),
        (
            "[[test]]\nname = \"t\"\nsources = [\"tests/a.cpp\"]\n[[test]]\nname = \"t\"\nsources = [\"tests/b.cpp\"]\n",
            "\"t\"",
        ),
        ("[[test]]\nname = \"hello\"\nsources = [\"tests/a.cpp\"]\n", "\"hello\""),
        ("[[test]]\nname = \"long\"\nsources = [\"tests/l/**\", \"slow/**\"]\n", "\"slow/**\""),
        ("[target.'cfg(windows)'.build]\nsources = [\"src/w.c\"]\n", "sources"),
        (
            "[features]\ntls = []\n[target.'cfg(feature = \"tsl\")'.build]\n",
            "'cfg(feature = \"tsl\")'",
        ),
        ("[features]\nTLS = []\n", "TLS"),
        ("[dev-dependencies]\nmock = { version = \"1\", optional = true }\n", "optional"),
        ("[dependencies]\nssl = { version = \"3\", optional = true }\n", "optional"),
        ("[dependencies.ssl]\nversion = \"3\"\noptional = true\n", "optional"),
        ("[features]\ntls = [\"dep:ssl\"]\n[dependencies]\nssl = \"3\"\n", "\"dep:ssl\""),
        ("[features]\ntls = [\"zip/x\"]\n", "\"zip/x\""),
        ("[target.'cfg(unix)'.conan]\nprofile = \"p\"\n", "[target.'cfg(unix)'.conan]"),
        (
            "[conan]\nconanfile = \"c\"\n[target.'cfg(unix)'.conan]\nconanfile = \"d\"\n",
            "conanfile",
        ),
        (
            "[[generate]]\nname = \"x\"\ntool = \"t\"\ninputs = []\noutputs = [\"x.h\"]\n\
             [[target.'cfg(unix)'.generate]]\nname = \"x\"\ntool = \"t\"\ninputs = []\noutputs = [\"y.h\"]\n",
            "\"x\"",
        ),
        (
            "[[target.'cfg(unix)'.generate]]\nname = \"x\"\ntool = \"${bin:g}\"\ninputs = []\noutputs = [\"y.h\"]\n",
            "\"${bin:g}\"",
        ),
        ("[target.'cfg(unix)'.run.env]\nA = \"${HOME}\"\n", "\"${HOME}\""),
    ];

    #[test]
    fn manifest_problems_have_the_words_of_the_command_line_at_their_place() {
        for (extra, expected) in MANIFESTS {
            let text = format!("{MINIMAL}{extra}");
            let error = Manifest::parse(&text).unwrap_err();
            let problem = check(FileKind::Manifest, &text).unwrap();
            assert_eq!(problem.message, manifest_message(&error));
            let printed =
                PackageError::Manifest { path: PathBuf::from("/p/Fracht.toml"), source: error };
            assert!(printed.to_string().contains(&problem.message), "{printed}");
            assert!(problem.placed, "{extra}: {problem:?}");
            assert_eq!(&text[problem.span.clone()], *expected, "{extra}: {}", problem.message);
        }
        let sources = format!("{MINIMAL}{RECIPE}[build]\ndefines = [\"A\"]\n");
        let problem = check(FileKind::Manifest, &sources).unwrap();
        assert!(problem.message.starts_with("`defines` under [build] has no effect"));
        assert_eq!(&sources[problem.span], "defines");
        let twice = format!("{MINIMAL}{RECIPE}patches = [\"a.patch\", \"a.patch\"]\n");
        let problem = check(FileKind::Manifest, &twice).unwrap();
        assert!(problem.message.starts_with("`patches` under [source] lists `a.patch` twice"));
        assert!(problem.placed, "{problem:?}");
        assert_eq!(&twice[problem.span], "\"a.patch\"");
    }

    #[test]
    fn a_manifest_without_package_is_reported_on_its_first_line() {
        let problem = check(FileKind::Manifest, "[build]\nflags = []\n").unwrap();
        assert_eq!(problem.message, "missing field `package`");
        assert_eq!((problem.span, problem.placed), (0..7, false));
        let missing = check(FileKind::Manifest, "[package]\nname = \"a\"\n").unwrap();
        assert_eq!((missing.message.as_str(), missing.span), ("missing field `version`", 0..9));
        assert_eq!(check(FileKind::Manifest, MINIMAL), None);
    }

    #[test]
    fn settings_and_credentials_problems_are_placed_and_keep_secrets_out() {
        let settings = "[registries.x]\nindex = \"i\"\nauth = \"digest\"\n";
        let problem = check(FileKind::Settings, settings).unwrap();
        assert_eq!(&settings[problem.span], "\"digest\"");
        assert!(problem.message.starts_with("unknown auth scheme `digest`"));
        let typo = "[http]\nproxi = \"p\"\n";
        assert_eq!(&typo[check(FileKind::Settings, typo).unwrap().span], "proxi");

        for text in [
            "[registries.a]\ntoken = 123456789\n",
            "[registries.a]\ntoken = SECRET3\n",
            "[registries.a]\ntoken = \"SECRET4\n",
            "[registries]\na = \"SECRET5\"\n",
            "[registries.a]\ntoken = [\"SECRET8\"]\n",
            "[registries.a]\ntoken = { value = \"SECRET12\" }\n",
            "registries = \"SECRET14\"\n",
        ] {
            let problem = check(FileKind::Credentials, text).unwrap();
            assert!(
                !problem.message.contains("SECRET") && !problem.message.contains("123456789"),
                "{}",
                problem.message
            );
            assert!(problem.placed, "{text}");
        }
        let typo = "[registries.a]\ntoken = \"SECRET1\"\ntokn = \"SECRET2\"\n";
        let problem = check(FileKind::Credentials, typo).unwrap();
        assert!(problem.message.starts_with("unknown field `tokn`"), "{}", problem.message);
        assert_eq!(&typo[problem.span], "tokn");
    }

    /// Syntax errors, some of which toml places between two characters.
    const SYNTAX_ERRORS: &[(FileKind, &str)] = &[
        (FileKind::Manifest, "[package]\nname = \"a\nversion = \"1.0.0\"\n"),
        (FileKind::Manifest, "[package]\nname = \"a"),
        (FileKind::Manifest, "[package]\nname = 'ä\n"),
        (FileKind::Manifest, "x = = 1\n"),
        (FileKind::Manifest, "[package\n"),
        (FileKind::Manifest, "[package]\nname =\n"),
        (FileKind::Manifest, "[package]\nname = \"a\" b\n"),
        (FileKind::Manifest, "[a]]\n"),
        (FileKind::Manifest, "= 1\n"),
        (FileKind::Manifest, "a = 1\na = 2\n"),
        (FileKind::Manifest, "a = [1,\n"),
        (FileKind::Manifest, "a = { b = 1\n"),
        (FileKind::Settings, "[registries.a\n"),
        (FileKind::Settings, "[http]\nproxy = \"p\n"),
        (FileKind::Credentials, "[registries.a]\ntoken = \"SECRET\n"),
    ];

    #[test]
    fn a_syntax_error_covers_a_character_where_its_line_has_one() {
        for (kind, text) in SYNTAX_ERRORS {
            let problem = check(*kind, text).unwrap();
            let line_start = text[..problem.span.start].rfind('\n').map_or(0, |at| at + 1);
            let line = text[line_start..].lines().next().unwrap_or("");
            assert!(
                !problem.span.is_empty() || line.is_empty(),
                "{text:?}: {problem:?} on {line:?}"
            );
            assert!(text.get(problem.span.clone()).is_some(), "{text:?}: {problem:?}");
        }
        let open = "[package]\nname = \"a\nversion = \"1.0.0\"\n";
        assert_eq!(&open[check(FileKind::Manifest, open).unwrap().span], "a");
    }

    fn located(text: &str, message: &str, places: &[Place]) -> Problem {
        placed(text, message.to_owned(), places)
    }

    /// Every kind of error fracht reports for these files and the checks of
    /// the package's directory, with how many of them have a place of their
    /// own rather than the first line.
    #[test]
    fn most_kinds_of_error_have_a_place_of_their_own() {
        let mut placed = 0;
        let mut kinds = 0;
        let mut count = |problem: &Problem| {
            kinds += 1;
            placed += usize::from(problem.placed);
        };
        for (extra, _) in MANIFESTS {
            count(&check(FileKind::Manifest, &format!("{MINIMAL}{extra}")).unwrap());
        }
        count(&check(FileKind::Manifest, "[build]\n").unwrap());

        let programs = format!(
            "{MINIMAL}[build]\nexclude = [\"src/old/**\"]\n\
             [target.'cfg(unix)'.build]\nexclude = [\"src/w/**\"]\n\
             [[bin]]\nname = \"tool\"\nsources = [\"tools/**\", \"tests/x.cpp\"]\n\
             [[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n"
        );
        let unix: fracht_core::target::Cfg = "cfg(unix)".parse().unwrap();
        let tool = || Origin::Bin { name: "tool".to_owned() };
        let main = || Origin::Main { name: "tool".to_owned(), file: "src/main.cpp".to_owned() };
        let layout = |source| PackageError::Layout { name: "hello".to_owned(), source };
        let cases: Vec<(PackageError, &str)> = vec![
            (
                PackageError::MissingDirectory { name: "hello".to_owned(), dir: "tests" },
                "[package]",
            ),
            (
                PackageError::UnmatchedExclude {
                    table: Table::Build(Some(unix)),
                    name: "hello".to_owned(),
                    pattern: "src/w/**".to_owned(),
                    root: PathBuf::from("/p"),
                },
                "\"src/w/**\"",
            ),
            (
                layout(LayoutError::UnmatchedExclude {
                    table: Table::Build(None),
                    pattern: "src/old/**".to_owned(),
                }),
                "\"src/old/**\"",
            ),
            (
                layout(LayoutError::SameName {
                    name: "tool".to_owned(),
                    first: main(),
                    second: tool(),
                }),
                "\"tool\"",
            ),
            (
                layout(LayoutError::SameOutput {
                    name: "tool".to_owned(),
                    first: main(),
                    second: tool(),
                }),
                "\"tool\"",
            ),
            (
                layout(LayoutError::ClaimedTwice {
                    file: "tools/a.cpp".to_owned(),
                    first: tool(),
                    second: Origin::Test { name: "long".to_owned() },
                }),
                "[\"tests/long/**\"]",
            ),
            (
                layout(LayoutError::UnmatchedProgram {
                    target: tool(),
                    pattern: "tools/**".to_owned(),
                    what: "source files",
                }),
                "\"tools/**\"",
            ),
            (
                layout(LayoutError::ProgramInTests {
                    target: tool(),
                    file: "tests/x.cpp".to_owned(),
                }),
                "\"tests/x.cpp\"",
            ),
            (
                layout(LayoutError::InvalidProgramName {
                    file: "src/bin/A.cpp".to_owned(),
                    name: "A".to_owned(),
                    reason: "it must start with a lowercase letter",
                    kind: "file",
                }),
                "[package]",
            ),
            (
                layout(LayoutError::TwoMains {
                    name: "tool".to_owned(),
                    first: "src/bin/tool.cpp".to_owned(),
                    second: "src/bin/tool/main.cpp".to_owned(),
                }),
                "[package]",
            ),
        ];
        for (error, expected) in cases {
            let problem = located(&programs, &error.to_string(), &place::of_package_error(&error));
            assert_eq!(&programs[problem.span.clone()], expected, "{error}");
            count(&problem);
        }
        let conditional = format!(
            "{MINIMAL}[build]\nsources = [\"a.c\"]\n[target.'cfg(windows)'.build]\nsources = [\"w.c\"]\n"
        );
        let error = PackageError::UnmatchedConditionalSource {
            cfg: "cfg(windows)".to_owned(),
            name: "hello".to_owned(),
            entry: "w.c".to_owned(),
            root: PathBuf::from("/p"),
        };
        let problem = located(&conditional, &error.to_string(), &place::of_package_error(&error));
        assert_eq!(&conditional[problem.span.clone()], "\"w.c\"");
        count(&problem);
        for error in [
            StandardError::MissingC { package: "hello".to_owned(), file: "src/a.c".to_owned() },
            StandardError::MissingCxx { package: "hello".to_owned(), file: "src/a.cpp".to_owned() },
        ] {
            let problem = located(MINIMAL, &error.to_string(), &place::of_standard_error(&error));
            assert_eq!(&MINIMAL[problem.span.clone()], "[package]");
            count(&problem);
        }
        for (kind, text) in [
            (FileKind::Settings, "[registries.x]\nindex = \"i\"\nauth = \"digest\"\n"),
            (FileKind::Settings, "[registries.x]\nauth = \"basic\"\n"),
            (FileKind::Settings, "[http]\ntimeout-seconds = \"10\"\n"),
            (FileKind::Settings, "[mirror]\n"),
            (FileKind::Credentials, "[registries.a]\ntokn = \"x\"\n"),
            (FileKind::Credentials, "[registries.a]\ntoken = 1\n"),
            (FileKind::Credentials, "[registries.a\n"),
        ] {
            count(&check(kind, text).unwrap());
        }
        assert_eq!((placed, kinds), (68, 71), "{placed} of {kinds} kinds of error are placed");
    }
}
