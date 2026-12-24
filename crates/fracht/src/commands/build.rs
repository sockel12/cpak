use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus};

use fracht_core::interrupt as interruption;
use fracht_core::plan::{BuildPlan, Executable};
use fracht_core::programs::{self, Built, Tests};
use fracht_core::target::TargetName;
use fracht_core::{brand, layout};
use fracht_ops::execute::{self, Cleaned};
use fracht_ops::interrupt;
use fracht_ops::workspace::{self, Found};

use crate::build_session::{self, BuildOptions, BuildSession, Builds};
use crate::error::{CliError, NotHere};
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
    let mut builds = Builds::open(context, &args.options)?;
    builds.resolve_exports(context, false, !args.dry_run)?;
    let plans: Vec<BuildPlan> = builds.sessions.iter().map(|build| build.plan(false)).collect();
    if args.dry_run {
        for action in builds.actions(&plans)? {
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
    builds.resolve_exports(context, false, true)?;
    let mut plans: Vec<BuildPlan> = builds.sessions.iter().map(|build| build.plan(false)).collect();
    let bin = args.bin.as_deref();
    let (at, program) = match builds.sessions.as_slice() {
        [build] => (
            0,
            programs::program(&build.root().manifest.package.name, &plans[0].programs, bin)?
                .clone(),
        ),
        _ => programs::program_of_members(&built(&builds, &plans, |plan| &plan.programs), bin)?,
    };
    let plan = plans.swap_remove(at);
    let build = builds.sessions.swap_remove(at);
    builds.sessions = vec![build];
    builds.build(context, std::slice::from_ref(&plan))?;
    let build = &builds.sessions[0];
    let environment = build.run_environment(false)?;
    hand_over(context, build.target(), &environment, &program.path, &args.args)
}

/// Each build's package with the programs or the test programs of its plan.
fn built<'a>(
    builds: &'a Builds,
    plans: &'a [BuildPlan],
    executables: impl Fn(&BuildPlan) -> &[Executable],
) -> Vec<Built<'a>> {
    let packages = builds.sessions.iter().map(|build| &build.root().manifest.package.name);
    packages
        .zip(plans)
        .map(|(package, plan)| Built { package, executables: executables(plan) })
        .collect()
}

pub fn test(context: &Context, args: &TestArgs) -> crate::Result<ExitCode> {
    if let Some(filter) = &args.filter {
        programs::check_one_filter(filter, &args.args)?;
    }
    let mut builds = Builds::open(context, &args.options)?;
    for build in &builds.sessions {
        build.root().check_tests()?;
    }
    builds.resolve_exports(context, true, true)?;
    let plans: Vec<BuildPlan> = builds.sessions.iter().map(|build| build.plan(true)).collect();
    let Tests { members, tests: selected } =
        programs::tests(&built(&builds, &plans, |plan| &plan.tests), args.test.as_deref())?;
    // Members without tests are not built.
    let mut kept_plans = Vec::new();
    let mut kept = Vec::new();
    for (at, (build, plan)) in builds.sessions.drain(..).zip(plans).enumerate() {
        if members.contains(&at) {
            kept.push(build);
            kept_plans.push(plan);
        }
    }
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
            test_args.push(programs::filter_arg(&build.root().manifest, filter));
        }
        test_args.extend(args.args.iter().cloned());
        test_args
    };
    if let [(at, only)] = selected.as_slice() {
        let build = &builds.sessions[*at];
        let environment = &environments[*at];
        return hand_over(context, build.target(), environment, &only.path, &test_args(build));
    }
    let warn = context.shell.warner();
    let interrupts = match interrupt::catch(move || warn(interruption::WAITING)) {
        Ok(interrupts) => Some(interrupts),
        Err(error) => {
            context.shell.warn(error);
            None
        }
    };
    let interrupted = || interrupts.as_ref().is_some_and(interrupt::Interrupts::occurred);
    let mut failed = Vec::new();
    let mut results: Vec<(String, interruption::Outcome)> = selected
        .iter()
        .map(|(_, test)| {
            (context.shown(&test.path).display().to_string(), interruption::Outcome::NotRun)
        })
        .collect();
    let mut current = None;
    for (position, (at, test)) in selected.iter().enumerate() {
        if interrupted() {
            break;
        }
        let build = &builds.sessions[*at];
        if builds.sessions.len() > 1 && current != Some(*at) {
            context
                .shell
                .status("Testing", format!("member `{}`", build.root().manifest.package.name));
            current = Some(*at);
        }
        let environment = &environments[*at];
        let status = execute(context, build.target(), environment, &test.path, &test_args(build))?;
        let stopped = interrupts.as_ref().is_some_and(|seen| seen.occurred_when_ended(status));
        results[position].1 = interruption::outcome(stopped, status.success(), &status.to_string());
        if !status.success() {
            let member = if builds.sessions.len() > 1 {
                format!("member `{}`: ", build.root().manifest.package.name)
            } else {
                String::new()
            };
            failed.push(format!("{member}{} ({status})", context.shown(&test.path).display()));
        }
    }
    if interrupted() {
        context.shell.error(interruption::summary(&results));
        return Ok(ExitCode::from(interruption::EXIT_CODE));
    }
    if failed.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    Err(Box::new(CliError::TestsFailed { failed, total: selected.len() }))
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
            NotHere(target)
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
        return Err(Box::new(cannot_run(None, executable, &error)));
    }
    let status = execute(context, target, environment, executable, args)?;
    Ok(exit_code(context, executable, status))
}

fn pairs(environment: &[(OsString, OsString)]) -> impl Iterator<Item = (&OsString, &OsString)> {
    environment.iter().map(|(name, value)| (name, value))
}

fn cannot_run(target: Option<&TargetName>, executable: &Path, error: &std::io::Error) -> CliError {
    let text = fracht_core::tools::cannot_run(executable, error);
    let foreign = target.filter(|_| is_foreign(error, executable)).cloned();
    CliError::CannotRun { text, foreign }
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
    let mut builds = Builds::open(context, &args.options)?;
    // Editors run this in the background, and it compiles nothing: what a
    // module says is read only where an install is there already.
    builds.resolve_exports(context, true, false)?;
    let _lock = builds.lock(context)?;
    let path = builds.write_compile_commands()?;
    context.shell.status("Wrote", context.shown(&path).display());
    let unread = builds.unread_exports(true);
    if !unread.is_empty() {
        context.shell.note(format!(
            "the `pkg-config` modules of {} are not installed yet, so the libraries, defines and include \
             directories they name are missing from {}; `{} build` installs them and writes the file again",
            unread.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", "),
            context.shown(&path).display(),
            brand::TOOL_NAME
        ));
    }
    // clangd cannot read a source whose generated header is not there yet.
    builds.generate(context)
}
