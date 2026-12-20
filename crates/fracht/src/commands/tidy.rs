use std::path::{Path, PathBuf};

use fracht_core::plan::CommandSpec;
use fracht_core::toolchain::Vendor;
use fracht_core::tools::{self as tool, Tidy};
use fracht_ops::detect::Env;
use fracht_ops::package::Package;
use fracht_ops::tools::{self, FixesDir, Outcome};

use crate::shell::MessageFormat;
use crate::workspace::{BuildOptions, Workspace};
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct TidyArgs {
    /// Source files to check; all of the package's if none is given
    files: Vec<PathBuf>,
    /// Apply the fixes clang-tidy suggests
    #[arg(long)]
    fix: bool,
    /// Print the messages of fracht and the clang-tidy as JSON lines on stdout
    #[arg(long, value_enum, value_name = "FORMAT", default_value_t)]
    pub message_format: MessageFormat,
    #[command(flatten)]
    options: BuildOptions,
}

pub fn tidy(context: &Context, args: &TidyArgs) -> crate::Result<()> {
    let workspace = Workspace::open(context, &args.options)?;
    let package = workspace.root();
    package.check_tests()?;
    let env = Env::from_process();
    let required = &package.manifest.tools;
    let clang_tidy = tools::require(&tool::CLANG_TIDY, &env, required)?;
    let apply_replacements = args
        .fix
        .then(|| tools::require(&tool::CLANG_APPLY_REPLACEMENTS, &env, required))
        .transpose()?;

    let database = {
        let _lock = workspace.lock(context)?;
        workspace.write_compile_commands()?
    };
    let build_dir = database.parent().unwrap_or(&package.root);
    let units = tool::translation_units(&workspace.plan(true), &package.root);
    let sources = selected(context, package, units, &args.files)?;
    if sources.is_empty() {
        let name = &package.manifest.package.name;
        context.shell.note(format!("package `{name}` has no source files to check"));
        return Ok(());
    }

    // Fixes are collected and applied once at the end: clang-tidy processes
    // editing in parallel would each rewrite the headers they share.
    let fixes = args.fix.then(|| FixesDir::create(build_dir)).transpose()?;
    let tidy = Tidy {
        clang_tidy: &clang_tidy,
        build_dir,
        cwd: &package.root,
        compiler_is_gcc: workspace.toolchain.id.vendor == Vendor::Gcc,
    };
    let commands: Vec<CommandSpec> = sources
        .iter()
        .enumerate()
        .map(|(number, source)| {
            let export = fixes.as_ref().map(|dir| dir.file(number));
            tidy.command(source, export.as_deref())
        })
        .collect();
    for command in &commands {
        context.shell.command(command);
    }

    let mut failed = Vec::new();
    let mut not_run = None;
    tools::run_all(&commands, workspace.jobs(), |index, result| match result {
        Ok(outcome) => {
            let source = &sources[index];
            let name = source.strip_prefix(&package.root).unwrap_or(source).display().to_string();
            context.shell.status("Checked", &name);
            pass_on(context, package, &format!("Checking {name}"), &outcome);
            if !outcome.success {
                failed.push(name);
            }
        }
        Err(error) => not_run = Some(error),
    });
    if let Some(error) = not_run {
        return Err(error.into());
    }

    if let (Some(apply_replacements), Some(fixes)) = (&apply_replacements, &fixes) {
        if fixes.is_empty()? {
            context.shell.note("clang-tidy suggested no fixes");
        } else {
            let command =
                tool::apply_fixes_command(apply_replacements, fixes.path(), &package.root);
            context.shell.status("Applying", "the fixes clang-tidy suggested");
            context.shell.command(&command);
            let outcome = tools::run(&command)?;
            pass_on(context, package, "Applying the fixes clang-tidy suggested", &outcome);
            if !outcome.success {
                let program = apply_replacements.display();
                return Err(format!("{program} failed ({})", outcome.status).into());
            }
        }
    }

    if failed.is_empty() {
        return Ok(());
    }
    failed.sort();
    let files = if sources.len() == 1 { "file" } else { "files" };
    let mut message =
        format!("clang-tidy reported errors in {} of {} {files}", failed.len(), sources.len());
    for name in failed {
        message.push_str(&format!("\n  {name}"));
    }
    Err(message.into())
}

/// The translation units to check: all, or those named on the command line.
fn selected(
    context: &Context,
    package: &Package,
    units: Vec<PathBuf>,
    files: &[PathBuf],
) -> crate::Result<Vec<PathBuf>> {
    if files.is_empty() {
        return Ok(units);
    }
    // Compared as real paths, so that `./a.cpp`, `../src/a.cpp` and a path
    // through a symlink all find their unit.
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let real_units: Vec<PathBuf> = units.iter().map(|unit| real(unit)).collect();
    let mut chosen = Vec::new();
    for file in files {
        let wanted = real(&context.cwd.join(file));
        let Some(position) = real_units.iter().position(|unit| *unit == wanted) else {
            return Err(format!(
                "{} is not a source file of package `{}`\n  \
                 clang-tidy checks the files that are compiled; \
                 headers are checked through the sources that include them",
                file.display(),
                package.manifest.package.name
            )
            .into());
        };
        chosen.push(units[position].clone());
    }
    chosen.sort();
    chosen.dedup();
    Ok(chosen)
}

/// clang-tidy writes its findings to stdout and its remarks to stderr; as
/// text, both go where they would have gone without fracht in between.
fn pass_on(context: &Context, package: &Package, step: &str, outcome: &Outcome) {
    let shell = &context.shell;
    if !shell.is_json() {
        let _ = shell::stdout(&outcome.stdout);
        shell::stderr(&outcome.stderr);
        return;
    }
    let name = package.manifest.package.name.as_str();
    for output in [&outcome.stdout, &outcome.stderr] {
        shell.tool_output(name, step, &package.root, output);
    }
}
