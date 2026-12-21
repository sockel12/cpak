use std::collections::BTreeSet;

use fracht_core::brand;
use fracht_core::plan::CommandSpec;
use fracht_core::tools::{self as tool, FormatMode};
use fracht_ops::detect::Env;
use fracht_ops::package::{self, Package};
use fracht_ops::tools;

use crate::{Context, shell};

#[derive(clap::Args)]
pub struct FmtArgs {
    /// Change nothing; list the files that need formatting and fail if there are any
    #[arg(long)]
    check: bool,
    /// Number of parallel jobs; defaults to the number of CPUs
    #[arg(short, long, value_name = "N")]
    jobs: Option<usize>,
}

pub fn fmt(context: &Context, args: &FmtArgs) -> crate::Result<()> {
    let root = package::locate(&context.cwd)?;
    let package = Package::load(&root)?;
    let env = Env::from_process();
    let clang_format = tools::require(&tool::CLANG_FORMAT, &env, &package.manifest.tools)?;

    let tools::OwnFiles { files, leading_out } =
        tools::own_files(&root, &package.sources.elsewhere)?;
    for link in leading_out {
        context.shell.warn(format!(
            "{link} leads out of the package, so {tool} fmt left what it leads to alone\n  \
             format that code where it lives",
            tool = brand::TOOL_NAME
        ));
    }
    if files.is_empty() {
        context.shell.note(format!(
            "package `{}` has no C or C++ files in include/, src/ or tests/",
            package.manifest.package.name
        ));
        return Ok(());
    }
    let mode = if args.check { FormatMode::Check } else { FormatMode::Rewrite };
    let jobs = args.jobs.or_else(|| std::thread::available_parallelism().ok().map(usize::from));
    let jobs = jobs.unwrap_or(1);
    let commands: Vec<CommandSpec> = tool::batches(&files, jobs)
        .map(|batch| tool::format_command(&clang_format, mode, batch, &root))
        .collect();
    for command in &commands {
        context.shell.command(command);
    }

    let mut unformatted = BTreeSet::new();
    let mut failure = None;
    tools::run_all(&commands, jobs, |_, result| match result {
        Ok(outcome) if outcome.success => {}
        Ok(outcome) => {
            let found = tool::files_needing_format(&outcome.stderr);
            if mode == FormatMode::Check && !found.is_empty() {
                unformatted.extend(found);
            } else {
                shell::stderr(&outcome.stderr);
                failure = Some(format!("{} failed ({})", clang_format.display(), outcome.status));
            }
        }
        Err(error) => failure = Some(error.to_string()),
    });
    if let Some(failure) = failure {
        return Err(failure.into());
    }

    let all = count(files.len());
    match mode {
        FormatMode::Rewrite => context.shell.status("Formatted", all),
        FormatMode::Check if unformatted.is_empty() => {
            context.shell.status("Checked", format!("{all}; none needs formatting"));
        }
        FormatMode::Check => {
            for file in &unformatted {
                let _ = shell::stdout(&format!("{file}\n"));
            }
            return Err(format!(
                "{} of {all} need formatting\n  `{} fmt` formats them",
                unformatted.len(),
                brand::TOOL_NAME
            )
            .into());
        }
    }
    Ok(())
}

fn count(files: usize) -> String {
    if files == 1 { "1 file".to_owned() } else { format!("{files} files") }
}
