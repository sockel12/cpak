use std::path::{Path, PathBuf};

use fracht_core::cxx_std::CxxStd;
use fracht_core::license::{self, License};
use fracht_core::manifest::Manifest;
use fracht_core::name::PackageName;
use fracht_core::template::TemplateFile;
use fracht_core::{brand, template};
use fracht_ops::detect::{self, Env};
use fracht_ops::fsx;
use fracht_ops::home::Home;
use fracht_ops::scaffold::{self, Mode};
use fracht_ops::vcs::{self, Repository};

use crate::{Context, templates};

const DEFAULT_STANDARD: CxxStd = CxxStd::Cxx17;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Vcs {
    Git,
    None,
}

#[derive(clap::Args)]
pub struct Options {
    /// Create a library: no src/main.cpp
    #[arg(long)]
    lib: bool,
    /// Package name; defaults to the directory's name
    #[arg(long)]
    name: Option<String>,
    /// C++ standard, such as 17; defaults to 17 or the newest the compiler knows
    #[arg(long, value_name = "STD")]
    cxx_std: Option<CxxStd>,
    /// License of the package, as an SPDX expression such as "MIT OR Apache-2.0"
    #[arg(long, value_name = "SPDX", default_value = license::DEFAULT)]
    license: License,
    /// Use this template from the templates directory in fracht's home
    #[arg(long, value_name = "NAME")]
    template: Option<String>,
    /// Version control: git creates a repository unless the package lies in one
    #[arg(long, value_name = "VCS", default_value = "git")]
    vcs: Vcs,
}

#[derive(clap::Args)]
pub struct NewArgs {
    /// Directory to create
    #[arg(required_unless_present = "eject_template")]
    path: Option<PathBuf>,
    #[command(flatten)]
    options: Options,
    /// Instead of creating a package, write the built-in template to DIR
    #[arg(long, value_name = "DIR", conflicts_with = "path")]
    eject_template: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct InitArgs {
    /// Directory to turn into a package
    #[arg(default_value = ".")]
    path: PathBuf,
    #[command(flatten)]
    options: Options,
}

pub fn new(context: &Context, args: &NewArgs) -> crate::Result<()> {
    if let Some(dir) = &args.eject_template {
        let dir = context.cwd.join(dir);
        let written = templates::eject(&dir)?;
        context.shell.status(
            "Created",
            format!("template with {} files in {}", written.len(), dir.display()),
        );
        return Ok(());
    }
    let Some(path) = &args.path else { return Ok(()) };
    create(context, path, &args.options, Mode::Create)
}

pub fn init(context: &Context, args: &InitArgs) -> crate::Result<()> {
    create(context, &args.path, &args.options, Mode::AddMissing)
}

fn create(context: &Context, path: &Path, options: &Options, mode: Mode) -> crate::Result<()> {
    let dir = context.cwd.join(path);
    let existing = match mode {
        Mode::Create => None,
        Mode::AddMissing => existing_manifest(&dir)?,
    };
    let name = match &existing {
        Some(manifest) => manifest_name(manifest, options.name.as_deref())?,
        None => package_name(&dir, options.name.as_deref())?,
    };
    let known_std = options.cxx_std.or(existing.as_ref().map(|manifest| manifest.package.cxx_std));
    let cxx_std = known_std.unwrap_or_else(|| default_standard(context));
    let home = Home::from_env().ok();
    let files = templates::load(home.as_ref(), options.template.as_deref(), !options.lib)?;

    let values = template::Values { name: &name, cxx_std, license: &options.license };
    let rendered = template::render(&files, &values)?;
    check_name(&name, &rendered)?;
    let written = scaffold::write(&dir, &rendered, mode)?;
    scaffold::ensure_layout(&dir)?;
    let mut added = written;
    if options.vcs == Vcs::Git && repository_created(context, &dir) {
        added.push("a git repository".to_owned());
    }

    let kind = if options.lib { "library" } else { "application" };
    match mode {
        Mode::Create => {
            context.shell.status("Created", format!("{kind} `{name}` in {}", dir.display()))
        }
        Mode::AddMissing if added.is_empty() => {
            context.shell.note(format!(
                "`{name}` already has every file of the template; nothing was changed"
            ));
        }
        Mode::AddMissing => {
            context.shell.status("Created", format!("{kind} `{name}`; added {}", added.join(", ")));
        }
    }
    Ok(())
}

/// A package without a repository is still a package: failing to create one only warns.
fn repository_created(context: &Context, dir: &Path) -> bool {
    match vcs::init_git(dir) {
        Ok(repository) => repository == Repository::Created,
        Err(error) => {
            context.shell.warn(error);
            false
        }
    }
}

fn package_name(dir: &Path, explicit: Option<&str>) -> crate::Result<PackageName> {
    if let Some(name) = explicit {
        return name.parse::<PackageName>().map_err(|error| {
            let lower = name.to_ascii_lowercase();
            match lower.parse::<PackageName>() {
                Ok(_) => format!("{error}\n  `--name {lower}` would be valid").into(),
                Err(_) => error.into(),
            }
        });
    }
    // `.` has no name of its own; the directory it stands for has.
    let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let from_dir = resolved.file_name().unwrap_or_default().to_string_lossy();
    from_dir.parse().map_err(|error| {
        let lower = from_dir.to_ascii_lowercase();
        let hint = match lower.parse::<PackageName>() {
            Ok(_) => format!(
                "`--name {lower}` keeps the directory `{from_dir}` and names the package `{lower}`"
            ),
            Err(_) => "use `--name` to give the package another name than its directory".to_owned(),
        };
        format!("{error}\n  {hint}").into()
    })
}

fn existing_manifest(dir: &Path) -> crate::Result<Option<Manifest>> {
    let path = dir.join(brand::MANIFEST_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let manifest = Manifest::parse(&fsx::read_to_string(&path)?)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Some(manifest))
}

/// The manifest that exists is what names the package.
fn manifest_name(manifest: &Manifest, explicit: Option<&str>) -> crate::Result<PackageName> {
    let name = &manifest.package.name;
    match explicit {
        Some(explicit) if explicit != name.as_str() => Err(format!(
            "{} names the package `{name}`, but `--name {explicit}` was given\n  \
             leave out `--name`, or change `name` in {} first",
            brand::MANIFEST_FILE,
            brand::MANIFEST_FILE
        )
        .into()),
        _ => Ok(name.clone()),
    }
}

/// Refuses a name with which the new package would not build.
fn check_name(name: &PackageName, files: &[TemplateFile]) -> crate::Result<()> {
    let mut reason = template::unusable_name(name);
    let manifest = files.iter().find(|file| file.path == brand::MANIFEST_FILE);
    let text = manifest.and_then(|file| std::str::from_utf8(&file.contents).ok());
    let manifest = text.and_then(|text| Manifest::parse(text).ok());
    if let Some(manifest) = manifest
        && (manifest.dependencies.contains_key(name)
            || manifest.dev_dependencies.contains_key(name))
    {
        reason = Some(format!(
            "the package name `{name}` cannot be used: the template makes `{name}` a dependency, \
             and a package cannot depend on itself"
        ));
    }
    match reason {
        Some(reason) => Err(format!(
            "{reason}\n  `--name` gives the package another name, such as `my-{name}`, \
             whatever its directory is called"
        )
        .into()),
        None => Ok(()),
    }
}

/// C++17, or less if the compiler on this machine cannot do it, so that a
/// new project builds where it was created.
fn default_standard(context: &Context) -> CxxStd {
    let env = Env::from_process();
    let Ok(cxx) = detect::compiler(&env) else { return DEFAULT_STANDARD };
    let Ok(Some(newest)) = detect::newest_complete_standard(&cxx) else { return DEFAULT_STANDARD };
    if newest >= DEFAULT_STANDARD {
        return DEFAULT_STANDARD;
    }
    context.shell.note(format!(
        "{} supports {newest} at most, so the package is set to that instead of {DEFAULT_STANDARD}\n  \
         `--cxx-std` or `cxx-std` in {} overrides it",
        cxx.display(),
        brand::MANIFEST_FILE
    ));
    newest
}
