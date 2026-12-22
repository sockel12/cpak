//! `fracht new --workspace` and `fracht init --workspace`: a top manifest
//! with `[workspace]`, and the files of the template that a repository has once.

use std::fs;
use std::path::Path;

use fracht_core::cxx_std::CxxStd;
use fracht_core::name::PackageName;
use fracht_core::template::{self, TemplateFile};
use fracht_core::workspace::Membership;
use fracht_core::workspace_edit::{self, LeftAlone};
use fracht_core::{brand, license};
use fracht_ops::fsx;
use fracht_ops::home::Home;
use fracht_ops::scaffold::{self, Mode};
use fracht_ops::workspace as workspace_ops;

use super::new::{
    ONCE_PER_REPOSITORY, Options, Vcs, clean, default_standard, extend_gitignore,
    repository_created,
};
use crate::{Context, templates};

pub(super) fn create(
    context: &Context,
    path: &Path,
    options: &Options,
    mode: Mode,
) -> crate::Result<()> {
    let dir = clean(&context.cwd.join(path));
    refuse_inside_workspace(&dir)?;
    let manifest_path = dir.join(brand::MANIFEST_FILE);
    let existing = match mode {
        Mode::AddMissing if fs::symlink_metadata(&manifest_path).is_ok() => {
            Some(fsx::read_small_text(&manifest_path, fsx::Small::MANIFEST)?)
        }
        _ => None,
    };
    if let Some(text) = &existing {
        if workspace_edit::has_workspace(text) {
            context.shell.note(format!(
                "{} already has [workspace]; nothing was changed",
                manifest_path.display()
            ));
            return Ok(());
        }
        if options.cxx_std.is_some() || options.license.is_some() {
            return Err(format!(
                "{} exists, so `--cxx-std` and `--license` have no [workspace.package] to set\n  \
                 leave them out, or set `cxx-std` and `license` in {} yourself",
                manifest_path.display(),
                brand::MANIFEST_FILE
            )
            .into());
        }
    }

    let license = match &options.license {
        Some(license) => license.clone(),
        None => license::DEFAULT.parse()?,
    };
    let cxx_std = match (options.cxx_std, &existing) {
        (Some(std), _) => std,
        (None, None) => default_standard(context),
        (None, Some(_)) => CxxStd::Cxx17,
    };
    let (members, own_workspaces) = match mode {
        Mode::Create => (Vec::new(), Vec::new()),
        Mode::AddMissing => packages_below(&dir)?,
    };
    let mut written_manifest = None;
    let mut to_write: Vec<TemplateFile> = Vec::new();
    match &existing {
        Some(text) => {
            let edited =
                workspace_edit::add_workspace(text, &members).map_err(|error| match error {
                    LeftAlone::Unreadable(reason) => {
                        format!("{}: {reason}", manifest_path.display())
                    }
                    other => other.to_string(),
                })?;
            written_manifest = Some(edited);
        }
        None => {
            let text = workspace_edit::top_manifest(&members, cxx_std, &license);
            to_write.push(TemplateFile {
                path: brand::MANIFEST_FILE.to_owned(),
                contents: text.into_bytes(),
            });
        }
    }

    let home = Home::from_env().ok();
    let files = templates::load(home.as_ref(), None, false)?;
    let files: Vec<TemplateFile> = files
        .into_iter()
        .filter(|file| ONCE_PER_REPOSITORY.contains(&file.path.as_str()))
        .collect();
    let name = dir_name(&dir)?;
    let rendered =
        template::render(&files, &template::Values { name: &name, cxx_std, license: &license })?;
    let gitignore = rendered
        .iter()
        .find(|file| file.path == ".gitignore" && dir.join(".gitignore").is_file())
        .map(|file| file.contents.clone());
    to_write.extend(
        rendered.into_iter().filter(|file| fs::symlink_metadata(dir.join(&file.path)).is_err()),
    );

    let mut added = scaffold::write(&dir, &to_write, mode)?;
    if let Some(edited) = written_manifest {
        fsx::replace(&manifest_path, edited)?;
        added.insert(0, format!("[workspace] in {}", brand::MANIFEST_FILE));
    }
    if let Some(wanted) = gitignore
        && let Some(entries) = extend_gitignore(&dir, &wanted)?
    {
        added.push(format!(".gitignore entries {entries}"));
    }
    if options.vcs == Vcs::Git && repository_created(context, &dir) {
        added.push("a git repository".to_owned());
    }

    match mode {
        Mode::Create => context.shell.status("Created", format!("workspace in {}", dir.display())),
        Mode::AddMissing => context.shell.status(
            "Created",
            format!("workspace in {}; added {}", dir.display(), added.join(", ")),
        ),
    }
    for inner in &own_workspaces {
        context.shell.note(format!(
            "{inner}/{} has its own [workspace], which a workspace cannot hold, so `members` leaves it out",
            brand::MANIFEST_FILE
        ));
    }
    if members.is_empty() {
        context.shell.note(format!(
            "`members` is empty; `{tool} new <name>` inside {} creates a package and adds it to `members`",
            dir.display(),
            tool = brand::TOOL_NAME
        ));
    } else {
        context.shell.note(format!(
            "`members` lists the packages below it: {}\n  \
             they keep their own `version`, `license` and `cxx-std`; \
             `{{ workspace = true }}` in a package takes the value from [workspace.package]",
            members.join(", ")
        ));
    }
    Ok(())
}

/// A workspace inside another one is refused when it is read, so it is not created.
fn refuse_inside_workspace(dir: &Path) -> crate::Result<()> {
    let Some(standing) = workspace_ops::standing(dir)? else { return Ok(()) };
    if standing.membership == Membership::Excluded {
        return Ok(());
    }
    Err(format!(
        "{} is below the workspace in {}, and a workspace cannot hold another\n  \
         create it outside that workspace, or add \"{}\" to `exclude` under [workspace] in {} first; \
         `{} new <name>` there creates a package",
        dir.display(),
        standing.top.display(),
        standing.relative,
        standing.top.join(brand::MANIFEST_FILE).display(),
        brand::TOOL_NAME
    )
    .into())
}

/// The directories below `dir` that hold a package, and those among them
/// that have a `[workspace]` of their own and so cannot be members.
fn packages_below(dir: &Path) -> crate::Result<(Vec<String>, Vec<String>)> {
    if !dir.is_dir() {
        return Ok((Vec::new(), Vec::new()));
    }
    let found = workspace_ops::manifests_below(dir)?;
    let mut members = Vec::new();
    let mut own_workspaces = Vec::new();
    for package in workspace_edit::package_dirs(&found) {
        let text = fsx::read_small_text(
            &dir.join(&package).join(brand::MANIFEST_FILE),
            fsx::Small::MANIFEST,
        )?;
        if workspace_edit::has_workspace(&text) {
            own_workspaces.push(package);
        } else {
            members.push(package);
        }
    }
    Ok((members, own_workspaces))
}

/// The template's files do not use the name; a template of the user's may.
fn dir_name(dir: &Path) -> crate::Result<PackageName> {
    let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let name = resolved.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match name.parse() {
        Ok(name) => Ok(name),
        Err(_) => Ok("workspace".parse()?),
    }
}
