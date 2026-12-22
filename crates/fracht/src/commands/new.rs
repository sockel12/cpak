use std::fs;
use std::path::{Path, PathBuf};

use fracht_core::c_std::{CStd, CYear};
use fracht_core::cxx_std::CxxStd;
use fracht_core::license::{self, License};
use fracht_core::manifest::Manifest;
use fracht_core::name::PackageName;
use fracht_core::template::TemplateFile;
use fracht_core::workspace::{self as workspace_core, Membership};
use fracht_core::workspace_edit;
use fracht_core::{brand, layout, manifest_edit, template};
use fracht_ops::detect::{self, Env};
use fracht_ops::fsx;
use fracht_ops::home::Home;
use fracht_ops::scaffold::{self, Mode};
use fracht_ops::vcs::{self, Repository};
use fracht_ops::workspace::{self, Standing};

use super::new_workspace;
use crate::{Context, templates};

const DEFAULT_STANDARD: CxxStd = CxxStd::Cxx17;
/// For C code that `init` finds. It was almost certainly built with the
/// compiler's default, a GNU dialect, and the strict one hides POSIX
/// functions such as `strdup`.
const INIT_C_STANDARD: CStd = CStd::gnu(CYear::C11);
const GITIGNORE: &str = ".gitignore";
/// The files of the template that a repository needs once, not once per package.
pub(super) const ONCE_PER_REPOSITORY: [&str; 3] = [GITIGNORE, ".clang-format", ".clang-tidy"];

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum Vcs {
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
    pub(super) cxx_std: Option<CxxStd>,
    /// License of the package, as an SPDX expression such as "MIT OR Apache-2.0"; defaults to MIT
    #[arg(long, value_name = "SPDX")]
    pub(super) license: Option<License>,
    /// Use this template from the templates directory in fracht's home
    #[arg(long, value_name = "NAME")]
    template: Option<String>,
    /// Version control: git creates a repository unless the package lies in one
    #[arg(long, value_name = "VCS", default_value = "git")]
    pub(super) vcs: Vcs,
    /// Create a workspace, without a package, instead of a package
    #[arg(long, conflicts_with_all = ["lib", "name", "template"])]
    pub(super) workspace: bool,
}

#[derive(clap::Args)]
pub struct NewArgs {
    /// Directory to create
    #[arg(required_unless_present = "eject_template")]
    path: Option<PathBuf>,
    #[command(flatten)]
    options: Options,
    /// Instead of creating a package, write the built-in template to DIR
    #[arg(long, value_name = "DIR", conflicts_with_all = ["path", "workspace"])]
    eject_template: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct InitArgs {
    /// Directory to turn into a package, or into a workspace with `--workspace`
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
    if args.options.workspace {
        return new_workspace::create(context, path, &args.options, Mode::Create);
    }
    create(context, path, &args.options, Mode::Create)
}

pub fn init(context: &Context, args: &InitArgs) -> crate::Result<()> {
    if args.options.workspace {
        return new_workspace::create(context, &args.path, &args.options, Mode::AddMissing);
    }
    create(context, &args.path, &args.options, Mode::AddMissing)
}

fn create(context: &Context, path: &Path, options: &Options, mode: Mode) -> crate::Result<()> {
    let dir = clean(&context.cwd.join(path));
    let existing = match mode {
        Mode::Create => None,
        Mode::AddMissing => existing_manifest(&dir)?,
    };
    let name = match &existing {
        Some(manifest) => manifest_name(manifest, options.name.as_deref())?,
        None => package_name(&dir, options.name.as_deref())?,
    };
    let known_std = options
        .cxx_std
        .or(existing.as_ref().and_then(|manifest| manifest.package.cxx_std).map(|std| std.level));
    let cxx_std = known_std.unwrap_or_else(|| default_standard(context));
    let code = match mode {
        Mode::Create => Code::default(),
        Mode::AddMissing => Code::find(&dir)?,
    };
    let lib = if code.in_src { code.main.is_none() } else { options.lib };
    let home = Home::from_env().ok();
    let files = templates::load(home.as_ref(), options.template.as_deref(), !lib)?;

    let license = match &options.license {
        Some(license) => license.clone(),
        None => license::DEFAULT.parse()?,
    };
    let values = template::Values { name: &name, cxx_std, license: &license };
    let mut rendered = template::render(&files, &values)?;
    let c_std = code.has_c.then(init_c_standard);
    if let Some((c_std, _)) = c_std
        && let Some(manifest) = rendered.iter_mut().find(|file| file.path == brand::MANIFEST_FILE)
    {
        let text = String::from_utf8_lossy(&manifest.contents).into_owned();
        let edited =
            manifest_edit::set_package_value(&text, "c-std", &c_std.spelling(), "cxx-std")?;
        manifest.contents = edited.into_bytes();
    }
    let standing = workspace::standing(&dir).unwrap_or_else(|error| {
        context.shell.warn(error.to_string());
        None
    });
    let placement = standing.as_ref().and_then(Placement::of);
    let inherits = matches!(placement, Some(Placement::Member | Placement::Add { .. }));
    // A value given on the command line is kept.
    let taken: Vec<&str> = match &standing {
        Some(Standing { table, .. }) if inherits => table
            .package_keys()
            .into_iter()
            .filter(|key| match *key {
                "cxx-std" => options.cxx_std.is_none(),
                "license" => options.license.is_none(),
                _ => true,
            })
            .collect(),
        _ => Vec::new(),
    };
    if !taken.is_empty()
        && let Some(manifest) = rendered.iter_mut().find(|file| file.path == brand::MANIFEST_FILE)
    {
        let text = String::from_utf8_lossy(&manifest.contents).into_owned();
        manifest.contents = workspace_core::take_from_workspace(&text, &taken).into_bytes();
    }
    // The tools look for these files above the source, so the top's serve the member.
    if let (true, Some(Standing { top, .. })) = (inherits, &standing) {
        rendered.retain(|file| {
            !(ONCE_PER_REPOSITORY.contains(&file.path.as_str()) && top.join(&file.path).is_file())
        });
    }
    let gitignore = rendered
        .iter()
        .find(|file| file.path == GITIGNORE && dir.join(GITIGNORE).is_file())
        .map(|file| file.contents.clone());
    let (to_write, left_out): (Vec<TemplateFile>, Vec<TemplateFile>) = rendered
        .into_iter()
        .filter(|file| fs::symlink_metadata(dir.join(&file.path)).is_err())
        .partition(|file| !code.keeps_out(&file.path));
    check_name(&name, &to_write)?;
    let written = scaffold::write(&dir, &to_write, mode)?;
    scaffold::ensure_layout(&dir)?;
    let mut added = written;
    if let Some(wanted) = gitignore
        && let Some(entries) = extend_gitignore(&dir, &wanted)?
    {
        added.push(format!("{GITIGNORE} entries {entries}"));
    }
    if options.vcs == Vcs::Git && repository_created(context, &dir) {
        added.push("a git repository".to_owned());
    }

    let kind = if lib { "library" } else { "application" };
    match mode {
        Mode::Create => {
            context.shell.status("Created", format!("{kind} `{name}` in {}", dir.display()))
        }
        Mode::AddMissing if added.is_empty() && left_out.is_empty() => {
            context.shell.note(format!(
                "`{name}` already has every file of the template; nothing was changed"
            ));
        }
        Mode::AddMissing if added.is_empty() => {
            context.shell.note(format!(
                "`{name}` already has every file of the template that fits it; nothing was changed"
            ));
        }
        Mode::AddMissing => {
            context.shell.status("Created", format!("{kind} `{name}`; added {}", added.join(", ")));
        }
    }
    if !left_out.is_empty() {
        let paths: Vec<&str> = left_out.iter().map(|file| file.path.as_str()).collect();
        context.shell.note(code.explain(&paths));
    }
    if let Some((c_std, lowered_for)) = c_std
        && !taken.contains(&"c-std")
        && to_write.iter().any(|file| file.path == brand::MANIFEST_FILE)
    {
        let newest =
            lowered_for.map(|cc| format!(", the newest that {cc} supports")).unwrap_or_default();
        context.shell.note(format!(
            "the package has C sources, so {} sets c-std = \"{}\", the GNU dialect of C{}{newest}\n  \
             change it to the standard the code is written for, such as \"99\" or \"gnu17\"",
            brand::MANIFEST_FILE,
            c_std.spelling(),
            c_std.year.year()
        ));
    }
    note_workspace(context, standing.as_ref(), placement, name.as_str());
    Ok(())
}

/// What the workspace above a new package makes of it.
pub(super) enum Placement {
    Member,
    Excluded,
    /// Not covered by `members`: this is the top manifest with it added.
    Add {
        path: PathBuf,
        text: String,
    },
    /// Not covered, and the top manifest cannot be edited.
    Manual,
}

impl Placement {
    fn of(standing: &Standing) -> Option<Self> {
        match standing.membership {
            Membership::Top => None,
            Membership::Member => Some(Self::Member),
            Membership::Excluded => Some(Self::Excluded),
            Membership::Outside => {
                let path = standing.top.join(brand::MANIFEST_FILE);
                let edited = fsx::read_small_text(&path, fsx::Small::MANIFEST)
                    .ok()
                    .and_then(|text| workspace_edit::add_member(&text, &standing.relative).ok());
                Some(match edited {
                    Some(text) => Self::Add { path, text },
                    None => Self::Manual,
                })
            }
        }
    }
}

fn note_workspace(
    context: &Context,
    standing: Option<&Standing>,
    placement: Option<Placement>,
    name: &str,
) {
    let (Some(Standing { top, relative, .. }), Some(placement)) = (standing, placement) else {
        return;
    };
    let manifest = top.join(brand::MANIFEST_FILE);
    let shares = format!("it shares its {} and build/", brand::LOCK_FILE);
    match placement {
        Placement::Member => context.shell.note(format!(
            "`{name}` is a member of the workspace in {}; {shares}",
            top.display()
        )),
        Placement::Add { path, text } => match fsx::replace(&path, text) {
            Ok(()) => context.shell.note(format!(
                "`{name}` is a member of the workspace in {}; {shares}\n  \
                 added \"{relative}\" to `members` of [workspace] in {}",
                top.display(),
                manifest.display()
            )),
            Err(error) => {
                context.shell.warn(error.to_string());
                warn_not_a_member(context, top, relative, name);
            }
        },
        Placement::Excluded => context.shell.note(format!(
            "`{name}` is below the workspace in {} but `exclude` there keeps it a package of its own",
            top.display()
        )),
        Placement::Manual => warn_not_a_member(context, top, relative, name),
    }
}

fn warn_not_a_member(context: &Context, top: &Path, relative: &str, name: &str) {
    context.shell.warn(format!(
        "`{name}` is below the workspace in {} but not one of its members, so commands in it fail\n  \
         add \"{relative}\" to `members` of [workspace] in {}, or to `exclude` to keep it apart",
        top.display(),
        top.join(brand::MANIFEST_FILE).display()
    ));
}

/// Appends what the template's `.gitignore` has and the user's lacks, such
/// as `/build`, which would otherwise end up in the repository. Returns the
/// lines added.
pub(super) fn extend_gitignore(dir: &Path, wanted: &[u8]) -> crate::Result<Option<String>> {
    let path = dir.join(GITIGNORE);
    let existing = fsx::read_small_text(&path, fsx::Small::MANIFEST)?;
    let missing =
        template::missing_lines(&existing, std::str::from_utf8(wanted).unwrap_or_default());
    if missing.is_empty() {
        return Ok(None);
    }
    let mut extended = existing.clone();
    if !extended.is_empty() && !extended.ends_with('\n') {
        extended.push('\n');
    }
    for line in &missing {
        extended.push_str(line);
        extended.push('\n');
    }
    fsx::replace(&path, extended)?;
    Ok(Some(missing.join(", ")))
}

/// The C and C++ files a directory has before `init`. The template's code
/// is not added next to them: a second `main`, or the template's sample
/// library compiled into the user's, is not what anyone wants.
#[derive(Default)]
struct Code {
    in_src: bool,
    in_tests: bool,
    /// Relative to `src/`.
    main: Option<String>,
    /// Whether any of it is C.
    has_c: bool,
}

impl Code {
    fn find(dir: &Path) -> crate::Result<Self> {
        let code_below = |sub: &str| -> crate::Result<Vec<String>> {
            let files = fsx::files_below(&dir.join(sub))?;
            Ok(files.into_iter().filter(|file| layout::is_code(file)).collect())
        };
        let src = code_below(layout::SOURCE_DIR)?;
        let main = src.iter().find(|file| layout::is_main_source(file)).cloned();
        let tests = code_below(layout::TEST_DIR)?;
        let has_c = src.iter().chain(&tests).any(|file| layout::is_c_source(file));
        Ok(Self { in_src: !src.is_empty(), in_tests: !tests.is_empty(), main, has_c })
    }

    fn keeps_out(&self, path: &str) -> bool {
        let top = path.split('/').next().unwrap_or_default();
        let sample = [layout::SOURCE_DIR, layout::INCLUDE_DIR, layout::TEST_DIR];
        // The template's tests test the template's sources, so they stay out with them.
        (self.in_src && sample.contains(&top)) || (self.in_tests && top == layout::TEST_DIR)
    }

    fn explain(&self, left_out: &[&str]) -> String {
        if !self.in_src {
            return format!(
                "tests/ already has sources, so the template's tests were left out: {}",
                left_out.join(", ")
            );
        }
        let kind = match &self.main {
            Some(main) => format!("src/{main} makes the package an application"),
            None => "without src/main.cpp the package is a library; \
                     a program's source goes in src/main.cpp or src/bin/<name>.cpp"
                .to_owned(),
        };
        format!(
            "src/ already has sources, so the template's sources, headers and tests were left out: {}\n  {kind}",
            left_out.join(", ")
        )
    }
}

/// A package without a repository is still a package: failing to create one only warns.
pub(super) fn repository_created(context: &Context, dir: &Path) -> bool {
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
    if fs::symlink_metadata(&path).is_err() {
        return Ok(None);
    }
    let manifest = Manifest::parse(&fsx::read_small_text(&path, fsx::Small::MANIFEST)?)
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

/// Refuses a name with which the files about to be written would not build.
fn check_name(name: &PackageName, files: &[TemplateFile]) -> crate::Result<()> {
    let code = [layout::SOURCE_DIR, layout::INCLUDE_DIR, layout::TEST_DIR];
    let writes_code =
        files.iter().any(|file| code.contains(&file.path.split('/').next().unwrap_or_default()));
    let mut reason =
        template::unusable_name(name).filter(|_| writes_code).map(|unusable| unusable.to_string());
    let manifest = files.iter().find(|file| file.path == brand::MANIFEST_FILE);
    let text = manifest.and_then(|file| std::str::from_utf8(&file.contents).ok());
    let manifest = text.and_then(|text| Manifest::parse(text).ok());
    if let Some(manifest) = manifest
        && (manifest.dependencies.contains_key(name)
            || manifest.dev_dependencies.contains_key(name)
            || manifest.build_dependencies.contains_key(name))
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

/// [`INIT_C_STANDARD`], or the newest GNU C that the C compiler of a build
/// knows completely if that is older, with that compiler.
fn init_c_standard() -> (CStd, Option<String>) {
    let env = Env::from_process();
    let toolchain =
        detect::detect(&env, None).or_else(|missing| detect::detect_c_only(&env, missing));
    let Ok(toolchain) = toolchain else { return (INIT_C_STANDARD, None) };
    let Ok(supported) = detect::supported_c_standards(&toolchain.cc, toolchain.family()) else {
        return (INIT_C_STANDARD, None);
    };
    let newest = supported
        .into_iter()
        .filter(|(year, complete)| *complete && *year <= INIT_C_STANDARD.year)
        .map(|(year, _)| year)
        .max();
    match newest {
        Some(year) if year < INIT_C_STANDARD.year => {
            (CStd::gnu(year), Some(toolchain.cc.to_string()))
        }
        _ => (INIT_C_STANDARD, None),
    }
}

/// C++17, or less if the compiler on this machine cannot do it, so that a
/// new project builds where it was created.
pub(super) fn default_standard(context: &Context) -> CxxStd {
    let env = Env::from_process();
    let Ok(cxx) = detect::compiler(&env) else { return DEFAULT_STANDARD };
    let Ok(Some(newest)) = detect::newest_complete_standard(&cxx) else { return DEFAULT_STANDARD };
    if newest >= DEFAULT_STANDARD {
        return DEFAULT_STANDARD;
    }
    context.shell.note(format!(
        "{} supports {newest} at most, so the package is set to that instead of {DEFAULT_STANDARD}\n  \
         `--cxx-std` or `cxx-std` in {} overrides it",
        cxx,
        brand::MANIFEST_FILE
    ));
    newest
}

/// `dir` without the `.` parts of a path such as `/work/.`, which `init` gets by default.
pub(super) fn clean(dir: &Path) -> PathBuf {
    dir.components().collect()
}
