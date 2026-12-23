//! Which program `fracht run` runs and which test programs `fracht test`
//! runs, chosen among what the plans of the selected packages build.

use crate::brand;
use crate::manifest::Manifest;
use crate::name::PackageName;
use crate::plan::Executable;

/// What a program's source is, as advice names it.
pub const PROGRAM_SOURCE: &str = "src/main.cpp or src/bin/<name>.cpp";

/// A selected package with the programs, or the test programs, of its plan.
#[derive(Clone, Copy, Debug)]
pub struct Built<'a> {
    pub package: &'a PackageName,
    pub executables: &'a [Executable],
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChoiceError {
    #[error(
        "package `{package}` has no {what}\n  add {file} to get one; {} needs no change",
        brand::MANIFEST_FILE
    )]
    Missing { package: PackageName, what: &'static str, file: &'static str },
    #[error(
        "package `{package}` has several programs: {names}\n  choose one with `{} run --bin <name>`",
        brand::TOOL_NAME
    )]
    SeveralPrograms { package: PackageName, names: String },
    #[error("package `{package}` has no {what} `{name}`\n  its {what}{plural}: {names}")]
    NoSuch {
        package: PackageName,
        what: &'static str,
        name: String,
        plural: &'static str,
        names: String,
    },
    #[error(
        "no selected member of the workspace has a program `{name}`\n  their programs: {listed}"
    )]
    NoMemberProgram { name: String, listed: String },
    #[error(
        "no selected member of the workspace has a program to run\n  \
         add {} to a member; {} needs no change",
        PROGRAM_SOURCE,
        brand::MANIFEST_FILE
    )]
    NoMemberHasPrograms,
    #[error(
        "the selected members of the workspace have several programs: {listed}\n  \
         choose one with `{tool} run -p <member>` or `{tool} run --bin <name>`",
        tool = brand::TOOL_NAME
    )]
    SeveralMemberPrograms { listed: String },
    #[error("no selected member of the workspace has a test program `{name}`")]
    NoMemberTestProgram { name: String },
    #[error(
        "no selected member of the workspace has tests\n  \
         add a source file to tests/ of a member; {} needs no change",
        brand::MANIFEST_FILE
    )]
    NoMemberHasTests,
    #[error(
        "the test filter was given twice: as `{filter}` and as --gtest_filter after `--`\n  \
         googletest would use only the last one; give the filter either before `--` or as \
         --gtest_filter after it"
    )]
    FilterTwice { filter: String },
}

/// The error for a package without a program, which a command that needs one,
/// such as `fracht run`, names as `what`.
pub fn no_program(package: &PackageName, what: &'static str) -> ChoiceError {
    ChoiceError::Missing { package: package.clone(), what, file: PROGRAM_SOURCE }
}

/// The program of a package that `fracht run` runs: the one called `bin`,
/// or its only one.
pub fn program<'a>(
    package: &PackageName,
    programs: &'a [Executable],
    bin: Option<&str>,
) -> Result<&'a Executable, ChoiceError> {
    match (programs, bin) {
        ([], _) => Err(no_program(package, "program to run")),
        (programs, Some(name)) => named(package, programs, name, "program"),
        ([program], None) => Ok(program),
        (programs, None) => {
            Err(ChoiceError::SeveralPrograms { package: package.clone(), names: names(programs) })
        }
    }
}

/// The one program among the selected members of a workspace, with the
/// place of its member in `members`.
pub fn program_of_members(
    members: &[Built<'_>],
    bin: Option<&str>,
) -> Result<(usize, Executable), ChoiceError> {
    let all = || {
        members
            .iter()
            .enumerate()
            .flat_map(|(at, member)| member.executables.iter().map(move |program| (at, program)))
    };
    let candidates: Vec<(usize, &Executable)> =
        all().filter(|(_, program)| bin.is_none_or(|name| program.name == name)).collect();
    let listed = |shown: &[(usize, &Executable)]| {
        let shown: Vec<String> = shown
            .iter()
            .filter_map(|(at, program)| {
                Some(format!("{} (member `{}`)", program.name, members.get(*at)?.package))
            })
            .collect();
        shown.join(", ")
    };
    match (candidates.as_slice(), bin) {
        ([(at, program)], _) => Ok((*at, (*program).clone())),
        ([], Some(name)) => {
            let all: Vec<(usize, &Executable)> = all().collect();
            Err(ChoiceError::NoMemberProgram { name: name.to_owned(), listed: listed(&all) })
        }
        ([], None) => Err(ChoiceError::NoMemberHasPrograms),
        (several, _) => Err(ChoiceError::SeveralMemberPrograms { listed: listed(several) }),
    }
}

/// The test programs that `fracht test` runs.
#[derive(Debug, PartialEq, Eq)]
pub struct Tests {
    /// The members that have one of them, by their place among those given:
    /// only these are built.
    pub members: Vec<usize>,
    /// Each with its member, by its place in `members`.
    pub tests: Vec<(usize, Executable)>,
}

/// The test programs of `members`, or with `name` the one of that name: of
/// one package, which must have it, or of several, one of which must.
pub fn tests(members: &[Built<'_>], name: Option<&str>) -> Result<Tests, ChoiceError> {
    let several = members.len() > 1;
    let mut chosen = Tests { members: Vec::new(), tests: Vec::new() };
    for (at, member) in members.iter().enumerate() {
        let tests: Vec<&Executable> = match name {
            _ if member.executables.is_empty() && !several => {
                return Err(ChoiceError::Missing {
                    package: member.package.clone(),
                    what: "tests",
                    file: "a source file to tests/",
                });
            }
            Some(name) if several => {
                member.executables.iter().filter(|test| test.name == name).collect()
            }
            Some(name) => vec![named(member.package, member.executables, name, "test program")?],
            None => member.executables.iter().collect(),
        };
        if !tests.is_empty() {
            let place = chosen.members.len();
            chosen.tests.extend(tests.into_iter().map(|test| (place, test.clone())));
            chosen.members.push(at);
        }
    }
    if chosen.tests.is_empty() {
        return Err(match name {
            Some(name) => ChoiceError::NoMemberTestProgram { name: name.to_owned() },
            None => ChoiceError::NoMemberHasTests,
        });
    }
    Ok(chosen)
}

/// The program or test program called `name`.
fn named<'a>(
    package: &PackageName,
    executables: &'a [Executable],
    name: &str,
    what: &'static str,
) -> Result<&'a Executable, ChoiceError> {
    executables.iter().find(|executable| executable.name == name).ok_or_else(|| {
        ChoiceError::NoSuch {
            package: package.clone(),
            what,
            name: name.to_owned(),
            plural: if executables.len() == 1 { "" } else { "s" },
            names: names(executables),
        }
    })
}

fn names(executables: &[Executable]) -> String {
    let names: Vec<&str> = executables.iter().map(|executable| executable.name.as_str()).collect();
    names.join(", ")
}

/// The argument that selects the tests matching `filter`.
pub fn filter_arg(manifest: &Manifest, filter: &str) -> String {
    if manifest.uses_googletest() {
        format!("--gtest_filter={}", gtest_filter(filter))
    } else {
        filter.to_owned()
    }
}

/// googletest keeps only the last `--gtest_filter`, so one after `--` would
/// silently replace `filter`.
pub fn check_one_filter(filter: &str, args: &[String]) -> Result<(), ChoiceError> {
    let is_gtest_filter =
        |arg: &String| arg == "--gtest_filter" || arg.starts_with("--gtest_filter=");
    if args.iter().any(is_gtest_filter) {
        return Err(ChoiceError::FilterTwice { filter: filter.to_owned() });
    }
    Ok(())
}

/// A plain word selects every test containing it; anything that already uses
/// googletest's pattern syntax is passed on unchanged.
fn gtest_filter(filter: &str) -> String {
    let is_pattern = filter.contains(['*', '?', ':', '-']);
    if is_pattern { filter.to_owned() } else { format!("*{filter}*") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    fn executables(names: &[&str]) -> Vec<Executable> {
        let path = |name: &str| format!("build/dev/bin/{name}").into();
        names.iter().map(|name| Executable { name: (*name).to_owned(), path: path(name) }).collect()
    }

    #[test]
    fn a_package_runs_its_only_program_or_the_one_named() {
        let app = name("app");
        let one = executables(&["app"]);
        assert_eq!(program(&app, &one, None).unwrap().name, "app");
        let two = executables(&["a", "b"]);
        assert_eq!(program(&app, &two, Some("b")).unwrap().name, "b");
        assert_eq!(
            program(&app, &two, None).unwrap_err().to_string(),
            "package `app` has several programs: a, b\n  choose one with `fracht run --bin <name>`"
        );
        assert_eq!(
            program(&app, &one, Some("c")).unwrap_err().to_string(),
            "package `app` has no program `c`\n  its program: app"
        );
        assert_eq!(
            program(&app, &two, Some("c")).unwrap_err().to_string(),
            "package `app` has no program `c`\n  its programs: a, b"
        );
        assert_eq!(
            program(&app, &[], Some("c")).unwrap_err().to_string(),
            "package `app` has no program to run\n  \
             add src/main.cpp or src/bin/<name>.cpp to get one; Fracht.toml needs no change"
        );
    }

    #[test]
    fn a_workspace_runs_the_one_program_of_its_selected_members() {
        let (a, b, l) = (name("a"), name("b"), name("l"));
        let (programs_a, programs_b) = (executables(&["a"]), executables(&["b", "tool"]));
        let members = [
            Built { package: &a, executables: &programs_a },
            Built { package: &l, executables: &[] },
            Built { package: &b, executables: &programs_b },
        ];
        let (at, tool) = program_of_members(&members, Some("tool")).unwrap();
        assert_eq!((at, tool.name.as_str()), (2, "tool"));
        assert_eq!(
            program_of_members(&members, None).unwrap_err().to_string(),
            "the selected members of the workspace have several programs: a (member `a`), \
             b (member `b`), tool (member `b`)\n  \
             choose one with `fracht run -p <member>` or `fracht run --bin <name>`"
        );
        assert_eq!(
            program_of_members(&members, Some("nope")).unwrap_err().to_string(),
            "no selected member of the workspace has a program `nope`\n  \
             their programs: a (member `a`), b (member `b`), tool (member `b`)"
        );
        let libraries = [members[1], members[1]];
        assert_eq!(
            program_of_members(&libraries, None).unwrap_err().to_string(),
            "no selected member of the workspace has a program to run\n  \
             add src/main.cpp or src/bin/<name>.cpp to a member; Fracht.toml needs no change"
        );
    }

    #[test]
    fn the_tests_of_one_package_are_all_or_the_one_named_and_must_exist() {
        let app = name("app");
        let tests_of_app = executables(&["app", "slow"]);
        let one = [Built { package: &app, executables: &tests_of_app }];
        let all = tests(&one, None).unwrap();
        assert_eq!(all.members, [0]);
        assert_eq!(all.tests, [(0, tests_of_app[0].clone()), (0, tests_of_app[1].clone())]);
        assert_eq!(tests(&one, Some("slow")).unwrap().tests, [(0, tests_of_app[1].clone())]);
        assert_eq!(
            tests(&one, Some("nope")).unwrap_err().to_string(),
            "package `app` has no test program `nope`\n  its test programs: app, slow"
        );
        let none = [Built { package: &app, executables: &[] }];
        assert_eq!(
            tests(&none, Some("nope")).unwrap_err().to_string(),
            "package `app` has no tests\n  \
             add a source file to tests/ to get one; Fracht.toml needs no change"
        );
    }

    #[test]
    fn the_tests_of_several_members_leave_out_the_members_without_them() {
        let (a, b, l) = (name("a"), name("b"), name("l"));
        let (tests_a, tests_b) = (executables(&["a", "both"]), executables(&["b", "both"]));
        let members = [
            Built { package: &l, executables: &[] },
            Built { package: &a, executables: &tests_a },
            Built { package: &b, executables: &tests_b },
        ];
        let all = tests(&members, None).unwrap();
        assert_eq!(all.members, [1, 2]);
        let places: Vec<(usize, &str)> =
            all.tests.iter().map(|(at, test)| (*at, test.name.as_str())).collect();
        assert_eq!(places, [(0, "a"), (0, "both"), (1, "b"), (1, "both")]);
        let only_b = tests(&members, Some("b")).unwrap();
        assert_eq!((only_b.members, only_b.tests), (vec![2], vec![(0, tests_b[0].clone())]));
        assert_eq!(
            tests(&members, Some("nope")).unwrap_err().to_string(),
            "no selected member of the workspace has a test program `nope`"
        );
        let libraries = [members[0], members[0]];
        assert_eq!(
            tests(&libraries, None).unwrap_err().to_string(),
            "no selected member of the workspace has tests\n  \
             add a source file to tests/ of a member; Fracht.toml needs no change"
        );
    }

    #[test]
    fn plain_word_becomes_a_substring_filter() {
        assert_eq!(gtest_filter("Greeting"), "*Greeting*");
        assert_eq!(gtest_filter("Greeting.*"), "Greeting.*");
        assert_eq!(gtest_filter("A.B:C.D"), "A.B:C.D");
    }

    #[test]
    fn filter_given_twice_is_refused() {
        let args = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        assert!(check_one_filter("A", &args(&["--gtest_repeat=2"])).is_ok());
        assert!(check_one_filter("A", &args(&["--gtest_filter=B.*"])).is_err());
        let error = check_one_filter("A", &args(&["--gtest_filter", "B.*"])).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the test filter was given twice: as `A` and as --gtest_filter after `--`\n  \
             googletest would use only the last one; give the filter either before `--` or as \
             --gtest_filter after it"
        );
    }

    #[test]
    fn filter_is_a_gtest_filter_only_with_googletest() {
        let manifest = |tables: &str| {
            let text = format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n{tables}"
            );
            Manifest::parse(&text).unwrap()
        };
        let dev = manifest("[dev-dependencies]\ngoogletest = \"1\"\n");
        assert_eq!(filter_arg(&dev, "Greeting"), "--gtest_filter=*Greeting*");
        let direct = manifest("[dependencies]\ngoogletest = \"1\"\n");
        assert_eq!(filter_arg(&direct, "A.*"), "--gtest_filter=A.*");
        let catch2 = manifest("[dev-dependencies]\ncatch2 = \"3\"\n");
        assert_eq!(filter_arg(&catch2, "[parse]"), "[parse]");
        assert_eq!(filter_arg(&manifest(""), "Greeting"), "Greeting");
    }
}
