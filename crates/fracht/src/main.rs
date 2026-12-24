mod build_session;
mod commands;
mod error;
mod graphs;
mod libraries;
mod scope;
mod shell;
mod templates;
mod toolchains;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, OnceLock};

use clap::{Parser, Subcommand};
use fracht_core::brand;

use crate::commands::{build, cache, deps, doctor, fmt, lsp, new, publish, self_test, tidy};
use crate::error::CliError;
pub use crate::error::{Error, Result};
use crate::shell::{MessageFormat, Shell};

#[derive(Parser)]
#[command(
    name = brand::TOOL_NAME,
    version = brand::version(),
    about = "A Cargo-like package manager and build tool for C++",
    arg_required_else_help = true
)]
struct Cli {
    /// Run as if started in this directory
    #[arg(short = 'C', long, global = true, value_name = "DIR")]
    directory: Option<PathBuf>,
    /// Show the commands that are run
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a package in a new directory
    New(new::NewArgs),
    /// Create a package in an existing directory, keeping the files it has
    Init(new::InitArgs),
    /// Compile the package and its dependencies
    Build(build::BuildArgs),
    /// Build and run the package's program
    Run(build::RunArgs),
    /// Build and run the package's tests
    Test(build::TestArgs),
    /// Build the programs and write them with the shared libraries they load into build/<profile>/bundle
    Bundle(commands::bundle::BundleArgs),
    /// Remove the build output in build/
    Clean,
    /// Write build/compile_commands.json without compiling
    Compdb(build::CompdbArgs),
    /// Print the package, its programs and its test programs as JSON
    Metadata(commands::metadata::MetadataArgs),
    /// Show the package's dependencies as a tree
    Tree(deps::TreeArgs),
    /// Add a dependency to Fracht.toml
    Add(deps::AddArgs),
    /// Remove a dependency from Fracht.toml
    Remove(deps::RemoveArgs),
    /// Download everything the package needs, for building offline later
    Fetch(deps::NetworkArgs),
    /// Copy the sources of all dependencies into vendor/
    Vendor(deps::NetworkArgs),
    /// Create the archive a registry stores for this package
    Package(publish::PackageArgs),
    /// Upload this package to a registry
    Publish(publish::PublishArgs),
    /// Take a published version out of circulation without deleting it
    Yank(publish::YankArgs),
    /// Move dependencies to the newest versions the requirements allow
    Update(deps::UpdateArgs),
    /// Format the package's sources with clang-format
    Fmt(fmt::FmtArgs),
    /// Check the package's sources with clang-tidy
    Tidy(tidy::TidyArgs),
    /// Show the compiler and tools found on this machine and what is wrong with them
    Doctor(doctor::DoctorArgs),
    /// Manage the downloads kept in the home directory
    Cache(cache::CacheArgs),
    /// Run a language server for Fracht.toml and the settings files on stdin and stdout
    Lsp(lsp::Args),
    #[command(hide = true)]
    SelfTest(self_test::Args),
    /// Prints the environment for the shell that sources a run environment
    #[command(hide = true, name = fracht_core::script_env::DUMP_COMMAND)]
    DumpEnvironment,
}

/// What every command needs.
pub struct Context {
    pub cwd: PathBuf,
    pub shell: Arc<Shell>,
    /// Where the package or workspace that the command acts on keeps `build/`, once known.
    pub top: OnceLock<PathBuf>,
}

impl Context {
    /// A path as a status line shows it: relative to the directory the command
    /// was started in if it lies below, else relative to the top of the
    /// package or workspace, as Cargo shows it, else as it is.
    pub fn shown<'a>(&self, path: &'a Path) -> &'a Path {
        let below_top = || self.top.get().and_then(|top| path.strip_prefix(top).ok());
        path.strip_prefix(&self.cwd).ok().or_else(below_top).unwrap_or(path)
    }
}

impl Command {
    fn message_format(&self) -> MessageFormat {
        match self {
            Self::Build(args) => args.message_format,
            Self::Test(args) => args.message_format,
            Self::Compdb(args) => args.message_format,
            Self::Tidy(args) => args.message_format,
            _ => MessageFormat::Human,
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let format = cli.command.message_format();
    let shell = Shell::new(cli.verbose, format);
    let outcome = run(cli.command, cli.directory, shell);
    let shell = Shell::new(false, format);
    let code = match outcome {
        Ok(code) => code,
        Err(error) => {
            shell.error_at(&error, graphs::place_of(error.as_ref()).as_ref());
            ExitCode::FAILURE
        }
    };
    shell.finished(code == ExitCode::SUCCESS);
    code
}

fn run(command: Command, directory: Option<PathBuf>, shell: Shell) -> Result<ExitCode> {
    if let Some(directory) = directory {
        enter(&directory)?;
    }
    let cwd = std::env::current_dir().map_err(CliError::NoCurrentDir)?;
    let context = Context { cwd, shell: Arc::new(shell), top: OnceLock::new() };
    match command {
        Command::New(args) => new::new(&context, &args)?,
        Command::Init(args) => new::init(&context, &args)?,
        Command::Build(args) => build::build(&context, &args)?,
        Command::Run(args) => return build::run(&context, &args),
        Command::Test(args) => return build::test(&context, &args),
        Command::Bundle(args) => commands::bundle::bundle(&context, &args)?,
        Command::Clean => build::clean(&context)?,
        Command::Compdb(args) => build::compdb(&context, &args)?,
        Command::Metadata(args) => commands::metadata::metadata(&context, &args)?,
        Command::Tree(args) => deps::tree(&context, &args)?,
        Command::Add(args) => deps::add(&context, &args)?,
        Command::Remove(args) => deps::remove(&context, &args)?,
        Command::Fetch(args) => deps::fetch(&context, &args)?,
        Command::Vendor(args) => deps::vendor(&context, &args)?,
        Command::Package(args) => publish::package(&context, &args)?,
        Command::Publish(args) => publish::publish(&context, &args)?,
        Command::Yank(args) => publish::yank(&context, &args)?,
        Command::Update(args) => deps::update(&context, &args)?,
        Command::Fmt(args) => fmt::fmt(&context, &args)?,
        Command::Tidy(args) => tidy::tidy(&context, &args)?,
        Command::Doctor(args) => return Ok(doctor::doctor(&context, &args)),
        Command::Cache(args) => cache::cache(&context, &args)?,
        Command::Lsp(_) => return lsp::lsp(),
        Command::SelfTest(args) => return Ok(self_test::run(&args)),
        Command::DumpEnvironment => {
            if !shell::stdout_bytes(&fracht_ops::script_env::dump_own()) {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `-C`: the programs and tests that fracht starts run there as well.
fn enter(directory: &Path) -> Result<()> {
    if !directory.is_dir() {
        let what = if directory.exists() { "is not a directory" } else { "does not exist" };
        return Err(Box::new(CliError::NoDirectory { dir: directory.to_owned(), what }));
    }
    std::env::set_current_dir(directory).map_err(|source| {
        Box::new(CliError::CannotEnter { dir: directory.to_owned(), source }).into()
    })
}
