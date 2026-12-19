use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus};

use fracht_core::plan::Executable;
use fracht_core::{brand, layout};
use fracht_ops::execute::{self, Cleaned};
use fracht_ops::package::{self, Package};

use crate::workspace::{self, BuildOptions, Workspace};
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct BuildArgs {
    /// Print the commands of a full build instead of running them
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    options: BuildOptions,
}

#[derive(clap::Args)]
pub struct CompdbArgs {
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
    /// Run only the tests whose name contains this, or matches it as a googletest filter
    filter: Option<String>,
    /// Run only this test program; the default one has the package's name
    #[arg(long, value_name = "NAME")]
    test: Option<String>,
    #[command(flatten)]
    options: BuildOptions,
    /// Arguments for every test program that runs, such as --gtest_repeat=10
    #[arg(last = true)]
    args: Vec<String>,
}

pub fn build(context: &Context, args: &BuildArgs) -> crate::Result<()> {
    let workspace = Workspace::open(context, &args.options)?;
    let plan = workspace.plan(false);
    if args.dry_run {
        for action in &plan.actions {
            shell::stdout(&format!("{}\n", shell::display(&action.command)));
        }
        return Ok(());
    }
    workspace.build(context, &plan)
}

pub fn run(context: &Context, args: &RunArgs) -> crate::Result<ExitCode> {
    let workspace = Workspace::open(context, &args.options)?;
    let plan = workspace.plan(false);
    let package = workspace.root();
    let program = match (&plan.programs[..], &args.bin) {
        ([], _) => {
            let missing = "src/main.cpp or src/bin/<name>.cpp";
            return Err(workspace::missing_target(package, "program to run", missing).into());
        }
        (programs, Some(name)) => chosen(package, programs, name, "program")?,
        ([program], None) => program,
        (programs, None) => {
            return Err(format!(
                "package `{}` has several programs: {}\n  choose one with `{} run --bin <name>`",
                package.manifest.package.name,
                names(programs),
                brand::TOOL_NAME
            )
            .into());
        }
    };
    workspace.build(context, &plan)?;
    exit_code(shown(context, &program.path), execute(context, &program.path, &args.args)?)
}

pub fn test(context: &Context, args: &TestArgs) -> crate::Result<ExitCode> {
    let workspace = Workspace::open(context, &args.options)?;
    let package = workspace.root();
    package.check_tests()?;
    let plan = workspace.plan(true);
    if plan.tests.is_empty() {
        return Err(workspace::missing_target(package, "tests", "a source file to tests/").into());
    }
    let selected = match &args.test {
        Some(name) => std::slice::from_ref(chosen(package, &plan.tests, name, "test program")?),
        None => &plan.tests[..],
    };
    workspace.build(context, &plan)?;

    let mut test_args = Vec::new();
    if let Some(filter) = &args.filter {
        test_args.push(format!("--gtest_filter={}", gtest_filter(filter)));
    }
    test_args.extend(args.args.iter().cloned());
    if let [only] = selected {
        return exit_code(shown(context, &only.path), execute(context, &only.path, &test_args)?);
    }
    let mut failed = Vec::new();
    for test in selected {
        let status = execute(context, &test.path, &test_args)?;
        if !status.success() {
            failed.push(format!("{} ({status})", shown(context, &test.path).display()));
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

/// A plain word selects every test containing it; anything that already uses
/// googletest's pattern syntax is passed on unchanged.
fn gtest_filter(filter: &str) -> String {
    let is_pattern = filter.contains(['*', '?', ':', '-']);
    if is_pattern { filter.to_owned() } else { format!("*{filter}*") }
}

fn shown<'a>(context: &Context, executable: &'a Path) -> &'a Path {
    executable.strip_prefix(&context.cwd).unwrap_or(executable)
}

fn execute(context: &Context, executable: &Path, args: &[String]) -> crate::Result<ExitStatus> {
    context.shell.status("Running", shown(context, executable).display());
    Ok(Command::new(executable)
        .args(args)
        .status()
        .map_err(|error| format!("cannot run {}: {error}", executable.display()))?)
}

/// The exit code of a program that was run, as that of the command.
fn exit_code(shown: &Path, status: ExitStatus) -> crate::Result<ExitCode> {
    match status.code() {
        Some(code) => Ok(ExitCode::from(u8::try_from(code).unwrap_or(1))),
        None => Err(format!("{} was stopped: {status}", shown.display()).into()),
    }
}

pub fn clean(context: &Context) -> crate::Result<()> {
    let root = package::locate(&context.cwd)?;
    let build_dir = root.join(layout::BUILD_DIR);
    let shell = &context.shell;
    let waiting = || shell.status("Blocking", "waiting for another build of this directory");
    match execute::clean_build_dir(&root, waiting)? {
        Cleaned::NoBuildDir => {}
        Cleaned::LeftAlone => shell.warn(format!(
            "{} is not a directory of this package, so {tool} did not write it; left it alone\n  \
             a file or a link that leads out of the package is the user's to remove",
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
    let workspace = Workspace::open(context, &args.options)?;
    let path = workspace.write_compile_commands()?;
    context.shell.status("Wrote", path.display());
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
}
