use std::path::Path;
use std::process::{Command, ExitCode};

use fracht_core::layout;
use fracht_ops::fsx;
use fracht_ops::package;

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
    #[command(flatten)]
    options: BuildOptions,
    /// Arguments for the test program, such as --gtest_repeat=10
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
    let Some(executable) = &plan.executable else {
        return Err(
            workspace::missing_target(workspace.root(), "program to run", "src/main.cpp").into()
        );
    };
    workspace.build(context, &plan)?;
    execute(context, executable, &args.args)
}

pub fn test(context: &Context, args: &TestArgs) -> crate::Result<ExitCode> {
    let workspace = Workspace::open(context, &args.options)?;
    workspace.root().check_tests()?;
    let plan = workspace.plan(true);
    let Some(executable) = &plan.test_executable else {
        return Err(workspace::missing_target(
            workspace.root(),
            "tests",
            "a source file to tests/",
        )
        .into());
    };
    workspace.build(context, &plan)?;

    let mut test_args = Vec::new();
    if let Some(filter) = &args.filter {
        test_args.push(format!("--gtest_filter={}", gtest_filter(filter)));
    }
    test_args.extend(args.args.iter().cloned());
    execute(context, executable, &test_args)
}

/// A plain word selects every test containing it; anything that already uses
/// googletest's pattern syntax is passed on unchanged.
fn gtest_filter(filter: &str) -> String {
    let is_pattern = filter.contains(['*', '?', ':', '-']);
    if is_pattern { filter.to_owned() } else { format!("*{filter}*") }
}

fn execute(context: &Context, executable: &Path, args: &[String]) -> crate::Result<ExitCode> {
    let shown = executable.strip_prefix(&context.cwd).unwrap_or(executable);
    context.shell.status("Running", shown.display());
    let status = Command::new(executable)
        .args(args)
        .status()
        .map_err(|error| format!("cannot run {}: {error}", executable.display()))?;
    match status.code() {
        Some(code) => Ok(ExitCode::from(u8::try_from(code).unwrap_or(1))),
        None => Err(format!("{} was stopped: {status}", shown.display()).into()),
    }
}

pub fn clean(context: &Context) -> crate::Result<()> {
    let build_dir = package::locate(&context.cwd)?.join(layout::BUILD_DIR);
    fsx::remove_dir_all(&build_dir)?;
    context.shell.status("Removed", build_dir.display());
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
