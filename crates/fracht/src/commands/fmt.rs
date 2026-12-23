use std::collections::BTreeSet;

use fracht_core::brand;
use fracht_core::plan::CommandSpec;
use fracht_core::tools::{self as tool, FormatMode};
use fracht_ops::detect::Env;
use fracht_ops::tools;

use crate::build_session::{PackageSelection, Scope};
use crate::error::{CliError, Error};
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct FmtArgs {
    /// Change nothing; list the files that need formatting and fail if there are any
    #[arg(long)]
    check: bool,
    /// Number of parallel jobs; defaults to the number of CPUs
    #[arg(short, long, value_name = "N")]
    jobs: Option<usize>,
    #[command(flatten)]
    selection: PackageSelection,
}

pub fn fmt(context: &Context, args: &FmtArgs) -> crate::Result<()> {
    let scope = Scope::find(context, &args.selection)?;
    let several = scope.selected.len() > 1;
    let mut commands: Vec<CommandSpec> = Vec::new();
    // Where each command runs, relative to the top, for the files it names.
    let mut prefixes: Vec<String> = Vec::new();
    let mut total = 0;
    let mode = if args.check { FormatMode::Check } else { FormatMode::Rewrite };
    let jobs = args.jobs.or_else(|| std::thread::available_parallelism().ok().map(usize::from));
    let jobs = jobs.unwrap_or(1);
    let env = Env::from_process();
    let mut clang_format_shown = None;
    for package in scope.selected() {
        let root = &package.root;
        let clang_format = tools::require(&tool::CLANG_FORMAT, &env, &package.manifest.tools)?;
        let tools::OwnFiles { files, leading_out } =
            tools::own_files(root, &package.sources.elsewhere)?;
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
            continue;
        }
        total += files.len();
        let prefix = match root.strip_prefix(&scope.dir) {
            Ok(relative) if several && !relative.as_os_str().is_empty() => {
                format!("{}/", relative.display())
            }
            _ => String::new(),
        };
        for batch in tool::batches(&files, jobs) {
            commands.push(tool::format_command(&clang_format, mode, batch, root));
            prefixes.push(prefix.clone());
        }
        clang_format_shown.get_or_insert(clang_format);
    }
    let Some(clang_format) = clang_format_shown else { return Ok(()) };
    for command in &commands {
        context.shell.command(command);
    }

    let mut unformatted = BTreeSet::new();
    let mut failure: Option<Error> = None;
    tools::run_all(&commands, jobs, |index, result| match result {
        Ok(outcome) if outcome.success => {}
        Ok(outcome) => {
            let found = tool::files_needing_format(&outcome.stderr);
            if mode == FormatMode::Check && !found.is_empty() {
                let prefix = prefixes.get(index).map_or("", String::as_str);
                unformatted.extend(found.into_iter().map(|file| format!("{prefix}{file}")));
            } else {
                shell::stderr(&outcome.stderr);
                let status = outcome.status.to_string();
                failure =
                    Some(Box::new(CliError::ToolFailed { program: clang_format.clone(), status }));
            }
        }
        Err(error) => failure = Some(Box::new(error)),
    });
    if let Some(failure) = failure {
        return Err(failure);
    }

    let all = count(total);
    match mode {
        FormatMode::Rewrite => context.shell.status("Formatted", all),
        FormatMode::Check if unformatted.is_empty() => {
            context.shell.status("Checked", format!("{all}; none needs formatting"));
        }
        FormatMode::Check => {
            for file in &unformatted {
                let _ = shell::stdout(&format!("{file}\n"));
            }
            return Err(Box::new(CliError::NeedFormatting { count: unformatted.len(), all }));
        }
    }
    Ok(())
}

fn count(files: usize) -> String {
    if files == 1 { "1 file".to_owned() } else { format!("{files} files") }
}
