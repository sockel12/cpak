use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus};

use fracht_core::manifest::Manifest;
use fracht_core::plan::{BuildPlan, Executable};
use fracht_core::target::TargetName;
use fracht_core::{brand, layout};
use fracht_ops::execute::{self, Cleaned};
use fracht_ops::package::Package;
use fracht_ops::workspace::{self, Found};

use crate::build_session::{self, BuildOptions, BuildSession, Builds};
use crate::shell::MessageFormat;
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct BuildArgs {
    /// Print the commands of a full build instead of running them
    #[arg(long)]
    dry_run: bool,
    /// Print the messages of fracht and the compilers as JSON lines on stdout
    #[arg(long, value_enum, value_name = "FORMAT", default_value_t, conflicts_with = "dry_run")]
    pub message_format: MessageFormat,
    #[command(flatten)]
    options: BuildOptions,
}

#[derive(clap::Args)]
pub struct CompdbArgs {
    /// Print the messages of fracht and the compilers as JSON lines on stdout
    #[arg(long, value_enum, value_name = "FORMAT", default_value_t)]
    pub message_format: MessageFormat,
    #[command(flatten)]
    options: BuildOptions,
}

#[derive(clap::Args)]
pub struct RunArgs {
    /// The program to run, if the package has several
    #[arg(long, value_name = "NAME")]
    bin: Option<String>,
    #[command(flatten)]
    options: BuildOptions,
    /// Arguments for the program
    #[arg(last = true)]
    args: Vec<String>,
}

#[derive(clap::Args)]
pub struct TestArgs {
    /// Run only the matching tests: a googletest filter, or for other frameworks their test spec
    filter: Option<String>,
    /// Run only this test program; the default one has the package's name
    #[arg(long, value_name = "NAME")]
    test: Option<String>,
    /// Build the test programs without running them
    #[arg(long, conflicts_with_all = ["filter", "args"])]
    no_run: bool,
    /// Print the messages of fracht and the compilers as JSON lines on stdout; needs --no-run,
    /// since the tests write to stdout
    #[arg(long, value_enum, value_name = "FORMAT", default_value_t, requires_if("json", "no_run"))]
    pub message_format: MessageFormat,
    #[command(flatten)]
    options: BuildOptions,
    /// Arguments for every test program that runs, such as --gtest_repeat=10
    #[arg(last = true)]
    args: Vec<String>,
}

pub fn build(context: &Context, args: &BuildArgs) -> crate::Result<()> {
    let builds = Builds::open(context, &args.options)?;
    let plans: Vec<BuildPlan> = builds.sessions.iter().map(|build| build.plan(false)).collect();
    if args.dry_run {
        let tools = builds.sessions.iter().flat_map(|build| build.tool_builds(false));
        let tool_plans: Vec<BuildPlan> = tools.map(|tool| tool.plan(false)).collect();
        for action in tool_plans.iter().chain(&plans).flat_map(|plan| &plan.actions) {
            if !shell::stdout(&format!("{}\n", shell::display(&action.command))) {
                break;
            }
        }
        return Ok(());
    }
    builds.build(context, &plans)
}

pub fn run(context: &Context, args: &RunArgs) -> crate::Result<ExitCode> {
    let mut builds = Builds::open(context, &args.options)?;
    let plans: Vec<BuildPlan> = builds.sessions.iter().map(|build| build.plan(false)).collect();
    let (at, program) = match builds.sessions.as_slice() {
        [build] => (0, one_program(build.root(), &plans[0], args.bin.as_deref())?.clone()),
        _ => program_of_workspace(&builds, &plans, args.bin.as_deref())?,
    };
    let plan = plans.into_iter().nth(at).ok_or("no plan")?;
    let build = builds.sessions.swap_remove(at);
    builds.sessions = vec![build];
    builds.build(context, std::slice::from_ref(&plan))?;
    let build = &builds.sessions[0];
    let environment = build.run_environment(false)?;
    hand_over(context, build.target(), &environment, &program.path, &args.args)
}

/// The program of a package that `fracht run` runs.
fn one_program<'a>(
    package: &Package,
    plan: &'a BuildPlan,
    bin: Option<&str>,
) -> crate::Result<&'a Executable> {
    match (&plan.programs[..], bin) {
        ([], _) => {
            let missing = "src/main.cpp or src/bin/<name>.cpp";
            Err(build_session::missing_target(package, "program to run", missing).into())
        }
        (programs, Some(name)) => chosen(package, programs, name, "program"),
        ([program], None) => Ok(program),
        (programs, None) => Err(format!(
            "package `{}` has several programs: {}\n  choose one with `{} run --bin <name>`",
            package.manifest.package.name,
            names(programs),
            brand::TOOL_NAME
        )
        .into()),
    }
}

/// The one program among the selected members of a workspace, with the
/// place of its member.
fn program_of_workspace(
    builds: &Builds,
    plans: &[BuildPlan],
    bin: Option<&str>,
) -> crate::Result<(usize, Executable)> {
    let candidates: Vec<(usize, &Executable)> = plans
        .iter()
        .enumerate()
        .flat_map(|(at, plan)| plan.programs.iter().map(move |program| (at, program)))
        .filter(|(_, program)| bin.is_none_or(|name| program.name == name))
        .collect();
    let member = |at: usize| builds.sessions[at].root().manifest.package.name.to_string();
    let listed = |all: &[(usize, &Executable)]| {
        let shown: Vec<String> = all
            .iter()
            .map(|(at, program)| format!("{} (member `{}`)", program.name, member(*at)))
            .collect();
        shown.join(", ")
    };
    match (candidates.as_slice(), bin) {
        ([(at, program)], _) => Ok((*at, (*program).clone())),
        ([], Some(name)) => {
            let all: Vec<(usize, &Executable)> = plans
                .iter()
                .enumerate()
                .flat_map(|(at, plan)| plan.programs.iter().map(move |program| (at, program)))
                .collect();
            Err(format!(
                "no selected member of the workspace has a program `{name}`\n  their programs: {}",
                listed(&all)
            )
            .into())
        }
        ([], None) => Err(format!(
            "no selected member of the workspace has a program to run\n  \
             add src/main.cpp or src/bin/<name>.cpp to a member; {} needs no change",
            brand::MANIFEST_FILE
        )
        .into()),
        (several, _) => Err(format!(
            "the selected members of the workspace have several programs: {}\n  \
             choose one with `{tool} run -p <member>` or `{tool} run --bin <name>`",
            listed(several),
            tool = brand::TOOL_NAME
        )
        .into()),
    }
}

pub fn test(context: &Context, args: &TestArgs) -> crate::Result<ExitCode> {
    if let Some(filter) = &args.filter {
        check_one_filter(filter, &args.args)?;
    }
    let mut builds = Builds::open(context, &args.options)?;
    for build in &builds.sessions {
        build.root().check_tests()?;
    }
    let plans: Vec<BuildPlan> = builds.sessions.iter().map(|build| build.plan(true)).collect();
    let several = builds.sessions.len() > 1;
    let mut selected: Vec<(usize, Executable)> = Vec::new();
    let mut tested = Vec::new();
    for (at, (build, plan)) in builds.sessions.iter().zip(&plans).enumerate() {
        let package = build.root();
        let tests: Vec<&Executable> = match &args.test {
            _ if plan.tests.is_empty() && !several => {
                let missing = "a source file to tests/";
                return Err(build_session::missing_target(package, "tests", missing).into());
            }
            Some(name) if several => plan.tests.iter().filter(|test| test.name == *name).collect(),
            Some(name) => vec![chosen(package, &plan.tests, name, "test program")?],
            None => plan.tests.iter().collect(),
        };
        if !tests.is_empty() {
            tested.push(at);
        }
        selected.extend(tests.into_iter().map(|test| (at, test.clone())));
    }
    if selected.is_empty() {
        return Err(match &args.test {
            Some(name) => format!("no selected member of the workspace has a test program `{name}`"),
            None => format!(
                "no selected member of the workspace has tests\n  add a source file to tests/ of a member; {} needs no change",
                brand::MANIFEST_FILE
            ),
        }
        .into());
    }
    // Members without tests are not built.
    let mut kept_plans = Vec::new();
    let mut kept = Vec::new();
    for (at, (build, plan)) in builds.sessions.drain(..).zip(plans).enumerate() {
        if tested.contains(&at) {
            kept.push(build);
            kept_plans.push(plan);
        }
    }
    let renumber = |at: usize| tested.iter().position(|known| *known == at).unwrap_or(0);
    let selected: Vec<(usize, Executable)> =
        selected.into_iter().map(|(at, test)| (renumber(at), test)).collect();
    builds.sessions = kept;
    builds.build(context, &kept_plans)?;
    if args.no_run {
        for (_, test) in &selected {
            context.shell.status("Built", context.shown(&test.path).display());
        }
        return Ok(ExitCode::SUCCESS);
    }

    let mut environments = Vec::new();
    for build in &builds.sessions {
        environments.push(build.run_environment(true)?);
    }
    let test_args = |build: &BuildSession| {
        let mut test_args = Vec::new();
        if let Some(filter) = &args.filter {
            test_args.push(filter_arg(&build.root().manifest, filter));
        }
        test_args.extend(args.args.iter().cloned());
        test_args
    };
    if let [(at, only)] = selected.as_slice() {
        let build = &builds.sessions[*at];
        let environment = &environments[*at];
        return hand_over(context, build.target(), environment, &only.path, &test_args(build));
    }
    let mut failed = Vec::new();
    let mut current = None;
    for (at, test) in &selected {
        let build = &builds.sessions[*at];
        if builds.sessions.len() > 1 && current != Some(*at) {
            context
                .shell
                .status("Testing", format!("member `{}`", build.root().manifest.package.name));
            current = Some(*at);
        }
        let environment = &environments[*at];
        let status = execute(context, build.target(), environment, &test.path, &test_args(build))?;
        if !status.success() {
            let member = if builds.sessions.len() > 1 {
                format!("member `{}`: ", build.root().manifest.package.name)
            } else {
                String::new()
            };
            failed.push(format!("{member}{} ({status})", context.shown(&test.path).display()));
        }
    }
    if failed.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    Err(format!(
        "{} of {} test programs failed\n  {}",
        failed.len(),
        selected.len(),
        failed.join("\n  ")
    )
    .into())
}

/// The program or test program called `name`.
fn chosen<'a>(
    package: &Package,
    executables: &'a [Executable],
    name: &str,
    what: &str,
) -> crate::Result<&'a Executable> {
    executables.iter().find(|executable| executable.name == name).ok_or_else(|| {
        let plural = if executables.len() == 1 { "" } else { "s" };
        format!(
            "package `{}` has no {what} `{name}`\n  its {what}{plural}: {}",
            package.manifest.package.name,
            names(executables)
        )
        .into()
    })
}

fn names(executables: &[Executable]) -> String {
    let names: Vec<&str> = executables.iter().map(|executable| executable.name.as_str()).collect();
    names.join(", ")
}

fn filter_arg(manifest: &Manifest, filter: &str) -> String {
    if manifest.uses_googletest() {
        format!("--gtest_filter={}", gtest_filter(filter))
    } else {
        filter.to_owned()
    }
}

/// googletest keeps only the last `--gtest_filter`, so one after `--` would
/// silently replace `filter`.
fn check_one_filter(filter: &str, args: &[String]) -> crate::Result<()> {
    let is_gtest_filter =
        |arg: &String| arg == "--gtest_filter" || arg.starts_with("--gtest_filter=");
    if !args.iter().any(is_gtest_filter) {
        return Ok(());
    }
    Err(format!(
        "the test filter was given twice: as `{filter}` and as --gtest_filter after `--`\n  \
         googletest would use only the last one; give the filter either before `--` or as \
         --gtest_filter after it"
    )
    .into())
}

/// A plain word selects every test containing it; anything that already uses
/// googletest's pattern syntax is passed on unchanged.
fn gtest_filter(filter: &str) -> String {
    let is_pattern = filter.contains(['*', '?', ':', '-']);
    if is_pattern { filter.to_owned() } else { format!("*{filter}*") }
}

fn execute(
    context: &Context,
    target: Option<&TargetName>,
    environment: &[(OsString, OsString)],
    executable: &Path,
    args: &[String],
) -> crate::Result<ExitStatus> {
    context.shell.status("Running", context.shown(executable).display());
    let status = Command::new(executable)
        .args(args)
        .envs(pairs(environment))
        .status()
        .map_err(|error| cannot_run(target, executable, &error))?;
    // Where the system's posix_spawnp hands a file it cannot execute to
    // /bin/sh, as on macOS, the shell refuses it with 126.
    if let Some(target) = target.filter(|_| status.code() == Some(SHELL_CANNOT_EXECUTE)) {
        context.shell.error(format!(
            "{} could not be executed (exit status {SHELL_CANNOT_EXECUTE})\n  {}",
            executable.display(),
            not_here(target)
        ));
    }
    Ok(status)
}

/// Runs the program in place of fracht, once fracht has nothing left to do:
/// on Unix, Ctrl-C then reaches the program alone, the shell waits for it,
/// and it ends with the program's own status. A program for another target
/// is run as a child, so that fracht can say why it does not start.
fn hand_over(
    context: &Context,
    target: Option<&TargetName>,
    environment: &[(OsString, OsString)],
    executable: &Path,
    args: &[String],
) -> crate::Result<ExitCode> {
    #[cfg(unix)]
    if target.is_none() {
        use std::io::Write;
        use std::os::unix::process::CommandExt;
        context.shell.status("Running", context.shown(executable).display());
        let _ = std::io::stdout().flush();
        let error = Command::new(executable).args(args).envs(pairs(environment)).exec();
        return Err(cannot_run(None, executable, &error).into());
    }
    let status = execute(context, target, environment, executable, args)?;
    Ok(exit_code(context, executable, status))
}

fn pairs(environment: &[(OsString, OsString)]) -> impl Iterator<Item = (&OsString, &OsString)> {
    environment.iter().map(|(name, value)| (name, value))
}

fn cannot_run(target: Option<&TargetName>, executable: &Path, error: &std::io::Error) -> String {
    let text = fracht_core::tools::cannot_run(executable, error);
    match target.filter(|_| is_foreign(error, executable)) {
        Some(target) => format!("{text}\n  {}", not_here(target)),
        None => text,
    }
}

fn not_here(target: &TargetName) -> String {
    format!(
        "it was built for {target} and cannot run on this machine; \
         copy it to a machine of that target and run it there"
    )
}

const SHELL_CANNOT_EXECUTE: i32 = 126;

/// Whether starting a program failed because this system cannot execute
/// it: it is for another processor or system (`ENOEXEC`, on macOS also
/// `EBADARCH`), or it names a loader, such as musl's, that is not installed,
/// for which the system reports the program itself as not found.
fn is_foreign(error: &std::io::Error, executable: &Path) -> bool {
    // ENOEXEC is 8 on Linux and macOS; EBADARCH exists only on macOS.
    const ENOEXEC: i32 = 8;
    const EBADARCH: i32 = 86;
    let foreign_format = matches!(error.raw_os_error(), Some(ENOEXEC))
        || (cfg!(target_os = "macos") && error.raw_os_error() == Some(EBADARCH));
    foreign_format || (error.kind() == std::io::ErrorKind::NotFound && executable.is_file())
}

/// The exit code of a program that was run, as that of the command. A
/// program ended by a signal gives 128 plus its number, as in a shell.
fn exit_code(context: &Context, executable: &Path, status: ExitStatus) -> ExitCode {
    if let Some(code) = status.code() {
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    context.shell.error(format!("{} was stopped: {status}", context.shown(executable).display()));
    ExitCode::from(signal(status).and_then(|signal| u8::try_from(128 + signal).ok()).unwrap_or(1))
}

#[cfg(unix)]
fn signal(status: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

#[cfg(not(unix))]
fn signal(_: ExitStatus) -> Option<i32> {
    None
}

pub fn clean(context: &Context) -> crate::Result<()> {
    let root = match workspace::find(&context.cwd)? {
        Found::Package(dir) => dir,
        Found::Workspace { workspace, .. } => workspace.root,
    };
    let build_dir = root.join(layout::BUILD_DIR);
    build_session::check_build_dir(&build_dir)?;
    let shell = &context.shell;
    match execute::clean_build_dir(&root, || build_session::waiting(context))? {
        Cleaned::NoBuildDir => {}
        Cleaned::LeftAlone => shell.warn(format!(
            "{} leads out of the package, so {tool} did not write it; left it alone\n  \
             a link that leads out of the package is the user's to clean",
            build_dir.display(),
            tool = brand::TOOL_NAME
        )),
        Cleaned::Removed { dir_removed: true, .. } => shell.status("Removed", build_dir.display()),
        Cleaned::Removed { kept, .. } if kept.is_empty() => {
            shell.status("Removed", format!("the build output in {}", build_dir.display()))
        }
        Cleaned::Removed { kept, .. } => shell.status(
            "Removed",
            format!(
                "the build output in {}; kept {}, which {} did not write",
                build_dir.display(),
                kept.join(", "),
                brand::TOOL_NAME
            ),
        ),
    }
    Ok(())
}

pub fn compdb(context: &Context, args: &CompdbArgs) -> crate::Result<()> {
    let builds = Builds::open(context, &args.options)?;
    let _lock = builds.lock(context)?;
    let path = builds.write_compile_commands()?;
    context.shell.status("Wrote", context.shown(&path).display());
    // clangd cannot read a source whose generated header is not there yet.
    for build in &builds.sessions {
        build.generate(context, &build.plan(true))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(error.to_string().starts_with("the test filter was given twice"), "{error}");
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
